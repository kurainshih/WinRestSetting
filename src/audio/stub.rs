//! 非 Windows 平台的範例實作：不碰系統 API，只回傳範例資料，
//! 讓 UI 與專案結構可以在 Linux / macOS 上編譯與預覽。

use super::{AudioController, AudioResult, AudioSession, MasterVolume};

pub struct StubAudioController;

impl AudioController for StubAudioController {
    fn master(&self) -> AudioResult<MasterVolume> {
        Ok(MasterVolume {
            volume: 0.65,
            muted: false,
            device_name: "範例輸出裝置".to_string(),
        })
    }

    fn set_master_volume(&self, _volume: f32) -> AudioResult<()> {
        Ok(())
    }

    fn set_master_mute(&self, _muted: bool) -> AudioResult<()> {
        Ok(())
    }

    fn sessions(&self) -> AudioResult<Vec<AudioSession>> {
        Ok(vec![
            AudioSession {
                id: "1234".to_string(),
                name: "範例音樂播放器".to_string(),
                process_name: "sample-music.exe".to_string(),
                process_id: 1234,
                volume: 0.8,
                muted: false,
                is_system_sounds: false,
            },
            AudioSession {
                id: "5678".to_string(),
                name: "範例瀏覽器".to_string(),
                process_name: "sample-browser.exe".to_string(),
                process_id: 5678,
                volume: 0.5,
                muted: false,
                is_system_sounds: false,
            },
            AudioSession {
                id: "0".to_string(),
                name: "系統音效".to_string(),
                process_name: "系統音效".to_string(),
                process_id: 0,
                volume: 0.7,
                muted: false,
                is_system_sounds: true,
            },
        ])
    }

    fn set_session_volume(&self, _id: &str, _volume: f32) -> AudioResult<()> {
        Ok(())
    }

    fn set_session_mute(&self, _id: &str, _muted: bool) -> AudioResult<()> {
        Ok(())
    }

    fn session_peak(&self, _id: &str) -> AudioResult<f32> {
        Ok(0.0)
    }
}
