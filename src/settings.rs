//! 設定持久化：把使用者上次調好的音量 / 亮度存成 JSON，
//! 下次啟動時可再套用（v0.1 只存取，尚未自動套用，見 README 路線圖）。
//!
//! Windows：`%APPDATA%\WinRestSetting\settings.json`
//! 其他平台：`~/.config/win-rest-setting/settings.json`

use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::PathBuf;

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Settings {
    #[serde(default)]
    pub master_volume: Option<f32>,
    /// key 是 process 名稱（例如 `chrome.exe`），不是 process id：
    /// process id 每次開程式都不同，重開機後無法對應，啟動套用必須用名稱。
    /// v0.1 存的是 process id（純數字 key），載入時會被濾掉。
    #[serde(default)]
    pub session_volumes: HashMap<String, f32>,
    #[serde(default)]
    pub monitor_brightness: HashMap<String, u32>,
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
    let mut settings: Settings = serde_json::from_str(&text).unwrap_or_default();
    // v0.1 的 session_volumes key 是 process id（純數字），重開機後無效，濾掉。
    settings
        .session_volumes
        .retain(|key, _| !key.chars().all(|c| c.is_ascii_digit()));
    settings
}

pub fn save(settings: &Settings) -> std::io::Result<()> {
    let path = settings_path();
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let text = serde_json::to_string_pretty(settings)
        .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))?;
    std::fs::write(path, text)
}
