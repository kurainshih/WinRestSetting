//! Windows Core Audio 實作（EarTrumpet 風格）。

use super::{AudioController, AudioError, AudioResult, AudioSession, MasterVolume, clamp_volume};
use std::ffi::OsString;
use std::os::windows::ffi::OsStringExt;
use std::path::Path;
use std::sync::Once;
use windows::Win32::Foundation::CloseHandle;
use windows::Win32::Media::Audio::Endpoints::{IAudioEndpointVolume, IAudioMeterInformation};
use windows::Win32::Media::Audio::{
    IAudioSessionControl2, IAudioSessionManager2, IMMDevice, IMMDeviceEnumerator,
    ISimpleAudioVolume, MMDeviceEnumerator, eConsole, eRender,
};
use windows::Win32::System::Com::{
    CLSCTX_ALL, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx, CoTaskMemFree,
};
use windows::Win32::System::Threading::{
    OpenProcess, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW,
};
use windows::core::{Interface, PWSTR};

pub struct WindowsAudioController;

static COM_INIT: Once = Once::new();

fn ensure_com() {
    COM_INIT.call_once(|| unsafe {
        // 失敗也繼續：呼叫端若在已初始化的執行緒上，CoInitializeEx 會回傳 S_FALSE。
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
    });
}

fn default_device() -> AudioResult<IMMDevice> {
    ensure_com();
    unsafe {
        let enumerator: IMMDeviceEnumerator =
            CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)
                .map_err(|e| AudioError(format!("建立音訊裝置列舉器失敗：{e}")))?;
        enumerator
            .GetDefaultAudioEndpoint(eRender, eConsole)
            .map_err(|e| AudioError(format!("取得預設輸出裝置失敗：{e}")))
    }
}

fn endpoint_volume() -> AudioResult<IAudioEndpointVolume> {
    let device = default_device()?;
    unsafe {
        device
            .Activate(CLSCTX_ALL, None)
            .map_err(|e| AudioError(format!("啟用主音量介面失敗：{e}")))
    }
}

fn pwstr_to_string(p: PWSTR) -> String {
    if p.is_null() {
        return String::new();
    }
    let text = unsafe {
        let mut len = 0usize;
        while *p.0.add(len) != 0 {
            len += 1;
        }
        let slice = std::slice::from_raw_parts(p.0, len);
        String::from_utf16_lossy(slice)
    };
    unsafe {
        let _ = CoTaskMemFree(Some(p.0 as *const std::ffi::c_void));
    }
    text
}

fn process_name(pid: u32) -> String {
    if pid == 0 {
        return "系統音效".to_string();
    }
    unsafe {
        let Ok(handle) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) else {
            return format!("PID {pid}");
        };
        let mut buf = vec![0u16; 512];
        let mut size = buf.len() as u32;
        let result = QueryFullProcessImageNameW(
            handle,
            PROCESS_NAME_WIN32,
            PWSTR(buf.as_mut_ptr()),
            &mut size,
        );
        let _ = CloseHandle(handle);
        if result.is_err() {
            return format!("PID {pid}");
        }
        let full = OsString::from_wide(&buf[..size as usize])
            .to_string_lossy()
            .into_owned();
        Path::new(&full)
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or(full)
    }
}

/// 依 process id 找工作階段的 `IAudioSessionControl`（id 就是 pid 字串）。
fn find_session_control(
    id: &str,
) -> AudioResult<windows::Win32::Media::Audio::IAudioSessionControl> {
    let pid: u32 = id
        .parse()
        .map_err(|_| AudioError(format!("無效的工作階段 id：{id}")))?;
    let device = default_device()?;
    let manager: IAudioSessionManager2 = unsafe {
        device
            .Activate(CLSCTX_ALL, None)
            .map_err(|e| AudioError(format!("啟用工作階段管理員失敗：{e}")))?
    };
    let enumerator = unsafe {
        manager
            .GetSessionEnumerator()
            .map_err(|e| AudioError(format!("列舉音訊工作階段失敗：{e}")))?
    };
    let count = unsafe {
        enumerator
            .GetCount()
            .map_err(|e| AudioError(format!("讀取工作階段數量失敗：{e}")))?
    };
    for i in 0..count {
        let control = unsafe {
            enumerator
                .GetSession(i)
                .map_err(|e| AudioError(format!("讀取工作階段 {i} 失敗：{e}")))?
        };
        let Ok(control2) = control.cast::<IAudioSessionControl2>() else {
            continue;
        };
        let session_pid = unsafe { control2.GetProcessId().unwrap_or(u32::MAX) };
        if session_pid == pid {
            return Ok(control);
        }
    }
    Err(AudioError(format!(
        "找不到 process id 為 {pid} 的音訊工作階段"
    )))
}

fn find_session_volume(id: &str) -> AudioResult<ISimpleAudioVolume> {
    let control = find_session_control(id)?;
    control
        .cast::<ISimpleAudioVolume>()
        .map_err(|e| AudioError(format!("取得工作階段音量介面失敗：{e}")))
}

impl AudioController for WindowsAudioController {
    fn master(&self) -> AudioResult<MasterVolume> {
        let endpoint = endpoint_volume()?;
        let (volume, muted) = unsafe {
            (
                endpoint
                    .GetMasterVolumeLevelScalar()
                    .map_err(|e| AudioError(format!("讀取主音量失敗：{e}")))?,
                endpoint
                    .GetMute()
                    .map_err(|e| AudioError(format!("讀取主靜音狀態失敗：{e}")))?
                    .as_bool(),
            )
        };
        Ok(MasterVolume {
            volume: clamp_volume(volume),
            muted,
            device_name: "預設輸出裝置".to_string(),
        })
    }

    fn set_master_volume(&self, volume: f32) -> AudioResult<()> {
        let endpoint = endpoint_volume()?;
        unsafe {
            endpoint
                .SetMasterVolumeLevelScalar(clamp_volume(volume), std::ptr::null())
                .map_err(|e| AudioError(format!("設定主音量失敗：{e}")))
        }
    }

    fn set_master_mute(&self, muted: bool) -> AudioResult<()> {
        let endpoint = endpoint_volume()?;
        unsafe {
            endpoint
                .SetMute(muted, std::ptr::null())
                .map_err(|e| AudioError(format!("設定主靜音失敗：{e}")))
        }
    }

    fn sessions(&self) -> AudioResult<Vec<AudioSession>> {
        let device = default_device()?;
        let manager: IAudioSessionManager2 = unsafe {
            device
                .Activate(CLSCTX_ALL, None)
                .map_err(|e| AudioError(format!("啟用工作階段管理員失敗：{e}")))?
        };
        let enumerator = unsafe {
            manager
                .GetSessionEnumerator()
                .map_err(|e| AudioError(format!("列舉音訊工作階段失敗：{e}")))?
        };
        let count = unsafe {
            enumerator
                .GetCount()
                .map_err(|e| AudioError(format!("讀取工作階段數量失敗：{e}")))?
        };
        let mut sessions = Vec::new();
        for i in 0..count {
            let Ok(control) = (unsafe { enumerator.GetSession(i) }) else {
                continue;
            };
            let Ok(control2) = control.cast::<IAudioSessionControl2>() else {
                continue;
            };
            let Ok(simple) = control.cast::<ISimpleAudioVolume>() else {
                continue;
            };
            let pid = unsafe { control2.GetProcessId().unwrap_or(0) };
            let is_system_sounds = unsafe { control2.IsSystemSoundsSession() }.0 == 0;
            let display_name = unsafe { control2.GetDisplayName() }
                .map(pwstr_to_string)
                .unwrap_or_default();
            let proc_name = process_name(pid);
            let name = if display_name.is_empty() {
                proc_name.clone()
            } else {
                display_name
            };
            let (volume, muted) = unsafe {
                (
                    simple.GetMasterVolume().unwrap_or(0.0),
                    simple.GetMute().map(|b| b.as_bool()).unwrap_or(false),
                )
            };
            sessions.push(AudioSession {
                id: pid.to_string(),
                name,
                process_name: proc_name,
                process_id: pid,
                volume: clamp_volume(volume),
                muted,
                is_system_sounds,
            });
        }
        // 系統音效放最後，其餘依 process 名稱排序，畫面穩定好找。
        sessions.sort_by(|a, b| {
            a.is_system_sounds
                .cmp(&b.is_system_sounds)
                .then(a.process_name.cmp(&b.process_name))
        });
        Ok(sessions)
    }

    fn set_session_volume(&self, id: &str, volume: f32) -> AudioResult<()> {
        let simple = find_session_volume(id)?;
        unsafe {
            simple
                .SetMasterVolume(clamp_volume(volume), std::ptr::null())
                .map_err(|e| AudioError(format!("設定工作階段音量失敗：{e}")))
        }
    }

    fn set_session_mute(&self, id: &str, muted: bool) -> AudioResult<()> {
        let simple = find_session_volume(id)?;
        unsafe {
            simple
                .SetMute(muted, std::ptr::null())
                .map_err(|e| AudioError(format!("設定工作階段靜音失敗：{e}")))
        }
    }

    fn session_peak(&self, id: &str) -> AudioResult<f32> {
        let control = find_session_control(id)?;
        let meter = control
            .cast::<IAudioMeterInformation>()
            .map_err(|e| AudioError(format!("取得工作階段音量表失敗：{e}")))?;
        let peak = unsafe {
            meter
                .GetPeakValue()
                .map_err(|e| AudioError(format!("讀取工作階段峰值失敗：{e}")))?
        };
        Ok(peak.clamp(0.0, 1.0))
    }
}
