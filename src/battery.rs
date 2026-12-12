//! 裝置電量監控：無線滑鼠／鍵盤／耳機／手把的電量。
//!
//! 參考 BatteryHub（krisgfx9/Wireless-Device-Battery-Monitor，GPL-3.0）的
//! 功能構想，但程式碼全部 clean-room 重寫，只參考協定行為本身，
//! 不翻譯對方原始碼；WinRestSetting 維持 MIT。
//!
//! 第 1 階段（通用 fallback，不用任何廠商協定）：
//! - 藍牙裝置：SetupAPI 列舉藍牙裝置，讀 Windows 裝置屬性裡的電量
//!   （DEVPROPKEY `{104EA319-6EE2-4701-BD47-8DDBF425BBE5}, 2`，
//!   就是「設定」App 顯示的那個值）。
//! - Xbox 手把：`XInputGetBatteryInformation`（只有粗略等級，換算成約略百分比）。
//! - HID 通用電量：列舉 HID 裝置，讀標準電量 usage
//!   （Generic Device Controls `Battery Strength`、
//!   Battery System `Absolute State Of Charge`）。
//!
//! 之後階段再補 Logitech／Razer 等廠商協定與 WinRT BLE 直讀。
//! 非 Windows 平台由 `stub` 提供範例資料，僅供 UI 開發與編譯檢查。

#[cfg(not(windows))]
mod stub;
#[cfg(windows)]
mod windows;

use std::fmt;

/// 裝置種類（依名稱與 HID usage 推測，僅供顯示）。
/// 非 Windows 的 stub 只用到其中幾種，其餘在 Windows 實作才會建構。
#[allow(dead_code)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DeviceKind {
    Mouse,
    Keyboard,
    Headset,
    Controller,
    Other,
}

impl DeviceKind {
    pub fn label(self) -> &'static str {
        match self {
            DeviceKind::Mouse => "滑鼠",
            DeviceKind::Keyboard => "鍵盤",
            DeviceKind::Headset => "耳機",
            DeviceKind::Controller => "手把",
            DeviceKind::Other => "裝置",
        }
    }
}

/// 一台無線裝置的電量狀態。
#[derive(Debug, Clone)]
pub struct BatteryDevice {
    /// 穩定識別碼（裝置 instance id／XInput 槽位／HID VID:PID），
    /// 給隱藏清單與低電量通知去重用。
    pub key: String,
    pub name: String,
    pub kind: DeviceKind,
    /// 0~100；`None` 代表讀不到百分比（例如有線手把）。
    pub percent: Option<u8>,
    /// 是否充電中。通用路徑多半讀不到充電狀態，預設 false。
    pub charging: bool,
    pub connected: bool,
    /// 資料來源（「藍牙」／「XInput」／「HID」）。
    pub source: &'static str,
}

#[derive(Debug)]
pub struct BatteryError(pub String);

impl fmt::Display for BatteryError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "裝置電量錯誤：{}", self.0)
    }
}

impl std::error::Error for BatteryError {}

pub type BatteryResult<T> = Result<T, BatteryError>;

pub trait BatteryController: Send + Sync {
    /// 列出目前讀得到電量的無線裝置。
    fn devices(&self) -> BatteryResult<Vec<BatteryDevice>>;
}

/// 取得目前平台的電量控制器。
pub fn controller() -> Box<dyn BatteryController> {
    #[cfg(windows)]
    {
        Box::new(windows::WindowsBatteryController)
    }
    #[cfg(not(windows))]
    {
        Box::new(stub::StubBatteryController)
    }
}

/// 依裝置名稱關鍵字推測種類（顯示用，猜錯不影響功能）。
/// 只在 Windows 實作使用。
#[allow(dead_code)]
pub fn kind_from_name(name: &str) -> DeviceKind {
    let lower = name.to_lowercase();
    if lower.contains("mouse") || name.contains("滑鼠") {
        DeviceKind::Mouse
    } else if lower.contains("keyboard") || name.contains("鍵盤") {
        DeviceKind::Keyboard
    } else if lower.contains("headset")
        || lower.contains("headphone")
        || lower.contains("buds")
        || lower.contains("airpods")
        || name.contains("耳機")
    {
        DeviceKind::Headset
    } else if lower.contains("controller")
        || lower.contains("gamepad")
        || lower.contains("xbox")
        || name.contains("手把")
    {
        DeviceKind::Controller
    } else {
        DeviceKind::Other
    }
}
