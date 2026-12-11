//! Windows DDC/CI 實作（Twinkle Tray 風格），外加 WMI 內建螢幕亮度。
//!
//! 外接螢幕走 DDC/CI；DDC/CI 讀不到亮度的螢幕（通常是筆電內建螢幕），
//! 改用 WMI `WmiMonitorBrightness` 讀、`WmiSetBrightness` 寫，
//! 依列舉順序配對（見 `monitors`）。

#[path = "wmi.rs"]
mod wmi;

use super::{
    BrightnessSource, DisplayController, DisplayError, DisplayResult, Monitor, clamp_brightness,
};
use windows::Win32::Devices::Display::{
    DestroyPhysicalMonitors, GetNumberOfPhysicalMonitorsFromHMONITOR,
    GetPhysicalMonitorsFromHMONITOR, GetVCPFeatureAndVCPFeatureReply, PHYSICAL_MONITOR,
    SetVCPFeature,
};
use windows::Win32::Foundation::{HANDLE, LPARAM, RECT};
use windows::Win32::Graphics::Gdi::{EnumDisplayMonitors, HDC, HMONITOR};
use windows::core::BOOL;

/// DDC/CI VCP code：亮度。
const VCP_BRIGHTNESS: u8 = 0x10;

pub struct WindowsDisplayController;

unsafe extern "system" fn enum_monitor_proc(
    hmonitor: HMONITOR,
    _hdc: HDC,
    _rect: *mut RECT,
    lparam: LPARAM,
) -> BOOL {
    let list = unsafe { &mut *(lparam.0 as *mut Vec<HMONITOR>) };
    list.push(hmonitor);
    BOOL(1)
}

fn enumerate_hmonitors() -> DisplayResult<Vec<HMONITOR>> {
    let mut list: Vec<HMONITOR> = Vec::new();
    let ok = unsafe {
        EnumDisplayMonitors(
            None,
            None,
            Some(enum_monitor_proc),
            LPARAM(&mut list as *mut Vec<HMONITOR> as isize),
        )
    };
    if !ok.as_bool() {
        return Err(DisplayError("列舉螢幕失敗".to_string()));
    }
    Ok(list)
}

fn description_to_string(raw: &[u16; 128]) -> String {
    let end = raw.iter().position(|&c| c == 0).unwrap_or(raw.len());
    String::from_utf16_lossy(&raw[..end])
}

/// 讀取一顆實體螢幕的亮度；不支援 DDC/CI 時回傳 `supports_ddc = false`。
fn read_physical_monitor(handle: HANDLE, name: String, index: usize) -> Monitor {
    let mut current: u32 = 0;
    let mut maximum: u32 = 100;
    let ok = unsafe {
        GetVCPFeatureAndVCPFeatureReply(
            handle,
            VCP_BRIGHTNESS,
            None,
            &mut current,
            Some(&mut maximum),
        )
    };
    if ok == 0 || maximum == 0 {
        return Monitor {
            id: format!("monitor-{index}"),
            name,
            brightness: 0,
            max_brightness: 100,
            supports_ddc: false,
            supports_wmi: false,
            source: BrightnessSource::Ddc,
            wmi_instance: None,
        };
    }
    Monitor {
        id: format!("monitor-{index}"),
        name,
        brightness: current.min(maximum),
        max_brightness: maximum,
        supports_ddc: true,
        supports_wmi: false,
        source: BrightnessSource::Ddc,
        wmi_instance: None,
    }
}

fn with_physical_monitor<F, T>(index: usize, f: F) -> DisplayResult<T>
where
    F: FnOnce(HANDLE) -> DisplayResult<T>,
{
    let hmonitors = enumerate_hmonitors()?;
    let mut ordinal = 0usize;
    for hmonitor in hmonitors {
        let mut count: u32 = 0;
        unsafe {
            GetNumberOfPhysicalMonitorsFromHMONITOR(hmonitor, &mut count)
                .map_err(|e| DisplayError(format!("取得實體螢幕數量失敗：{e}")))?;
        }
        let mut physical: Vec<PHYSICAL_MONITOR> =
            (0..count).map(|_| unsafe { std::mem::zeroed() }).collect();
        unsafe {
            GetPhysicalMonitorsFromHMONITOR(hmonitor, &mut physical)
                .map_err(|e| DisplayError(format!("取得實體螢幕失敗：{e}")))?;
        }
        for pm in &physical {
            if ordinal == index {
                let result = f(pm.hPhysicalMonitor);
                unsafe {
                    let _ = DestroyPhysicalMonitors(&mut physical);
                }
                return result;
            }
            ordinal += 1;
        }
        unsafe {
            let _ = DestroyPhysicalMonitors(&mut physical);
        }
    }
    Err(DisplayError(format!("找不到編號為 {index} 的螢幕")))
}

fn parse_index(id: &str) -> DisplayResult<usize> {
    id.strip_prefix("monitor-")
        .and_then(|n| n.parse().ok())
        .ok_or_else(|| DisplayError(format!("無效的螢幕 id：{id}")))
}

impl DisplayController for WindowsDisplayController {
    fn monitors(&self) -> DisplayResult<Vec<Monitor>> {
        let hmonitors = enumerate_hmonitors()?;
        let mut monitors = Vec::new();
        let mut index = 0usize;
        for hmonitor in hmonitors {
            let mut count: u32 = 0;
            unsafe {
                GetNumberOfPhysicalMonitorsFromHMONITOR(hmonitor, &mut count)
                    .map_err(|e| DisplayError(format!("取得實體螢幕數量失敗：{e}")))?;
            }
            let mut physical: Vec<PHYSICAL_MONITOR> =
                (0..count).map(|_| unsafe { std::mem::zeroed() }).collect();
            unsafe {
                GetPhysicalMonitorsFromHMONITOR(hmonitor, &mut physical)
                    .map_err(|e| DisplayError(format!("取得實體螢幕失敗：{e}")))?;
            }
            for pm in &physical {
                // PHYSICAL_MONITOR 是 packed struct，不能直接取欄位參照，
                // 先用 read_unaligned 把描述字串複製出來。
                let raw_desc: [u16; 128] = unsafe {
                    std::ptr::read_unaligned(std::ptr::addr_of!(pm.szPhysicalMonitorDescription))
                };
                let name = description_to_string(&raw_desc);
                let name = if name.is_empty() {
                    format!("螢幕 {}", index + 1)
                } else {
                    name
                };
                monitors.push(read_physical_monitor(pm.hPhysicalMonitor, name, index));
                index += 1;
            }
            unsafe {
                let _ = DestroyPhysicalMonitors(&mut physical);
            }
        }
        // DDC/CI 讀不到的螢幕，試著用 WMI 亮度補上（通常是筆電內建螢幕）。
        // WMI 沒有可靠的 HMONITOR 對應方式，v0.2 以列舉順序配對：
        // 第 N 台不支援 DDC 的螢幕，對應第 N 個 WMI 亮度執行個體。
        // WMI 查不到或失敗時，這些螢幕維持「不支援」。
        if monitors.iter().any(|m| !m.supports_ddc) {
            if let Ok(wmi_monitors) = wmi::list_brightness() {
                let mut wmi_index = 0usize;
                for monitor in monitors.iter_mut() {
                    if monitor.supports_ddc {
                        continue;
                    }
                    if let Some(wmi) = wmi_monitors.get(wmi_index) {
                        monitor.brightness = wmi.current_brightness as u32;
                        monitor.max_brightness = 100;
                        monitor.supports_wmi = true;
                        monitor.source = BrightnessSource::Wmi;
                        monitor.wmi_instance = Some(wmi.instance_name.clone());
                    }
                    wmi_index += 1;
                }
            }
        }
        Ok(monitors)
    }

    fn set_brightness(&self, id: &str, value: u32) -> DisplayResult<()> {
        let percent = clamp_brightness(value);
        // 先查這台螢幕走哪條路徑（DDC 還是 WMI）。
        let target = self
            .monitors()?
            .into_iter()
            .find(|m| m.id == id)
            .ok_or_else(|| DisplayError(format!("找不到編號為 {id} 的螢幕")))?;
        match target.source {
            BrightnessSource::Wmi => {
                let instance = target
                    .wmi_instance
                    .ok_or_else(|| DisplayError("此螢幕沒有 WMI 亮度執行個體".to_string()))?;
                wmi::set_brightness(&instance, percent as u8)
            }
            BrightnessSource::Ddc => {
                let index = parse_index(id)?;
                with_physical_monitor(index, |handle| {
                    // 先讀最大值，把 0~100 換算成 DDC 原始值。
                    let mut current: u32 = 0;
                    let mut maximum: u32 = 100;
                    let ok = unsafe {
                        GetVCPFeatureAndVCPFeatureReply(
                            handle,
                            VCP_BRIGHTNESS,
                            None,
                            &mut current,
                            Some(&mut maximum),
                        )
                    };
                    if ok == 0 || maximum == 0 {
                        return Err(DisplayError("此螢幕不支援 DDC/CI 亮度調整".to_string()));
                    }
                    let raw = percent * maximum / 100;
                    let ok = unsafe { SetVCPFeature(handle, VCP_BRIGHTNESS, raw) };
                    if ok == 0 {
                        return Err(DisplayError(
                            "設定亮度失敗（DDC/CI 被螢幕拒絕）".to_string(),
                        ));
                    }
                    Ok(())
                })
            }
        }
    }
}
