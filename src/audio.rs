//! 音量控制：EarTrumpet 風格的逐程式音量。
//!
//! Windows 實作使用 Core Audio API：
//! - `IMMDeviceEnumerator` 取得預設輸出裝置
//! - `IAudioEndpointVolume` 讀寫主音量 / 靜音
//! - `IAudioSessionManager2` + `IAudioSessionEnumerator` 列舉音訊工作階段
//! - `IAudioSessionControl2` 取得 process id / 顯示名稱
//! - `ISimpleAudioVolume` 讀寫每個工作階段的音量 / 靜音
//! - `IAudioMeterInformation` 讀取每個工作階段的即時峰值（音量正規化用）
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

#[allow(dead_code)] // 只在 Windows 實作使用，非 Windows 平台編譯時不會被用到。
pub fn clamp_volume(volume: f32) -> f32 {
    volume.clamp(0.0, 1.0)
}
