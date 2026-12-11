//! 螢幕亮度控制：Twinkle Tray 風格的逐螢幕亮度。
//!
//! Windows 實作使用 DDC/CI：
//! - `EnumDisplayMonitors` 列舉螢幕
//! - `GetNumberOfPhysicalMonitorsFromHMONITOR` /
//!   `GetPhysicalMonitorsFromHMONITOR` 取得實體螢幕控制代碼
//! - VCP code `0x10`（亮度）經 `GetVCPFeatureAndVCPFeatureReply` /
//!   `SetVCPFeature` 讀寫
//!
//! 限制（與 Twinkle Tray 相同）：不支援 DDC/CI 的螢幕（多數筆電內建螢幕、
//! 部分透過轉接器的外接螢幕）無法用這條路徑調整，v0.1 會標示為不支援，
//! 筆電內建螢幕的 WMI 亮度是 v0.2 的工作。
//!
//! 非 Windows 平台由 `stub` 提供範例資料。

#[cfg(not(windows))]
mod stub;
#[cfg(windows)]
mod windows;

use std::fmt;

#[derive(Debug, Clone)]
pub struct Monitor {
    /// v0.1 以列舉順序當識別碼（`monitor-0`、`monitor-1`…）。
    pub id: String,
    pub name: String,
    /// 目前亮度（原始值，範圍 0..=max_brightness）。
    pub brightness: u32,
    pub max_brightness: u32,
    pub supports_ddc: bool,
}

impl Monitor {
    /// 換算成 0~100 的百分比，方便 UI 顯示。
    pub fn brightness_percent(&self) -> u32 {
        if self.max_brightness == 0 {
            return 0;
        }
        self.brightness * 100 / self.max_brightness
    }
}

#[derive(Debug)]
pub struct DisplayError(pub String);

impl fmt::Display for DisplayError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "螢幕錯誤：{}", self.0)
    }
}

impl std::error::Error for DisplayError {}

pub type DisplayResult<T> = Result<T, DisplayError>;

pub trait DisplayController: Send + Sync {
    fn monitors(&self) -> DisplayResult<Vec<Monitor>>;
    /// `value` 是 0~100 的百分比，實作內部再換算成 DDC 原始值。
    fn set_brightness(&self, id: &str, value: u32) -> DisplayResult<()>;
}

pub fn controller() -> Box<dyn DisplayController> {
    #[cfg(windows)]
    {
        Box::new(windows::WindowsDisplayController)
    }
    #[cfg(not(windows))]
    {
        Box::new(stub::StubDisplayController)
    }
}

#[allow(dead_code)] // 只在 Windows 實作使用，非 Windows 平台編譯時不會被用到。
pub fn clamp_brightness(value: u32) -> u32 {
    value.clamp(0, 100)
}
