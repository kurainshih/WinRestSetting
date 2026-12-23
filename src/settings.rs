//! 設定持久化：把使用者上次調好的音量 / 亮度存成 JSON，
//! 下次啟動時可再套用（v0.1 只存取，尚未自動套用，見 README 路線圖）。
//!
//! Windows：`%APPDATA%\WinRestSetting\settings.json`
//! 其他平台：`~/.config/win-rest-setting/settings.json`
//!
//! v0.4 新增：逐程式細部設定（靜音、步進、正規化）、逐螢幕細部設定
//! （亮度下限／上限、步進）、音量正規化、亮度排程。全部欄位都有
//! `#[serde(default)]`，v0.3 以前的設定檔可以直接沿用，缺的欄位補預設值。

use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Mutex;

use crate::netcontrol::Rules;

/// 同一個行程裡好幾條執行緒都會寫設定（面板、匣選單、主視窗）。寫入與「讀→改→寫」
/// 都要排隊，否則兩邊同時寫會互相蓋掉，或同時寫同一個暫存檔。
static WRITE_LOCK: Mutex<()> = Mutex::new(());

/// 亮度排程的一筆：開始～結束時間內把亮度設為 `brightness`。
/// `start_minutes` / `end_minutes` 是從午夜起算的分鐘數（0..1440）；
/// 開始大於結束代表跨夜時段（例如 22:00～07:00）。
/// `monitor` 為 None 代表全部可調螢幕，Some(id) 代表只套用該台螢幕。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ScheduleEntry {
    pub id: String,
    pub start_minutes: u32,
    pub end_minutes: u32,
    pub brightness: u32,
    #[serde(default)]
    pub monitor: Option<String>,
}

fn default_normalize_target() -> f32 {
    0.5
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Settings {
    #[serde(default)]
    pub master_volume: Option<f32>,
    /// key 是 process 名稱（例如 `chrome.exe`），不是 process id：
    /// process id 每次開程式都不同，重開機後無法對應，啟動套用必須用名稱。
    /// v0.1 存的是 process id（純數字），載入時會被濾掉。
    /// v0.4 起這也是該程式的「預設音量」：新出現的工作階段會自動套用。
    #[serde(default)]
    pub session_volumes: HashMap<String, f32>,
    #[serde(default)]
    pub monitor_brightness: HashMap<String, u32>,
    /// 逐程式靜音狀態（process 名稱 → 是否靜音），新出現的工作階段會自動套用。
    #[serde(default)]
    pub process_muted: HashMap<String, bool>,
    /// 逐程式音量步進（%，− / ＋ 按鈕一次調多少），預設 5。
    #[serde(default)]
    pub process_steps: HashMap<String, u32>,
    /// 逐程式自動正規化開關（process 名稱 → 是否開啟）。
    #[serde(default)]
    pub process_normalize: HashMap<String, bool>,
    /// 逐螢幕亮度下限（%），預設 0。
    #[serde(default)]
    pub monitor_min: HashMap<String, u32>,
    /// 逐螢幕亮度上限（%），預設 100。
    #[serde(default)]
    pub monitor_max: HashMap<String, u32>,
    /// 逐螢幕亮度步進（%，− / ＋ 按鈕一次調多少），預設 5。
    #[serde(default)]
    pub monitor_steps: HashMap<String, u32>,
    /// 自動音量正規化總開關。
    #[serde(default)]
    pub normalize_enabled: bool,
    /// 自動正規化的目標峰值（0.0~1.0），預設 0.5。
    #[serde(default = "default_normalize_target")]
    pub normalize_target: f32,
    /// 亮度排程總開關。
    #[serde(default)]
    pub schedule_enabled: bool,
    /// 亮度排程，依設定順序比對，第一筆符合的生效。
    #[serde(default)]
    pub brightness_schedule: Vec<ScheduleEntry>,
    /// 是否已提示過建立系統還原點（最佳化／自訂第一次套用前提示一次）。
    #[serde(default)]
    pub optimizer_restore_prompted: bool,
    /// 裝置電量低電量門檻（%），低於或等於此值跳通知，預設 20。
    #[serde(default = "default_battery_low_threshold")]
    pub battery_low_threshold: u32,
    /// 裝置電量輪詢間隔（秒），預設 60。
    #[serde(default = "default_battery_poll_secs")]
    pub battery_poll_secs: u32,
    /// 隱藏的裝置電量 key（不顯示、不通知）。
    #[serde(default)]
    pub battery_hidden: Vec<String>,
    /// 是否已跳過「程式在系統匣執行中」的第一次提示（v0.10 起啟動不開主視窗）。
    #[serde(default)]
    pub tray_hint_shown: bool,
    /// 工作列右下角即時顯示網速（預設開啟）。
    #[serde(default = "default_true")]
    pub net_speed_taskbar: bool,
    /// 各軟體的網路限制（小寫執行檔路徑 → 最大下載／上傳、斷網）；
    /// 要在網路面板按「開始」之後才有效，見 `netcontrol.rs`。
    #[serde(default)]
    pub net_rules: Rules,
}

fn default_true() -> bool {
    true
}

fn default_battery_low_threshold() -> u32 {
    20
}

fn default_battery_poll_secs() -> u32 {
    60
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            master_volume: None,
            session_volumes: HashMap::new(),
            monitor_brightness: HashMap::new(),
            process_muted: HashMap::new(),
            process_steps: HashMap::new(),
            process_normalize: HashMap::new(),
            monitor_min: HashMap::new(),
            monitor_max: HashMap::new(),
            monitor_steps: HashMap::new(),
            normalize_enabled: false,
            normalize_target: default_normalize_target(),
            schedule_enabled: false,
            brightness_schedule: Vec::new(),
            optimizer_restore_prompted: false,
            battery_low_threshold: default_battery_low_threshold(),
            battery_poll_secs: default_battery_poll_secs(),
            battery_hidden: Vec::new(),
            tray_hint_shown: false,
            net_speed_taskbar: true,
            net_rules: Rules::new(),
        }
    }
}

/// 逐程式音量步進（%），不在設定裡的程式用預設 5，範圍 1~25。
pub fn process_step(settings: &Settings, name: &str) -> u32 {
    settings
        .process_steps
        .get(name)
        .copied()
        .unwrap_or(5)
        .clamp(1, 25)
}

/// 逐螢幕亮度下限（%），預設 0。
pub fn monitor_min(settings: &Settings, id: &str) -> u32 {
    settings.monitor_min.get(id).copied().unwrap_or(0).min(100)
}

/// 逐螢幕亮度上限（%），預設 100。
pub fn monitor_max(settings: &Settings, id: &str) -> u32 {
    settings
        .monitor_max
        .get(id)
        .copied()
        .unwrap_or(100)
        .min(100)
}

/// 逐螢幕亮度步進（%），預設 5，範圍 1~25。
pub fn monitor_step(settings: &Settings, id: &str) -> u32 {
    settings
        .monitor_steps
        .get(id)
        .copied()
        .unwrap_or(5)
        .clamp(1, 25)
}

/// 把亮度值夾進該螢幕的上下限（也會先夾到 0~100）。
pub fn clamp_monitor(settings: &Settings, id: &str, value: u32) -> u32 {
    let value = value.clamp(0, 100);
    let min = monitor_min(settings, id);
    let max = monitor_max(settings, id).max(min);
    value.clamp(min, max)
}

pub fn settings_path() -> PathBuf {
    #[cfg(windows)]
    {
        if let Ok(appdata) = std::env::var("APPDATA") {
            return PathBuf::from(appdata)
                .join("WinRestSetting")
                .join("settings.json");
        }
    }
    let home = std::env::var("HOME").unwrap_or_else(|_| ".".to_string());
    PathBuf::from(home)
        .join(".config")
        .join("win-rest-setting")
        .join("settings.json")
}

pub fn load() -> Settings {
    let path = settings_path();
    let Ok(text) = std::fs::read_to_string(path) else {
        return Settings::default();
    };
    let mut settings: Settings = match serde_json::from_str(&text) {
        Ok(settings) => settings,
        Err(_) => {
            // 設定檔壞了（例如寫到一半斷電）：先留一份備份再用預設值，
            // 免得下一次存檔把使用者原本的設定整個蓋掉、救不回來。
            let path = settings_path();
            let _ = std::fs::copy(&path, path.with_extension("json.bad"));
            Settings::default()
        }
    };
    // v0.1 的 session_volumes key 是 process id（純數字），重開機後無效，濾掉。
    settings
        .session_volumes
        .retain(|key, _| !key.chars().all(|c| c.is_ascii_digit()));
    settings
}

/// 原子寫入：先寫暫存檔再改名，避免背景執行緒（正規化／排程）
/// 在寫入途中讀到一半的設定檔。
pub fn save(settings: &Settings) -> std::io::Result<()> {
    let _guard = WRITE_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    save_unlocked(settings)
}

/// 讀出目前設定、交給 `change` 修改、再寫回去，整段排隊執行（不會被別的執行緒插隊蓋掉）。
pub fn update(change: impl FnOnce(&mut Settings)) -> std::io::Result<()> {
    let _guard = WRITE_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    // 檔案在、但這一刻讀不到（防毒軟體鎖住、權限問題）：不要拿預設值蓋掉使用者的設定。
    if let Err(e) = std::fs::read(settings_path())
        && e.kind() != std::io::ErrorKind::NotFound
    {
        return Err(e);
    }
    let mut settings = load();
    change(&mut settings);
    save_unlocked(&settings)
}

fn save_unlocked(settings: &Settings) -> std::io::Result<()> {
    let path = settings_path();
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let text = serde_json::to_string_pretty(settings)
        .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))?;
    let tmp_path = path.with_extension("json.tmp");
    std::fs::write(&tmp_path, text)?;
    std::fs::rename(&tmp_path, path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn old_settings_file_loads_with_defaults() {
        // v0.3 的設定檔沒有 v0.4 欄位，載入後新欄位要是預設值。
        let text = r#"{
            "master_volume": 0.7,
            "session_volumes": {"chrome.exe": 0.5},
            "monitor_brightness": {"monitor-0": 80}
        }"#;
        let settings: Settings = serde_json::from_str(text).unwrap();
        assert_eq!(settings.master_volume, Some(0.7));
        assert!(!settings.normalize_enabled);
        assert_eq!(settings.normalize_target, 0.5);
        assert!(!settings.schedule_enabled);
        assert!(settings.brightness_schedule.is_empty());
        assert!(settings.process_muted.is_empty());
    }

    #[test]
    fn clamp_monitor_respects_min_max() {
        let mut settings = Settings::default();
        settings.monitor_min.insert("monitor-0".to_string(), 20);
        settings.monitor_max.insert("monitor-0".to_string(), 80);
        assert_eq!(clamp_monitor(&settings, "monitor-0", 10), 20);
        assert_eq!(clamp_monitor(&settings, "monitor-0", 90), 80);
        assert_eq!(clamp_monitor(&settings, "monitor-0", 50), 50);
        // 沒設定的螢幕用 0~100。
        assert_eq!(clamp_monitor(&settings, "monitor-9", 0), 0);
        assert_eq!(clamp_monitor(&settings, "monitor-9", 100), 100);
        // 上限小於下限時以上限為準（不會 panic）。
        settings.monitor_max.insert("monitor-0".to_string(), 10);
        assert_eq!(clamp_monitor(&settings, "monitor-0", 50), 20);
    }

    #[test]
    fn process_step_defaults_and_clamps() {
        let mut settings = Settings::default();
        assert_eq!(process_step(&settings, "chrome.exe"), 5);
        settings.process_steps.insert("chrome.exe".to_string(), 100);
        assert_eq!(process_step(&settings, "chrome.exe"), 25);
        settings.process_steps.insert("chrome.exe".to_string(), 0);
        assert_eq!(process_step(&settings, "chrome.exe"), 1);
    }
}
