//! Windows Core Audio 實作（EarTrumpet 風格）。

use super::{
    AudioController, AudioDevice, AudioError, AudioResult, AudioSession, DeviceKind, MasterVolume,
    clamp_volume,
};
use std::ffi::OsString;
use std::os::windows::ffi::OsStringExt;
use std::path::Path;
use windows::Win32::Foundation::CloseHandle;
use windows::Win32::Foundation::PROPERTYKEY;
use windows::Win32::Media::Audio::Endpoints::{IAudioEndpointVolume, IAudioMeterInformation};
use windows::Win32::Media::Audio::{
    AudioSessionStateExpired, DEVICE_STATE_ACTIVE, EDataFlow, IAudioSessionControl,
    IAudioSessionControl2, IAudioSessionEnumerator, IAudioSessionManager2, IMMDevice,
    IMMDeviceEnumerator, ISimpleAudioVolume, MMDeviceEnumerator, eCapture, eConsole, eRender,
};
use windows::Win32::System::Com::StructuredStorage::{PropVariantClear, PropVariantToString};
use windows::Win32::System::Com::{CLSCTX_ALL, CoCreateInstance, CoTaskMemFree, STGM_READ};
use windows::Win32::System::Threading::{
    OpenProcess, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW,
};
use windows::core::{Interface, PWSTR};

pub struct WindowsAudioController;

fn device_enumerator() -> AudioResult<IMMDeviceEnumerator> {
    crate::com::ensure();
    unsafe {
        CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)
            .map_err(|e| AudioError(format!("建立音訊裝置列舉器失敗：{e}")))
    }
}

fn default_device() -> AudioResult<IMMDevice> {
    unsafe {
        device_enumerator()?
            .GetDefaultAudioEndpoint(eRender, eConsole)
            .map_err(|e| AudioError(format!("取得預設輸出裝置失敗：{e}")))
    }
}

fn data_flow(kind: DeviceKind) -> EDataFlow {
    match kind {
        DeviceKind::Output => eRender,
        DeviceKind::Input => eCapture,
    }
}

fn kind_label(kind: DeviceKind) -> &'static str {
    match kind {
        DeviceKind::Output => "輸出",
        DeviceKind::Input => "輸入",
    }
}

/// 端點 id（字串），切換預設裝置時用。
fn device_id(device: &IMMDevice) -> Option<String> {
    let id = unsafe { device.GetId() }.ok().map(pwstr_to_string)?;
    (!id.is_empty()).then_some(id)
}

/// 目前預設裝置的 id；一個裝置都沒有時 Windows 回 `E_NOTFOUND`，當成 `None`。
fn default_device_id(enumerator: &IMMDeviceEnumerator, kind: DeviceKind) -> Option<String> {
    let device = unsafe { enumerator.GetDefaultAudioEndpoint(data_flow(kind), eConsole) }.ok()?;
    device_id(&device)
}

// ---------- 切換預設裝置：IPolicyConfig ----------
//
// Windows 沒有公開「設定預設音訊裝置」的 API；控制台的音效設定、EarTrumpet、
// SoundSwitch 都是用 `PolicyConfigClient` 這個 COM 類別的 `IPolicyConfig` 介面。
// 它從 Windows 7 到 11 都在，我們只呼叫 `SetDefaultEndpoint`，前面的方法只為了
// 讓 vtable 順序對上（參數型別不影響，因為不會呼叫它們）。

#[allow(non_snake_case)]
mod policy_config {
    use windows::Win32::Foundation::PROPERTYKEY;
    use windows::Win32::Media::Audio::{ERole, eCommunications, eConsole, eMultimedia};
    use windows::Win32::System::Com::{CLSCTX_ALL, CoCreateInstance};
    use windows::core::{GUID, HRESULT, IUnknown, IUnknown_Vtbl, PCWSTR};

    use super::{AudioError, AudioResult};

    /// `CLSID_PolicyConfigClient`
    const CLSID_POLICY_CONFIG_CLIENT: GUID =
        GUID::from_u128(0x870af99c_171d_4f9e_af0d_e63df40c2bc9);

    #[windows_core::interface("f8679f50-850a-41cf-9c72-430f290290c8")]
    unsafe trait IPolicyConfig: IUnknown {
        fn GetMixFormat(&self, device: PCWSTR, format: *mut *mut std::ffi::c_void) -> HRESULT;
        fn GetDeviceFormat(
            &self,
            device: PCWSTR,
            default: i32,
            format: *mut *mut std::ffi::c_void,
        ) -> HRESULT;
        fn ResetDeviceFormat(&self, device: PCWSTR) -> HRESULT;
        fn SetDeviceFormat(
            &self,
            device: PCWSTR,
            endpoint_format: *mut std::ffi::c_void,
            mix_format: *mut std::ffi::c_void,
        ) -> HRESULT;
        fn GetProcessingPeriod(
            &self,
            device: PCWSTR,
            default: i32,
            default_period: *mut i64,
            minimum_period: *mut i64,
        ) -> HRESULT;
        fn SetProcessingPeriod(&self, device: PCWSTR, period: *mut i64) -> HRESULT;
        fn GetShareMode(&self, device: PCWSTR, mode: *mut std::ffi::c_void) -> HRESULT;
        fn SetShareMode(&self, device: PCWSTR, mode: *mut std::ffi::c_void) -> HRESULT;
        fn GetPropertyValue(
            &self,
            device: PCWSTR,
            key: *const PROPERTYKEY,
            value: *mut std::ffi::c_void,
        ) -> HRESULT;
        fn SetPropertyValue(
            &self,
            device: PCWSTR,
            key: *const PROPERTYKEY,
            value: *mut std::ffi::c_void,
        ) -> HRESULT;
        fn SetDefaultEndpoint(&self, device: PCWSTR, role: ERole) -> HRESULT;
        fn SetEndpointVisibility(&self, device: PCWSTR, visible: i32) -> HRESULT;
    }

    pub fn set_default_endpoint(id: &str) -> AudioResult<()> {
        crate::com::ensure();
        let policy: IPolicyConfig = unsafe {
            CoCreateInstance(&CLSID_POLICY_CONFIG_CLIENT, None, CLSCTX_ALL)
                .map_err(|e| AudioError(format!("建立裝置切換元件失敗：{e}")))?
        };
        let wide: Vec<u16> = id.encode_utf16().chain(std::iter::once(0)).collect();
        // 一般、多媒體、通訊三種用途一起改：Windows 設定「選擇播放聲音的位置」選了
        // 之後，使用者期待連通訊軟體（Teams、Discord 的「預設」）也跟著換。
        for role in [eConsole, eMultimedia, eCommunications] {
            unsafe {
                policy
                    .SetDefaultEndpoint(PCWSTR(wide.as_ptr()), role)
                    .ok()
                    .map_err(|e| AudioError(format!("切換預設裝置失敗：{e}")))?;
            }
        }
        Ok(())
    }
}
use policy_config::set_default_endpoint;

/// `PKEY_Device_FriendlyName`（例如「喇叭 (Realtek(R) Audio)」）。直接寫常數，
/// 省得為了一個 key 多開 `Win32_Devices_FunctionDiscovery` feature。
const PKEY_DEVICE_FRIENDLY_NAME: PROPERTYKEY = PROPERTYKEY {
    fmtid: windows::core::GUID::from_u128(0xa45c254e_df1c_4efd_8020_67d146a850e0),
    pid: 14,
};

/// 預設輸出裝置的顯示名稱；讀不到就回傳通用名稱。
fn device_friendly_name(device: &IMMDevice) -> String {
    device_friendly_name_or(device, "預設輸出裝置")
}

/// 裝置的顯示名稱；讀不到就回傳 `fallback`。
fn device_friendly_name_or(device: &IMMDevice, fallback: &str) -> String {
    let fallback_name = || fallback.to_string();
    unsafe {
        let Ok(store) = device.OpenPropertyStore(STGM_READ) else {
            return fallback_name();
        };
        let Ok(mut value) = store.GetValue(&PKEY_DEVICE_FRIENDLY_NAME) else {
            return fallback_name();
        };
        let mut buf = [0u16; 256];
        let name = match PropVariantToString(&value, &mut buf) {
            Ok(()) => {
                let end = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
                String::from_utf16_lossy(&buf[..end])
            }
            Err(_) => String::new(),
        };
        let _ = PropVariantClear(&mut value);
        if name.trim().is_empty() {
            fallback_name()
        } else {
            name
        }
    }
}

fn session_enumerator(device: &IMMDevice) -> AudioResult<(IAudioSessionEnumerator, i32)> {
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
    Ok((enumerator, count))
}

/// 程式已經關掉、只剩殘留的工作階段（EarTrumpet 也會把它藏起來）。
fn is_expired(control: &IAudioSessionControl) -> bool {
    unsafe { control.GetState() }.is_ok_and(|state| state == AudioSessionStateExpired)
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

/// 依 process id 找出這個程式所有的音訊工作階段（id 就是 pid 字串）。
///
/// 同一個程式常常有好幾個工作階段（瀏覽器、遊戲、通訊軟體），畫面上合併成一列，
/// 調整時要全部一起改，否則只有第一個工作階段會變、其他照舊。
fn find_session_controls(id: &str) -> AudioResult<Vec<IAudioSessionControl>> {
    let pid: u32 = id
        .parse()
        .map_err(|_| AudioError(format!("無效的工作階段 id：{id}")))?;
    let device = default_device()?;
    let (enumerator, count) = session_enumerator(&device)?;
    let mut found = Vec::new();
    for i in 0..count {
        let Ok(control) = (unsafe { enumerator.GetSession(i) }) else {
            continue;
        };
        if is_expired(&control) {
            continue;
        }
        let Ok(control2) = control.cast::<IAudioSessionControl2>() else {
            continue;
        };
        let session_pid = unsafe { control2.GetProcessId().unwrap_or(u32::MAX) };
        if session_pid == pid {
            found.push(control);
        }
    }
    if found.is_empty() {
        return Err(AudioError(format!(
            "找不到 process id 為 {pid} 的音訊工作階段"
        )));
    }
    Ok(found)
}

/// 對這個程式的每個工作階段套用 `apply`；至少一個成功就算成功。
fn for_each_session_volume(
    id: &str,
    what: &str,
    apply: impl Fn(&ISimpleAudioVolume) -> windows::core::Result<()>,
) -> AudioResult<()> {
    let mut last_error = None;
    let mut any_ok = false;
    for control in find_session_controls(id)? {
        let result = control
            .cast::<ISimpleAudioVolume>()
            .and_then(|simple| apply(&simple));
        match result {
            Ok(()) => any_ok = true,
            Err(e) => last_error = Some(e),
        }
    }
    match (any_ok, last_error) {
        (true, _) | (false, None) => Ok(()),
        (false, Some(e)) => Err(AudioError(format!("{what}失敗：{e}"))),
    }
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
        let device_name = default_device()
            .map(|device| device_friendly_name(&device))
            .unwrap_or_else(|_| "預設輸出裝置".to_string());
        Ok(MasterVolume {
            volume: clamp_volume(volume),
            muted,
            device_name,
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
        let (enumerator, count) = session_enumerator(&device)?;
        let mut sessions: Vec<AudioSession> = Vec::new();
        for i in 0..count {
            let Ok(control) = (unsafe { enumerator.GetSession(i) }) else {
                continue;
            };
            // 程式關掉後殘留的工作階段不顯示，否則清單會越堆越長、出現一堆「PID 1234」。
            if is_expired(&control) {
                continue;
            }
            let Ok(control2) = control.cast::<IAudioSessionControl2>() else {
                continue;
            };
            let Ok(simple) = control.cast::<ISimpleAudioVolume>() else {
                continue;
            };
            let pid = unsafe { control2.GetProcessId().unwrap_or(0) };
            // 同一個程式的其他工作階段已經列過了：合併成一列（調整時會一起改）。
            if sessions.iter().any(|s| s.process_id == pid) {
                continue;
            }
            // IsSystemSoundsSession 回傳 S_OK（0）代表是系統音效、S_FALSE 代表不是。
            let is_system_sounds = unsafe { control2.IsSystemSoundsSession() }.0 == 0;
            let display_name = unsafe { control2.GetDisplayName() }
                .map(pwstr_to_string)
                .unwrap_or_default();
            let proc_name = process_name(pid);
            // 很多程式把顯示名稱設成 DLL 資源字串（「@%SystemRoot%\...,-123」），
            // 直接顯示會是一串路徑；這種情況改用程式名稱。
            let name = if display_name.is_empty() || display_name.starts_with('@') {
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
            a.is_system_sounds.cmp(&b.is_system_sounds).then_with(|| {
                a.process_name
                    .to_lowercase()
                    .cmp(&b.process_name.to_lowercase())
            })
        });
        Ok(sessions)
    }

    fn set_session_volume(&self, id: &str, volume: f32) -> AudioResult<()> {
        let volume = clamp_volume(volume);
        for_each_session_volume(id, "設定工作階段音量", |simple| unsafe {
            simple.SetMasterVolume(volume, std::ptr::null())
        })
    }

    fn set_session_mute(&self, id: &str, muted: bool) -> AudioResult<()> {
        for_each_session_volume(id, "設定工作階段靜音", |simple| unsafe {
            simple.SetMute(muted, std::ptr::null())
        })
    }

    fn session_peak(&self, id: &str) -> AudioResult<f32> {
        // 同一個程式有多個工作階段時取最大的峰值。
        let mut peak = 0.0f32;
        let mut last_error = None;
        for control in find_session_controls(id)? {
            let value = control
                .cast::<IAudioMeterInformation>()
                .and_then(|meter| unsafe { meter.GetPeakValue() });
            match value {
                Ok(value) => peak = peak.max(value),
                Err(e) => last_error = Some(e),
            }
        }
        if peak == 0.0
            && let Some(e) = last_error
        {
            return Err(AudioError(format!("讀取工作階段峰值失敗：{e}")));
        }
        Ok(peak.clamp(0.0, 1.0))
    }

    fn default_device(&self, kind: DeviceKind) -> AudioResult<Option<AudioDevice>> {
        let enumerator = device_enumerator()?;
        let Ok(device) = (unsafe { enumerator.GetDefaultAudioEndpoint(data_flow(kind), eConsole) })
        else {
            return Ok(None);
        };
        let Some(id) = device_id(&device) else {
            return Ok(None);
        };
        Ok(Some(AudioDevice {
            id,
            name: device_friendly_name_or(&device, &format!("預設{}裝置", kind_label(kind))),
            is_default: true,
        }))
    }

    fn devices(&self, kind: DeviceKind) -> AudioResult<Vec<AudioDevice>> {
        let enumerator = device_enumerator()?;
        let current = default_device_id(&enumerator, kind);
        let collection = unsafe {
            enumerator
                .EnumAudioEndpoints(data_flow(kind), DEVICE_STATE_ACTIVE)
                .map_err(|e| AudioError(format!("列出{}裝置失敗：{e}", kind_label(kind))))?
        };
        let count = unsafe {
            collection
                .GetCount()
                .map_err(|e| AudioError(format!("讀取{}裝置數量失敗：{e}", kind_label(kind))))?
        };
        let mut devices = Vec::new();
        for i in 0..count {
            let Ok(device) = (unsafe { collection.Item(i) }) else {
                continue;
            };
            let Some(id) = device_id(&device) else {
                continue;
            };
            let name =
                device_friendly_name_or(&device, &format!("{}裝置 {}", kind_label(kind), i + 1));
            devices.push(AudioDevice {
                is_default: current.as_deref() == Some(id.as_str()),
                id,
                name,
            });
        }
        super::sort_devices(&mut devices);
        Ok(devices)
    }

    fn set_default_device(&self, kind: DeviceKind, id: &str) -> AudioResult<()> {
        // 只接受目前還啟用中的裝置（選單打開後裝置可能被拔掉）。
        if !self.devices(kind)?.iter().any(|d| d.id == id) {
            return Err(AudioError(format!(
                "這個{}裝置已經不在了，請重新選擇",
                kind_label(kind)
            )));
        }
        set_default_endpoint(id)
    }
}
