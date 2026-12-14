//! 螢幕亮度控制：Twinkle Tray 風格的逐螢幕亮度。
//!
//! Windows 實作有兩條路徑：
//! - 外接螢幕：DDC/CI（VCP code `0x10`），見 `windows.rs`。
//! - 筆電內建螢幕：WMI `root\WMI` 的 `WmiMonitorBrightness` /
//!   `WmiMonitorBrightnessMethods`（`WmiSetBrightness`），見 `wmi.rs`。
//!
//! 限制：WMI 亮度是依 InstanceName 對應到螢幕，v0.2 以「不支援 DDC/CI 的
//! 螢幕依列舉順序對應 WMI 執行個體」啟發式配對；極少數多內建螢幕或
//! InstanceName 不規則的機器可能對錯螢幕，見 README。
//!
//! 非 Windows 平台由 `stub` 提供範例資料。

#[cfg(not(windows))]
mod stub;
#[cfg(windows)]
mod windows;

use std::fmt;

/// 亮度調整走哪條路徑。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BrightnessSource {
    /// 外接螢幕：DDC/CI。
    Ddc,
    /// 筆電內建螢幕：WMI。
    Wmi,
}

#[derive(Debug, Clone)]
pub struct Monitor {
    /// v0.2 以列舉順序當識別碼（`monitor-0`、`monitor-1`…）。
    pub id: String,
    pub name: String,
    /// 目前亮度（原始值，範圍 0..=max_brightness）。
    pub brightness: u32,
    pub max_brightness: u32,
    pub supports_ddc: bool,
    pub supports_wmi: bool,
    pub source: BrightnessSource,
    /// WMI 亮度才有：`WmiMonitorBrightness` 的 InstanceName，設定亮度時用。
    /// 只在 Windows 實作讀取，非 Windows 平台編譯時不會被用到。
    #[allow(dead_code)]
    pub wmi_instance: Option<String>,
}

impl Monitor {
    /// 換算成 0~100 的百分比，方便 UI 顯示。
    pub fn brightness_percent(&self) -> u32 {
        if self.max_brightness == 0 {
            return 0;
        }
        // 四捨五入：DDC 最大值不是 100 的螢幕（例如 0~255）用截斷會一直少 1%。
        (self.brightness * 100 + self.max_brightness / 2) / self.max_brightness
    }

    /// 這台螢幕能不能調亮度。
    pub fn adjustable(&self) -> bool {
        self.supports_ddc || self.supports_wmi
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
    /// `value` 是 0~100 的百分比，實作內部再換算成 DDC 原始值或 WMI 亮度值。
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
