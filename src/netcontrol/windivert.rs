//! WinDivert.dll 的最小介面（執行時才載入，不連結 .lib）。
//!
//! 只有提權的 helper 會用到。DLL 一律從 `driver::install_dir()` 用完整路徑載入，
//! 載入前已經驗證過檢查碼。結構與常數照 WinDivert 2.2.2 的 `windivert.h`。

use std::ffi::{CStr, c_char, c_void};
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use std::path::Path;
use std::sync::Arc;

use windows::Win32::Foundation::{GetLastError, HANDLE};
use windows::Win32::System::LibraryLoader::{
    GetProcAddress, LOAD_WITH_ALTERED_SEARCH_PATH, LoadLibraryExW,
};
use windows::core::{BOOL, HSTRING, PCSTR, s};

/// `ERROR_NO_DATA`：handle 已經 shutdown，而且佇列空了（正常結束）。
pub const ERROR_NO_DATA: u32 = 232;
/// `WINDIVERT_MTU_MAX`。
pub const MAX_PACKET: usize = 40 + 0xffff;

const FLAG_SNIFF: u64 = 0x1;
const FLAG_RECV_ONLY: u64 = 0x4;
const SHUTDOWN_RECV: u32 = 0x1;
const PARAM_QUEUE_LENGTH: u32 = 0;
const PARAM_QUEUE_SIZE: u32 = 2;

pub const EVENT_FLOW_DELETED: u8 = 2;
pub const EVENT_SOCKET_LISTEN: u8 = 5;
pub const EVENT_SOCKET_CLOSE: u8 = 7;

/// 開啟的方式。每一種都把層別跟旗標綁在一起，不會配錯：
/// `Sockets` 少了 SNIFF 會變成「擋下所有連線」，`Flows` 少了旗標會開不起來。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    /// 只複製封包來看，原封包照常通過。
    Watch,
    /// 攔下封包，要自己送回去才會通過。
    Divert,
    /// 連線建立／結束的通知（帶 PID）。
    Flows,
    /// 開始連線、綁定連接埠的通知（帶 PID，比第一個封包早）。
    Sockets,
}

impl Mode {
    fn layer_and_flags(self) -> (u32, u64) {
        match self {
            Mode::Watch => (0, FLAG_SNIFF | FLAG_RECV_ONLY),
            Mode::Divert => (0, 0),
            Mode::Flows => (2, FLAG_SNIFF | FLAG_RECV_ONLY),
            Mode::Sockets => (3, FLAG_SNIFF | FLAG_RECV_ONLY),
        }
    }

    /// 迴路（127.0.0.1）不經過網路，不看也不攔；攔了再送回去還會弄壞某些防毒軟體的
    /// 本機 Proxy（Throttle 遇過）。
    fn filter(self) -> &'static CStr {
        match self {
            Mode::Watch | Mode::Divert => c"!loopback",
            Mode::Flows | Mode::Sockets => c"true",
        }
    }
}

/// `WINDIVERT_ADDRESS`（80 位元組）。
#[repr(C)]
#[derive(Clone, Copy)]
pub struct Address {
    timestamp: i64,
    /// Layer:8、Event:8，接著是 Sniffed、Outbound、Loopback、Impostor、IPv6…各 1 位元。
    bits: u32,
    reserved: u32,
    data: [u32; 16],
}

const _: () = assert!(std::mem::size_of::<Address>() == 80);

/// Flows／Sockets 通知的內容。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Connection {
    pub pid: u32,
    pub protocol: u8,
    pub local: SocketAddr,
    pub remote: SocketAddr,
}

impl Address {
    pub const EMPTY: Address = Address {
        timestamp: 0,
        bits: 0,
        reserved: 0,
        data: [0; 16],
    };

    pub fn event(&self) -> u8 {
        (self.bits >> 8) as u8
    }

    pub fn outbound(&self) -> bool {
        self.bits & (1 << 17) != 0
    }

    fn ipv6(&self) -> bool {
        self.bits & (1 << 20) != 0
    }

    /// `WINDIVERT_DATA_FLOW`／`WINDIVERT_DATA_SOCKET`（兩者排列一樣）：
    /// 兩個 u64 端點編號、PID、本機位址 4×u32、遠端位址 4×u32、兩個 u16 埠、協定。
    pub fn connection(&self) -> Connection {
        let word = |at: usize| self.data[at];
        let address = |at: usize| {
            if self.ipv6() {
                // 主機位元組順序，最高的 32 位元放在最後一格。
                let bits = (0..4)
                    .rev()
                    .fold(0u128, |acc, i| (acc << 32) | u128::from(word(at + i)));
                IpAddr::V6(Ipv6Addr::from(bits))
            } else {
                IpAddr::V4(Ipv4Addr::from(word(at)))
            }
        };
        let ports = word(13);
        Connection {
            pid: word(4),
            protocol: word(14) as u8,
            local: SocketAddr::new(address(5), ports as u16),
            remote: SocketAddr::new(address(9), (ports >> 16) as u16),
        }
    }
}

/// `GetProcAddress` 回傳的函式指標，要再轉成真正的型別。
type Symbol = unsafe extern "system" fn() -> isize;
type OpenFn = unsafe extern "C" fn(*const c_char, u32, i16, u64) -> HANDLE;
type RecvFn = unsafe extern "C" fn(HANDLE, *mut c_void, u32, *mut u32, *mut Address) -> BOOL;
type SendFn = unsafe extern "C" fn(HANDLE, *const c_void, u32, *mut u32, *const Address) -> BOOL;
type ShutdownFn = unsafe extern "C" fn(HANDLE, u32) -> BOOL;
type CloseFn = unsafe extern "C" fn(HANDLE) -> BOOL;
type SetParamFn = unsafe extern "C" fn(HANDLE, u32, u64) -> BOOL;
type ChecksumsFn = unsafe extern "C" fn(*mut c_void, u32, *mut Address, u64) -> BOOL;

/// 載入好的 WinDivert.dll。整個 helper 執行期間都不卸載。
pub struct Library {
    open: OpenFn,
    recv: RecvFn,
    send: SendFn,
    shutdown: ShutdownFn,
    close: CloseFn,
    set_param: SetParamFn,
    checksums: ChecksumsFn,
}

impl Library {
    pub fn load(dll: &Path) -> Result<Arc<Self>, String> {
        unsafe {
            let module = LoadLibraryExW(
                &HSTRING::from(dll.as_os_str()),
                None,
                LOAD_WITH_ALTERED_SEARCH_PATH,
            )
            .map_err(|e| format!("載入 WinDivert.dll 失敗：{e}"))?;
            let find = |name: PCSTR| {
                GetProcAddress(module, name).ok_or("WinDivert.dll 版本不對，缺少需要的函式。")
            };
            // SAFETY: 型別照 windivert.h 2.2.2；DLL 的檢查碼已經驗證過，就是這一版。
            Ok(Arc::new(Self {
                open: std::mem::transmute::<Symbol, OpenFn>(find(s!("WinDivertOpen"))?),
                recv: std::mem::transmute::<Symbol, RecvFn>(find(s!("WinDivertRecv"))?),
                send: std::mem::transmute::<Symbol, SendFn>(find(s!("WinDivertSend"))?),
                shutdown: std::mem::transmute::<Symbol, ShutdownFn>(find(s!("WinDivertShutdown"))?),
                close: std::mem::transmute::<Symbol, CloseFn>(find(s!("WinDivertClose"))?),
                set_param: std::mem::transmute::<Symbol, SetParamFn>(find(s!(
                    "WinDivertSetParam"
                ))?),
                checksums: std::mem::transmute::<Symbol, ChecksumsFn>(find(s!(
                    "WinDivertHelperCalcChecksums"
                ))?),
            }))
        }
    }
}

/// 一個開著的 WinDivert handle；drop 時關閉，系統網路立刻恢復原狀。
pub struct Divert {
    library: Arc<Library>,
    handle: HANDLE,
}

// SAFETY: WinDivert 文件說明 handle 可以同時在多條執行緒收、送、shutdown。
unsafe impl Send for Divert {}
unsafe impl Sync for Divert {}

impl Divert {
    /// 失敗時回傳 Windows 錯誤碼（見 `driver::explain_open_error`）。
    pub fn open(library: &Arc<Library>, mode: Mode) -> Result<Self, u32> {
        let (layer, flags) = mode.layer_and_flags();
        unsafe {
            let handle = (library.open)(mode.filter().as_ptr(), layer, 0, flags);
            if handle.is_invalid() {
                return Err(GetLastError().0);
            }
            let divert = Self {
                library: library.clone(),
                handle,
            };
            // 佇列加大（最多 16384 個／32 MB）：高速下載時來不及處理的封包會被驅動丟掉。
            let _ = (library.set_param)(handle, PARAM_QUEUE_LENGTH, 16_384);
            let _ = (library.set_param)(handle, PARAM_QUEUE_SIZE, 32 * 1024 * 1024);
            Ok(divert)
        }
    }

    /// 等下一個封包或通知，回傳長度；失敗時回傳錯誤碼（正常結束是 `ERROR_NO_DATA`）。
    pub fn recv(&self, buffer: &mut [u8], address: &mut Address) -> Result<usize, u32> {
        let mut length = 0u32;
        // 通知類的層沒有封包內容，照文件傳 NULL。
        let target = if buffer.is_empty() {
            std::ptr::null_mut()
        } else {
            buffer.as_mut_ptr().cast()
        };
        let ok = unsafe {
            (self.library.recv)(
                self.handle,
                target,
                buffer.len() as u32,
                &mut length,
                address,
            )
        };
        if ok.as_bool() {
            Ok((length as usize).min(buffer.len()))
        } else {
            Err(unsafe { GetLastError() }.0)
        }
    }

    /// 把封包送回網路。先重算檢查碼：網卡卸載時攔到的封包檢查碼可能還沒填，
    /// 直接送回去會被後面的環節丟掉（Throttle 遇過）。
    pub fn send(&self, data: &mut [u8], address: &mut Address) -> bool {
        unsafe {
            let _ =
                (self.library.checksums)(data.as_mut_ptr().cast(), data.len() as u32, address, 0);
            (self.library.send)(
                self.handle,
                data.as_ptr().cast(),
                data.len() as u32,
                std::ptr::null_mut(),
                address,
            )
            .as_bool()
        }
    }

    /// 不再收新的封包；已經在佇列裡的還收得到，收完 `recv` 會回 `ERROR_NO_DATA`。
    pub fn stop_receiving(&self) {
        unsafe {
            let _ = (self.library.shutdown)(self.handle, SHUTDOWN_RECV);
        }
    }
}

impl Drop for Divert {
    fn drop(&mut self) {
        unsafe {
            let _ = (self.library.close)(self.handle);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn address_bits_and_flow_data_are_decoded() {
        let mut address = Address::EMPTY;
        // Layer=2（FLOW）、Event=1、Outbound。
        address.bits = 2 | (1 << 8) | (1 << 17);
        address.data[4] = 1234;
        address.data[5] = u32::from(Ipv4Addr::new(10, 0, 0, 2));
        address.data[6] = 0xffff;
        address.data[9] = u32::from(Ipv4Addr::new(1, 1, 1, 1));
        address.data[13] = 5000 | (443 << 16);
        address.data[14] = 6;
        assert_eq!(address.event(), 1);
        assert!(address.outbound());
        assert_eq!(
            address.connection(),
            Connection {
                pid: 1234,
                protocol: 6,
                local: "10.0.0.2:5000".parse().unwrap(),
                remote: "1.1.1.1:443".parse().unwrap(),
            }
        );
        address.bits |= 1 << 20;
        address.data[5..9].copy_from_slice(&[1, 0, 0, 0xfe80_0000]);
        assert_eq!(
            address.connection().local,
            "[fe80::1]:5000".parse().unwrap()
        );
    }

    #[test]
    fn notification_modes_never_block_traffic() {
        for mode in [Mode::Watch, Mode::Flows, Mode::Sockets] {
            let (_, flags) = mode.layer_and_flags();
            assert_eq!(flags & FLAG_SNIFF, FLAG_SNIFF, "{mode:?}");
        }
    }
}
