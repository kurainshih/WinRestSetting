#![allow(dead_code)]
// 排程引擎只在 Windows 的匣背景執行緒使用，非 Windows 平台編譯時不會被用到。

//! 亮度排程：依時間自動調整亮度。
//!
//! 行為：
//! - 每個時段有開始／結束時間（分鐘數）與目標亮度，開始大於結束
//!   代表跨夜時段（例如 22:00～07:00）。
//! - 進入時段時套用一次；時段內手動調整不會被覆寫，要等下一個時段
//!   切換才會再套用。離開所有時段時不做任何事（亮度維持手動值）。
//! - 目標亮度會先夾進各螢幕的上下限（細部設定）。

use crate::display;
use crate::settings::{self, ScheduleEntry};

/// 目前時間（從午夜起算的分鐘數）。非 Windows 回傳 None（排程不執行）。
pub fn now_minutes() -> Option<u32> {
    #[cfg(windows)]
    {
        use windows::Win32::System::SystemInformation::GetLocalTime;
        let now = unsafe { GetLocalTime() };
        Some(now.wHour as u32 * 60 + now.wMinute as u32)
    }
    #[cfg(not(windows))]
    {
        None
    }
}

/// 這個時間點生效的排程（依設定順序，第一筆符合的生效）。
/// 時段是 [start, end)，開始大於結束時代表跨夜。
pub fn active_entry(settings: &settings::Settings, minutes_now: u32) -> Option<&ScheduleEntry> {
    settings.brightness_schedule.iter().find(|entry| {
        let start = entry.start_minutes % 1440;
        let end = entry.end_minutes % 1440;
        if start <= end {
            minutes_now >= start && minutes_now < end
        } else {
            minutes_now >= start || minutes_now < end
        }
    })
}

/// 排程引擎：記住上次生效的時段，只有時段切換時才套用亮度。
pub struct Scheduler {
    last_active: Option<String>,
    /// 目前時段已經套用成功的螢幕；重試時跳過，不蓋掉使用者之後手動調的亮度。
    applied: Vec<String>,
    /// 目前時段還能重試幾次（每 30 秒一次）。
    retries_left: u32,
}

/// 時段切換時套用失敗的螢幕最多再試幾次（約 5 分鐘）。
const MAX_RETRIES: u32 = 10;

impl Scheduler {
    pub fn new() -> Self {
        Self {
            last_active: None,
            applied: Vec::new(),
            retries_left: 0,
        }
    }

    /// 一個 tick：回傳是否有套用亮度（有的話主視窗要重新整理畫面）。
    pub fn tick(&mut self) -> bool {
        let settings = settings::load();
        if !settings.schedule_enabled {
            return false;
        }
        let Some(now) = now_minutes() else {
            return false;
        };
        let active = active_entry(&settings, now);
        let active_id = active.map(|entry| entry.id.clone());
        if active_id != self.last_active {
            self.last_active = active_id;
            self.applied.clear();
            self.retries_left = MAX_RETRIES + 1;
        }
        if self.retries_left == 0 {
            return false;
        }
        let Some(entry) = active else {
            self.retries_left = 0;
            return false;
        };
        self.retries_left -= 1;
        // 列不出螢幕（剛從睡眠醒來、螢幕還沒接上）或有螢幕設定失敗時，下一個 tick 再試；
        // 以前先記下「已套用」才套用，失敗一次這個時段就整段不會再套用。
        let Ok(monitors) = display::controller().monitors() else {
            return false;
        };
        let mut changed = false;
        let mut failed = false;
        for monitor in monitors.iter().filter(|m| m.adjustable()) {
            if let Some(want) = &entry.monitor
                && want != &monitor.id
            {
                continue;
            }
            if self.applied.contains(&monitor.id) {
                continue;
            }
            let value = settings::clamp_monitor(&settings, &monitor.id, entry.brightness);
            if display::controller()
                .set_brightness(&monitor.id, value)
                .is_ok()
            {
                changed = true;
                self.applied.push(monitor.id.clone());
            } else {
                failed = true;
            }
        }
        if !failed {
            self.retries_left = 0;
        }
        changed
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::settings::ScheduleEntry;

    fn entry(id: &str, start: u32, end: u32, brightness: u32) -> ScheduleEntry {
        ScheduleEntry {
            id: id.to_string(),
            start_minutes: start,
            end_minutes: end,
            brightness,
            monitor: None,
        }
    }

    fn settings_with(entries: Vec<ScheduleEntry>) -> settings::Settings {
        settings::Settings {
            brightness_schedule: entries,
            ..Default::default()
        }
    }

    #[test]
    fn active_entry_day_window() {
        let settings = settings_with(vec![entry("day", 9 * 60, 18 * 60, 80)]);
        assert!(active_entry(&settings, 8 * 60 + 59).is_none());
        assert_eq!(active_entry(&settings, 9 * 60).unwrap().id, "day");
        assert_eq!(active_entry(&settings, 17 * 60 + 59).unwrap().id, "day");
        assert!(active_entry(&settings, 18 * 60).is_none());
    }

    #[test]
    fn active_entry_overnight_window() {
        let settings = settings_with(vec![entry("night", 22 * 60, 7 * 60, 30)]);
        assert_eq!(active_entry(&settings, 22 * 60).unwrap().id, "night");
        assert_eq!(active_entry(&settings, 2 * 60).unwrap().id, "night");
        assert_eq!(active_entry(&settings, 6 * 60 + 59).unwrap().id, "night");
        assert!(active_entry(&settings, 7 * 60).is_none());
        assert!(active_entry(&settings, 12 * 60).is_none());
    }

    #[test]
    fn active_entry_first_match_wins() {
        let settings = settings_with(vec![
            entry("first", 20 * 60, 23 * 60, 50),
            entry("second", 21 * 60, 22 * 60, 30),
        ]);
        assert_eq!(active_entry(&settings, 21 * 60 + 30).unwrap().id, "first");
    }
}
