//! 音量正規化：讓不同程式的響度趨近一致。
//!
//! 兩種做法：
//! - 一鍵正規化：把全部正在跑的程式音量設成主音量（立即執行，
//!   例如看影片時把突然大聲的程式拉回來）。
//! - 自動正規化：背景每秒讀各程式的即時峰值（`IAudioMeterInformation`），
//!   把音量往目標峰值方向微調（每 tick 最多 ±2%，避免聽感跳動），
//!   只對在設定裡開啟正規化的程式生效，靜音或沒在出聲的程式跳過。
//!   正規化只改系統音量，不改 `session_volumes` 裡的預設值。

use crate::audio;
use crate::settings;

/// 一鍵正規化：把全部正在跑的程式音量設成目前的主音量。
/// 回傳調整的程式數。
pub fn normalize_all_to_master() -> Result<usize, String> {
    let master = audio::controller().master().map_err(|e| e.to_string())?;
    let sessions = audio::controller().sessions().map_err(|e| e.to_string())?;
    let mut count = 0;
    for session in &sessions {
        if session.muted {
            continue;
        }
        if audio::controller()
            .set_session_volume(&session.id, master.volume)
            .is_ok()
        {
            count += 1;
        }
    }
    Ok(count)
}

/// 自動正規化的一個 tick：讀設定、讀各程式峰值、微調音量。
/// 回傳是否有任何程式的音量被改動（有的話主視窗要重新整理畫面）。
/// 只在 Windows 的匣背景執行緒呼叫，非 Windows 平台編譯時不會被用到。
#[allow(dead_code)]
pub fn tick() -> bool {
    let settings = settings::load();
    if !settings.normalize_enabled {
        return false;
    }
    let target = settings.normalize_target.clamp(0.1, 0.9);
    let Ok(sessions) = audio::controller().sessions() else {
        return false;
    };
    let mut changed = false;
    for session in &sessions {
        if session.muted {
            continue;
        }
        let normalize = settings
            .process_normalize
            .get(&session.process_name)
            .copied()
            .unwrap_or(false);
        if !normalize {
            continue;
        }
        let Ok(peak) = audio::controller().session_peak(&session.id) else {
            continue;
        };
        if peak < 0.02 {
            continue;
        }
        let error = target - peak;
        if error.abs() < 0.02 {
            continue;
        }
        // 往目標方向微調，每 tick 最多 ±2%，音量夾在 5%~100%。
        let delta = (error * 0.5).clamp(-0.02, 0.02);
        let next = (session.volume + delta).clamp(0.05, 1.0);
        if (next - session.volume).abs() < 0.001 {
            continue;
        }
        if audio::controller()
            .set_session_volume(&session.id, next)
            .is_ok()
        {
            changed = true;
        }
    }
    changed
}
