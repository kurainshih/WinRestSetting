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
//! v0.12：螢幕名稱改讀 EDID（`DisplayConfigGetDeviceInfo` 的 monitorFriendlyDeviceName，
//! 就是 Windows「顯示器」設定頁看到的名稱），並支援 Win+P 的四種顯示方式切換
//! （`SetDisplayConfig` 的 `SDC_TOPOLOGY_*`），見 `windows/topology.rs`。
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
    /// 螢幕名稱：優先用 EDID 的名稱（例如「DELL U2720Q」），筆電內建螢幕沒有名稱時叫
    /// 「內建螢幕」，都讀不到才用 DDC/CI 的描述。同名的螢幕後面加（1）（2）區分。
    pub name: String,
    /// 是不是 Windows 的主螢幕。
    pub primary: bool,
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

/// Win+P 的四種顯示方式。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProjectionMode {
    /// 僅電腦螢幕（`SDC_TOPOLOGY_INTERNAL`）。
    PcScreenOnly,
    /// 同步顯示（`SDC_TOPOLOGY_CLONE`）。
    Duplicate,
    /// 延伸（`SDC_TOPOLOGY_EXTEND`）。
    Extend,
    /// 僅第二螢幕（`SDC_TOPOLOGY_EXTERNAL`）。
    SecondScreenOnly,
}

impl ProjectionMode {
    /// 依 Win+P 面板的順序。
    pub const ALL: [ProjectionMode; 4] = [
        ProjectionMode::PcScreenOnly,
        ProjectionMode::Duplicate,
        ProjectionMode::Extend,
        ProjectionMode::SecondScreenOnly,
    ];

    /// 跟 Windows 繁中 Win+P 面板用一樣的字。
    pub fn label(self) -> &'static str {
        match self {
            ProjectionMode::PcScreenOnly => "僅電腦螢幕",
            ProjectionMode::Duplicate => "同步顯示",
            ProjectionMode::Extend => "延伸",
            ProjectionMode::SecondScreenOnly => "僅第二螢幕",
        }
    }
}

/// 目前的多螢幕狀態。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Projection {
    /// 接著的螢幕數（含目前沒在顯示的，例如「僅電腦螢幕」時的第二台）。
    pub connected: usize,
    /// 目前的顯示方式；自訂排列（不是四種之一）時是 `None`。
    pub mode: Option<ProjectionMode>,
}

impl Projection {
    /// 接了兩台以上才需要顯示方式切換。
    pub fn is_multi(&self) -> bool {
        self.connected >= 2
    }
}

pub trait DisplayController: Send + Sync {
    fn monitors(&self) -> DisplayResult<Vec<Monitor>>;
    /// `value` 是 0~100 的百分比，實作內部再換算成 DDC 原始值或 WMI 亮度值。
    fn set_brightness(&self, id: &str, value: u32) -> DisplayResult<()>;
    /// 讀目前接了幾台螢幕、顯示方式是哪一種。
    fn projection(&self) -> DisplayResult<Projection>;
    /// 切換顯示方式（跟按 Win+P 選一樣）。螢幕會黑一下，切完後螢幕清單會變。
    fn set_projection(&self, mode: ProjectionMode) -> DisplayResult<()>;
}

/// 同名的螢幕（例如兩台同型號）後面加（1）（2）…，清單裡才分得出來。
/// 沒有重複的名稱維持原樣。
#[allow(dead_code)] // 只在 Windows 實作使用（範例資料本來就不重複）。
pub fn disambiguate_names(names: &mut [String]) {
    let mut totals: std::collections::HashMap<String, usize> = std::collections::HashMap::new();
    for name in names.iter() {
        *totals.entry(name.clone()).or_default() += 1;
    }
    let mut seen: std::collections::HashMap<String, usize> = std::collections::HashMap::new();
    for name in names.iter_mut() {
        if totals.get(name.as_str()).copied().unwrap_or(0) < 2 {
            continue;
        }
        let n = seen.entry(name.clone()).or_default();
        *n += 1;
        *name = format!("{name}（{n}）");
    }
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn duplicate_monitor_names_get_numbers() {
        let mut names = vec![
            "DELL U2720Q".to_string(),
            "內建螢幕".to_string(),
            "DELL U2720Q".to_string(),
        ];
        disambiguate_names(&mut names);
        assert_eq!(names, ["DELL U2720Q（1）", "內建螢幕", "DELL U2720Q（2）"]);
        let mut single = vec!["LG ULTRAGEAR".to_string()];
        disambiguate_names(&mut single);
        assert_eq!(single, ["LG ULTRAGEAR"]);
    }

    #[test]
    fn projection_modes_follow_win_p_order() {
        let labels: Vec<_> = ProjectionMode::ALL.iter().map(|m| m.label()).collect();
        assert_eq!(labels, ["僅電腦螢幕", "同步顯示", "延伸", "僅第二螢幕"]);
        assert!(
            !Projection {
                connected: 1,
                mode: None
            }
            .is_multi()
        );
        assert!(
            Projection {
                connected: 2,
                mode: Some(ProjectionMode::Extend)
            }
            .is_multi()
        );
    }
}
