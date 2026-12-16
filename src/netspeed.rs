//! 網速量測：每秒讀一次網路介面的累計位元組數，算出上傳／下載速度。
//!
//! Windows 用 IP Helper 的 `GetIfTable2`，把「實體網卡、已連線、非篩選器介面」的
//! `InOctets`／`OutOctets` 加總。只算實體網卡是為了不要重複計算：VPN、Hyper-V
//! vEthernet、Wi-Fi Direct 這些虛擬介面的流量最後都會經過某張實體網卡；
//! 篩選器介面（例如 WFP／QoS 的 LightWeight Filter）是同一張網卡的分身，也要排除。
//! 迴路（127.0.0.1）流量不經過實體網卡，不會被算進去。
//!
//! 參考 Tramoing（MIT）與 LiteMonitor（MIT）的網速顯示構想；這兩個專案一個用 ETW
//! 逐程式統計、一個用 .NET 的 NetworkInterface，這裡只需要總速度，改用 Win32 介面計數，
//! 程式碼是自己寫的。
//!
//! 非 Windows 平台回傳範例資料（讓 UI 與單元測試能在 Linux 上跑）。

// 非 Windows 只有單元測試會用到這些（工作列網速只在 Windows 上跑）。
#![cfg_attr(not(windows), allow(dead_code))]

use std::collections::HashMap;
use std::time::Instant;

/// 一個網路介面的累計計數。`id` 是介面的 LUID（重插網卡、換 Wi-Fi 也不會跟別張搞混）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct IfCounter {
    pub id: u64,
    pub received: u64,
    pub sent: u64,
}

/// 速度（位元組／秒）。
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Speed {
    pub down: f64,
    pub up: f64,
}

/// 讀目前所有要計入的網路介面的累計位元組數。
pub fn read_counters() -> Result<Vec<IfCounter>, String> {
    #[cfg(windows)]
    {
        windows_impl::read_counters()
    }
    #[cfg(not(windows))]
    {
        stub::read_counters()
    }
}

/// 兩次取樣之間的速度。介面消失、新出現或計數器歸零（重新連線）時，那張網卡這一輪算 0，
/// 不會跳出一個超大的數字。
pub fn rates(previous: &Baseline, current: &[IfCounter], seconds: f64) -> Speed {
    if seconds <= 0.0 {
        return Speed::default();
    }
    let mut down = 0u64;
    let mut up = 0u64;
    for counter in current {
        if let Some(&(received, sent)) = previous.get(&counter.id) {
            down += counter.received.saturating_sub(received);
            up += counter.sent.saturating_sub(sent);
        }
    }
    Speed {
        down: down as f64 / seconds,
        up: up as f64 / seconds,
    }
}

/// 每張網卡上一次的（收、送）累計位元組數，key 是介面 LUID。
type Baseline = HashMap<u64, (u64, u64)>;

/// 連續取樣：第一次呼叫只記錄基準，之後每次回傳跟上一次之間的速度。
#[derive(Default)]
pub struct Meter {
    last: Option<(Instant, Baseline)>,
}

impl Meter {
    pub fn new() -> Self {
        Self::default()
    }

    /// 讀一次計數器；第一次（或讀取失敗後的下一次）回傳 None。
    pub fn sample(&mut self) -> Option<Speed> {
        let Ok(counters) = read_counters() else {
            self.last = None;
            return None;
        };
        let now = Instant::now();
        let speed = self
            .last
            .as_ref()
            .map(|(at, previous)| rates(previous, &counters, (now - *at).as_secs_f64()));
        self.last = Some((
            now,
            counters
                .iter()
                .map(|c| (c.id, (c.received, c.sent)))
                .collect(),
        ));
        speed
    }

    /// 清掉基準（停用後重新啟用時，不要把停用期間的流量算成一秒內的速度）。
    pub fn reset(&mut self) {
        self.last = None;
    }
}

/// 把位元組／秒排成短字串，例如 `0 B/s`、`512 B/s`、`12.3 KB/s`、`1.25 MB/s`、`345 KB/s`。
/// 一律保留三位有效數字左右，寬度穩定，工作列上的數字不會一直左右跳。
/// 單位用 1024 進位（跟檔案總管、工作管理員的「KB」一致）。
pub fn format_rate(bytes_per_sec: f64) -> String {
    let value = if bytes_per_sec.is_finite() {
        bytes_per_sec.max(0.0)
    } else {
        0.0
    };
    if value < 999.5 {
        return format!("{} B/s", value.round() as u64);
    }
    const UNITS: [&str; 4] = ["KB/s", "MB/s", "GB/s", "TB/s"];
    let mut scaled = value / 1024.0;
    let mut unit = 0;
    // 999.5 以上四捨五入會變成四位數，直接進到下一個單位。
    while scaled >= 999.5 && unit + 1 < UNITS.len() {
        scaled /= 1024.0;
        unit += 1;
    }
    let text = if scaled < 9.995 {
        format!("{scaled:.2}")
    } else if scaled < 99.95 {
        format!("{scaled:.1}")
    } else {
        format!("{scaled:.0}")
    };
    format!("{text} {}", UNITS[unit])
}

#[cfg(windows)]
mod windows_impl {
    use super::IfCounter;
    use windows::Win32::Foundation::NO_ERROR;
    use windows::Win32::NetworkManagement::IpHelper::{FreeMibTable, GetIfTable2, MIB_IF_TABLE2};
    use windows::Win32::NetworkManagement::Ndis::IfOperStatusUp;

    /// `IF_TYPE_SOFTWARE_LOOPBACK`（ipifcons.h）。
    const IF_TYPE_SOFTWARE_LOOPBACK: u32 = 24;
    /// `MIB_IF_ROW2.InterfaceAndOperStatusFlags` 的位元：HardwareInterface、FilterInterface。
    const FLAG_HARDWARE: u8 = 0b0000_0001;
    const FLAG_FILTER: u8 = 0b0000_0010;

    pub fn read_counters() -> Result<Vec<IfCounter>, String> {
        let mut table: *mut MIB_IF_TABLE2 = std::ptr::null_mut();
        // SAFETY: GetIfTable2 配置一塊表格給我們，讀完一定要 FreeMibTable。
        unsafe {
            let status = GetIfTable2(&mut table);
            if status != NO_ERROR || table.is_null() {
                return Err(format!("讀取網路介面失敗（{}）", status.0));
            }
            let count = (*table).NumEntries as usize;
            let rows = std::slice::from_raw_parts((*table).Table.as_ptr(), count);
            let counters = rows
                .iter()
                .filter(|row| {
                    let flags = row.InterfaceAndOperStatusFlags._bitfield;
                    row.Type != IF_TYPE_SOFTWARE_LOOPBACK
                        && row.OperStatus == IfOperStatusUp
                        && flags & FLAG_HARDWARE != 0
                        && flags & FLAG_FILTER == 0
                })
                .map(|row| IfCounter {
                    id: row.InterfaceLuid.Value,
                    received: row.InOctets,
                    sent: row.OutOctets,
                })
                .collect();
            FreeMibTable(table as *const _);
            Ok(counters)
        }
    }
}

#[cfg(not(windows))]
mod stub {
    use super::IfCounter;
    use std::time::{SystemTime, UNIX_EPOCH};

    /// 範例資料：假裝有一張網卡，下載約 1.2 MB/s、上傳約 80 KB/s。
    pub fn read_counters() -> Result<Vec<IfCounter>, String> {
        let millis = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_millis() as u64)
            .unwrap_or(0);
        Ok(vec![IfCounter {
            id: 1,
            received: millis * 1_200,
            sent: millis * 80,
        }])
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn format_small_values_in_bytes() {
        assert_eq!(format_rate(0.0), "0 B/s");
        assert_eq!(format_rate(512.4), "512 B/s");
        assert_eq!(format_rate(-5.0), "0 B/s");
        assert_eq!(format_rate(f64::NAN), "0 B/s");
    }

    #[test]
    fn format_keeps_three_significant_digits() {
        assert_eq!(format_rate(1000.0), "0.98 KB/s");
        assert_eq!(format_rate(12.3 * 1024.0), "12.3 KB/s");
        assert_eq!(format_rate(345.0 * 1024.0), "345 KB/s");
        assert_eq!(format_rate(1.25 * 1024.0 * 1024.0), "1.25 MB/s");
        assert_eq!(format_rate(2.5 * 1024.0 * 1024.0 * 1024.0), "2.50 GB/s");
    }

    #[test]
    fn format_rolls_over_instead_of_four_digits() {
        // 999.7 KB/s 不能顯示成「1000 KB/s」。
        assert_eq!(format_rate(999.7 * 1024.0), "0.98 MB/s");
        assert_eq!(format_rate(9.999 * 1024.0), "10.0 KB/s");
    }

    #[test]
    fn rates_sum_interfaces_and_ignore_resets() {
        let previous: HashMap<u64, (u64, u64)> =
            [(1, (1_000, 100)), (2, (5_000, 500)), (3, (9_000, 900))]
                .into_iter()
                .collect();
        let current = [
            // 網卡 1：下載 2000、上傳 200
            IfCounter {
                id: 1,
                received: 3_000,
                sent: 300,
            },
            // 網卡 2：計數器歸零（重新連線），這輪算 0
            IfCounter {
                id: 2,
                received: 10,
                sent: 1,
            },
            // 網卡 4：新出現，沒有基準，這輪算 0
            IfCounter {
                id: 4,
                received: 50_000,
                sent: 5_000,
            },
        ];
        let speed = rates(&previous, &current, 2.0);
        assert_eq!(speed.down, 1_000.0);
        assert_eq!(speed.up, 100.0);
    }

    #[test]
    fn rates_with_zero_interval_is_zero() {
        let previous = HashMap::new();
        assert_eq!(rates(&previous, &[], 0.0), Speed::default());
    }
}
