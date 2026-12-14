//! 音量控制：EarTrumpet 風格的逐程式音量。
//!
//! Windows 實作使用 Core Audio API：
//! - `IMMDeviceEnumerator` 取得預設輸出裝置
//! - `IAudioEndpointVolume` 讀寫主音量 / 靜音
//! - `IAudioSessionManager2` + `IAudioSessionEnumerator` 列舉音訊工作階段
//! - `IAudioSessionControl2` 取得 process id / 顯示名稱
//! - `ISimpleAudioVolume` 讀寫每個工作階段的音量 / 靜音
//! - `IAudioMeterInformation` 讀取每個工作階段的即時峰值（音量正規化用）
//! - `IMMDeviceEnumerator::EnumAudioEndpoints` 列出啟用中的輸出／輸入裝置
//! - `IPolicyConfig`（未公開，Windows 自己的音效設定與 EarTrumpet 都用它）切換預設裝置
//!
//! 非 Windows 平台由 `stub` 提供範例資料，僅供 UI 開發與編譯檢查。

#[cfg(not(windows))]
mod stub;
#[cfg(windows)]
mod windows;

use std::fmt;

#[derive(Debug, Clone)]
pub struct AudioSession {
    /// v0.1 以 process id 當識別碼（同一 process 多個工作階段會視為同一筆）。
    pub id: String,
    pub name: String,
    pub process_name: String,
    pub process_id: u32,
    /// 0.0 ~ 1.0
    pub volume: f32,
    pub muted: bool,
    pub is_system_sounds: bool,
}

#[derive(Debug, Clone)]
pub struct MasterVolume {
    pub volume: f32,
    pub muted: bool,
    pub device_name: String,
}

/// 裝置方向：輸出（喇叭、耳機）或輸入（麥克風）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DeviceKind {
    Output,
    Input,
}

/// 一個啟用中的音訊裝置（端點）。
#[derive(Debug, Clone, PartialEq)]
pub struct AudioDevice {
    /// Windows 的端點 id（`{0.0.0.00000000}.{guid}`），切換時用。
    pub id: String,
    /// 顯示名稱，例如「喇叭 (Realtek USB2.0 Audio)」。
    pub name: String,
    /// 是不是目前的預設裝置。
    pub is_default: bool,
}

#[derive(Debug)]
pub struct AudioError(pub String);

impl fmt::Display for AudioError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "音量錯誤：{}", self.0)
    }
}

impl std::error::Error for AudioError {}

pub type AudioResult<T> = Result<T, AudioError>;

pub trait AudioController: Send + Sync {
    fn master(&self) -> AudioResult<MasterVolume>;
    fn set_master_volume(&self, volume: f32) -> AudioResult<()>;
    fn set_master_mute(&self, muted: bool) -> AudioResult<()>;
    fn sessions(&self) -> AudioResult<Vec<AudioSession>>;
    fn set_session_volume(&self, id: &str, volume: f32) -> AudioResult<()>;
    fn set_session_mute(&self, id: &str, muted: bool) -> AudioResult<()>;
    /// 目前的音訊峰值（0.0~1.0），給音量正規化用；工作階段沒在出聲時接近 0。
    /// 只在 Windows 的正規化背景執行緒使用，非 Windows 平台編譯時不會被用到。
    #[allow(dead_code)]
    fn session_peak(&self, id: &str) -> AudioResult<f32>;
    /// 目前的預設裝置；一個都沒有（例如沒接麥克風）時回傳 `None`。
    fn default_device(&self, kind: DeviceKind) -> AudioResult<Option<AudioDevice>>;
    /// 所有啟用中的裝置（停用、拔掉的不列），預設裝置的 `is_default` 為 true。
    fn devices(&self, kind: DeviceKind) -> AudioResult<Vec<AudioDevice>>;
    /// 把 `id` 設成預設裝置（一般、多媒體、通訊三種用途一起改，跟一般人期待的一樣：
    /// 選了哪個，所有程式就都用哪個）。
    fn set_default_device(&self, kind: DeviceKind, id: &str) -> AudioResult<()>;
}

/// 依平台回傳對應的控制器。
pub fn controller() -> Box<dyn AudioController> {
    #[cfg(windows)]
    {
        Box::new(windows::WindowsAudioController)
    }
    #[cfg(not(windows))]
    {
        Box::new(stub::StubAudioController)
    }
}

/// 裝置清單依名稱排序（不分大小寫），選單順序才不會每次打開都跳來跳去。
#[allow(dead_code)] // 只在 Windows 實作使用，非 Windows 平台編譯時不會被用到。
pub fn sort_devices(devices: &mut [AudioDevice]) {
    devices.sort_by_key(|d| d.name.to_lowercase());
}

#[allow(dead_code)] // 只在 Windows 實作使用，非 Windows 平台編譯時不會被用到。
pub fn clamp_volume(volume: f32) -> f32 {
    volume.clamp(0.0, 1.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn devices_sort_by_name_ignoring_case() {
        let device = |id: &str, name: &str| AudioDevice {
            id: id.to_string(),
            name: name.to_string(),
            is_default: false,
        };
        let mut devices = vec![
            device("3", "喇叭 (Realtek USB2.0 Audio)"),
            device("1", "lg ultragear (NVIDIA High Definition Audio)"),
            device("2", "Digital Output"),
        ];
        sort_devices(&mut devices);
        let ids: Vec<&str> = devices.iter().map(|d| d.id.as_str()).collect();
        assert_eq!(ids, ["2", "1", "3"]);
    }

    #[test]
    fn stub_switches_default_device() {
        let audio = controller();
        for kind in [DeviceKind::Output, DeviceKind::Input] {
            let devices = audio.devices(kind).unwrap();
            assert_eq!(devices.iter().filter(|d| d.is_default).count(), 1);
            let other = devices.iter().find(|d| !d.is_default).unwrap().clone();
            audio.set_default_device(kind, &other.id).unwrap();
            assert_eq!(
                audio.default_device(kind).unwrap(),
                Some(AudioDevice {
                    is_default: true,
                    ..other
                })
            );
            assert!(audio.set_default_device(kind, "no-such-device").is_err());
        }
    }
}
