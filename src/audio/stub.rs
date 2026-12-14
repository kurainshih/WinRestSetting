//! 非 Windows 平台的範例實作：不碰系統 API，只回傳範例資料，
//! 讓 UI 與專案結構可以在 Linux / macOS 上編譯與預覽。

use std::sync::Mutex;

use super::{
    AudioController, AudioDevice, AudioError, AudioResult, AudioSession, DeviceKind, MasterVolume,
};

/// 範例裝置（id, 名稱）。
const OUTPUTS: [(&str, &str); 3] = [
    ("out-1", "喇叭 (Realtek USB2.0 Audio)"),
    ("out-2", "數位輸出 (Realtek USB2.0 Audio)"),
    ("out-3", "LG ULTRAGEAR (NVIDIA High Definition Audio)"),
];
const INPUTS: [(&str, &str); 2] = [
    ("in-1", "麥克風 (AVerMedia Live Gamer)"),
    ("in-2", "麥克風 (Realtek USB2.0 Audio)"),
];

/// 範例的預設裝置（輸出, 輸入），切換後記在這裡，開發預覽時才看得到效果。
static DEFAULTS: Mutex<(&str, &str)> = Mutex::new(("out-1", "in-1"));

fn sample(kind: DeviceKind) -> &'static [(&'static str, &'static str)] {
    match kind {
        DeviceKind::Output => &OUTPUTS,
        DeviceKind::Input => &INPUTS,
    }
}

fn default_id(kind: DeviceKind) -> &'static str {
    let defaults = DEFAULTS.lock().map(|d| *d).unwrap_or(("out-1", "in-1"));
    match kind {
        DeviceKind::Output => defaults.0,
        DeviceKind::Input => defaults.1,
    }
}

pub struct StubAudioController;

impl AudioController for StubAudioController {
    fn master(&self) -> AudioResult<MasterVolume> {
        Ok(MasterVolume {
            volume: 0.65,
            muted: false,
            device_name: self
                .default_device(DeviceKind::Output)?
                .map(|d| d.name)
                .unwrap_or_else(|| "範例輸出裝置".to_string()),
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

    fn default_device(&self, kind: DeviceKind) -> AudioResult<Option<AudioDevice>> {
        Ok(self.devices(kind)?.into_iter().find(|d| d.is_default))
    }

    fn devices(&self, kind: DeviceKind) -> AudioResult<Vec<AudioDevice>> {
        let current = default_id(kind);
        Ok(sample(kind)
            .iter()
            .map(|(id, name)| AudioDevice {
                id: id.to_string(),
                name: name.to_string(),
                is_default: *id == current,
            })
            .collect())
    }

    fn set_default_device(&self, kind: DeviceKind, id: &str) -> AudioResult<()> {
        let Some((id, _)) = sample(kind).iter().find(|(known, _)| *known == id) else {
            return Err(AudioError(format!("找不到裝置：{id}")));
        };
        if let Ok(mut defaults) = DEFAULTS.lock() {
            match kind {
                DeviceKind::Output => defaults.0 = id,
                DeviceKind::Input => defaults.1 = id,
            }
        }
        Ok(())
    }
}
