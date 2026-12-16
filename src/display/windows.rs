//! Windows DDC/CI 實作（Twinkle Tray 風格），外加 WMI 內建螢幕亮度。
//!
//! 外接螢幕走 DDC/CI；DDC/CI 讀不到亮度的螢幕（通常是筆電內建螢幕），
//! 改用 WMI `WmiMonitorBrightness` 讀、`WmiSetBrightness` 寫，
//! 依列舉順序配對（見 `monitors`）。

#[path = "topology.rs"]
mod topology;
#[path = "wmi.rs"]
mod wmi;

use super::{
    BrightnessSource, DisplayController, DisplayError, DisplayResult, Monitor, Projection,
    ProjectionMode, clamp_brightness, disambiguate_names,
};
use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};
use windows::Win32::Devices::Display::{
    DestroyPhysicalMonitors, GetNumberOfPhysicalMonitorsFromHMONITOR,
    GetPhysicalMonitorsFromHMONITOR, GetVCPFeatureAndVCPFeatureReply, PHYSICAL_MONITOR,
    SetVCPFeature,
};
use windows::Win32::Foundation::{HANDLE, LPARAM, RECT};
use windows::Win32::Graphics::Gdi::{
    EnumDisplayMonitors, GetMonitorInfoW, HDC, HMONITOR, MONITORINFO, MONITORINFOEXW,
};
use windows::Win32::UI::WindowsAndMessaging::MONITORINFOF_PRIMARY;
use windows::core::BOOL;

/// DDC/CI VCP code：亮度。
const VCP_BRIGHTNESS: u8 = 0x10;

/// 一台螢幕調亮度要走的路徑（上次列舉時記下來）。
#[derive(Debug, Clone)]
struct Route {
    source: BrightnessSource,
    wmi_instance: Option<String>,
    /// DDC 的最大原始值（WMI 固定 100）。
    max: u32,
}

/// `monitors()` 每次都會更新這張表。以前 `set_brightness` 每調一次都重新列舉
/// 所有螢幕、逐台用 DDC/CI 讀亮度（每台幾十到上百毫秒，還會查一次 WMI），
/// 拖曳亮度滑桿時非常慢；現在直接查表，找不到才重新列舉。
fn routes() -> &'static Mutex<HashMap<String, Route>> {
    static ROUTES: OnceLock<Mutex<HashMap<String, Route>>> = OnceLock::new();
    ROUTES.get_or_init(|| Mutex::new(HashMap::new()))
}

/// 取得一個 HMONITOR 底下的實體螢幕；失敗（虛擬螢幕、遠端桌面、部分 USB 顯示卡）
/// 回傳空 Vec，不讓一台怪螢幕把整個清單弄失敗。呼叫端用完要 `DestroyPhysicalMonitors`。
fn physical_monitors(hmonitor: HMONITOR) -> Vec<PHYSICAL_MONITOR> {
    let mut count: u32 = 0;
    if unsafe { GetNumberOfPhysicalMonitorsFromHMONITOR(hmonitor, &mut count) }.is_err()
        || count == 0
    {
        return Vec::new();
    }
    let mut physical: Vec<PHYSICAL_MONITOR> =
        (0..count).map(|_| unsafe { std::mem::zeroed() }).collect();
    if unsafe { GetPhysicalMonitorsFromHMONITOR(hmonitor, &mut physical) }.is_err() {
        return Vec::new();
    }
    physical
}

pub struct WindowsDisplayController;

unsafe extern "system" fn enum_monitor_proc(
    hmonitor: HMONITOR,
    _hdc: HDC,
    _rect: *mut RECT,
    lparam: LPARAM,
) -> BOOL {
    let list = unsafe { &mut *(lparam.0 as *mut Vec<HMONITOR>) };
    list.push(hmonitor);
    BOOL(1)
}

fn enumerate_hmonitors() -> DisplayResult<Vec<HMONITOR>> {
    let mut list: Vec<HMONITOR> = Vec::new();
    let ok = unsafe {
        EnumDisplayMonitors(
            None,
            None,
            Some(enum_monitor_proc),
            LPARAM(&mut list as *mut Vec<HMONITOR> as isize),
        )
    };
    if !ok.as_bool() {
        return Err(DisplayError("列舉螢幕失敗".to_string()));
    }
    Ok(list)
}

fn description_to_string(raw: &[u16; 128]) -> String {
    let end = raw.iter().position(|&c| c == 0).unwrap_or(raw.len());
    String::from_utf16_lossy(&raw[..end])
}

/// HMONITOR 的 GDI 裝置名稱（`\\.\DISPLAY1`，轉大寫）與是否為主螢幕。
fn monitor_device(hmonitor: HMONITOR) -> (Option<String>, bool) {
    let mut info = MONITORINFOEXW::default();
    info.monitorInfo.cbSize = std::mem::size_of::<MONITORINFOEXW>() as u32;
    let ok = unsafe {
        GetMonitorInfoW(
            hmonitor,
            &mut info as *mut MONITORINFOEXW as *mut MONITORINFO,
        )
    };
    if !ok.as_bool() {
        return (None, false);
    }
    let end = info
        .szDevice
        .iter()
        .position(|&c| c == 0)
        .unwrap_or(info.szDevice.len());
    let device = String::from_utf16_lossy(&info.szDevice[..end]).to_ascii_uppercase();
    let primary = info.monitorInfo.dwFlags & MONITORINFOF_PRIMARY != 0;
    (Some(device), primary)
}

/// 讀取一顆實體螢幕的亮度；不支援 DDC/CI 時回傳 `supports_ddc = false`。
fn read_physical_monitor(handle: HANDLE, name: String, index: usize) -> Monitor {
    let mut current: u32 = 0;
    let mut maximum: u32 = 100;
    let ok = unsafe {
        GetVCPFeatureAndVCPFeatureReply(
            handle,
            VCP_BRIGHTNESS,
            None,
            &mut current,
            Some(&mut maximum),
        )
    };
    if ok == 0 || maximum == 0 {
        return Monitor {
            id: format!("monitor-{index}"),
            name,
            primary: false,
            brightness: 0,
            max_brightness: 100,
            supports_ddc: false,
            supports_wmi: false,
            source: BrightnessSource::Ddc,
            wmi_instance: None,
        };
    }
    Monitor {
        id: format!("monitor-{index}"),
        name,
        primary: false,
        brightness: current.min(maximum),
        max_brightness: maximum,
        supports_ddc: true,
        supports_wmi: false,
        source: BrightnessSource::Ddc,
        wmi_instance: None,
    }
}

/// DDC/CI 是螢幕線上的 I²C 匯流排，一次只能有一段對話。設定視窗、亮度小視窗、
/// 匣圖示快捷鍵各在不同執行緒，以前可能同時讀寫同一台螢幕：回覆對錯問題、
/// 讀到別人的數值，有些螢幕會整個卡住 DDC 到重新插拔才恢復。
/// 所有碰實體螢幕把手的地方都先拿這把鎖（不可巢狀）。
fn ddc_lock() -> std::sync::MutexGuard<'static, ()> {
    static DDC: Mutex<()> = Mutex::new(());
    DDC.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

fn with_physical_monitor<F, T>(index: usize, f: F) -> DisplayResult<T>
where
    F: FnOnce(HANDLE) -> DisplayResult<T>,
{
    let _ddc = ddc_lock();
    let hmonitors = enumerate_hmonitors()?;
    let mut ordinal = 0usize;
    for hmonitor in hmonitors {
        let mut physical = physical_monitors(hmonitor);
        if physical.is_empty() {
            continue;
        }
        for pm in &physical {
            if ordinal == index {
                let result = f(pm.hPhysicalMonitor);
                unsafe {
                    let _ = DestroyPhysicalMonitors(&mut physical);
                }
                return result;
            }
            ordinal += 1;
        }
        unsafe {
            let _ = DestroyPhysicalMonitors(&mut physical);
        }
    }
    Err(DisplayError(format!("找不到編號為 {index} 的螢幕")))
}

fn parse_index(id: &str) -> DisplayResult<usize> {
    id.strip_prefix("monitor-")
        .and_then(|n| n.parse().ok())
        .ok_or_else(|| DisplayError(format!("無效的螢幕 id：{id}")))
}

impl DisplayController for WindowsDisplayController {
    fn monitors(&self) -> DisplayResult<Vec<Monitor>> {
        let hmonitors = enumerate_hmonitors()?;
        // EDID 名稱表（讀不到就是空表，退回 DDC/CI 描述）。
        let friendly = topology::names_by_gdi_device();
        let mut monitors = Vec::new();
        let mut index = 0usize;
        let ddc = ddc_lock();
        for hmonitor in hmonitors {
            let mut physical = physical_monitors(hmonitor);
            if physical.is_empty() {
                continue;
            }
            let (device, primary) = monitor_device(hmonitor);
            let targets = device.as_ref().and_then(|d| friendly.get(d));
            for (k, pm) in physical.iter().enumerate() {
                // PHYSICAL_MONITOR 是 packed struct，不能直接取欄位參照，
                // 先用 read_unaligned 把描述字串複製出來。
                let raw_desc: [u16; 128] = unsafe {
                    std::ptr::read_unaligned(std::ptr::addr_of!(pm.szPhysicalMonitorDescription))
                };
                let description = description_to_string(&raw_desc);
                // 同步顯示時一個 HMONITOR 底下有好幾台實體螢幕，依順序對到同一個來源的目標。
                let target = targets.and_then(|t| t.get(k));
                let name = match target {
                    Some(t) if !t.name.is_empty() => t.name.clone(),
                    Some(t) if t.internal => "內建螢幕".to_string(),
                    _ if !description.trim().is_empty() => description.trim().to_string(),
                    _ => format!("螢幕 {}", index + 1),
                };
                let mut monitor = read_physical_monitor(pm.hPhysicalMonitor, name, index);
                monitor.primary = primary;
                monitors.push(monitor);
                index += 1;
            }
            unsafe {
                let _ = DestroyPhysicalMonitors(&mut physical);
            }
        }
        drop(ddc);
        // DDC/CI 讀不到的螢幕，試著用 WMI 亮度補上（通常是筆電內建螢幕）。
        // WMI 沒有可靠的 HMONITOR 對應方式，v0.2 以列舉順序配對：
        // 第 N 台不支援 DDC 的螢幕，對應第 N 個 WMI 亮度執行個體。
        // WMI 查不到或失敗時，這些螢幕維持「不支援」。
        if monitors.iter().any(|m| !m.supports_ddc) {
            if let Ok(wmi_monitors) = wmi::list_brightness() {
                let mut wmi_index = 0usize;
                for monitor in monitors.iter_mut() {
                    if monitor.supports_ddc {
                        continue;
                    }
                    if let Some(wmi) = wmi_monitors.get(wmi_index) {
                        monitor.brightness = wmi.current_brightness as u32;
                        monitor.max_brightness = 100;
                        monitor.supports_wmi = true;
                        monitor.source = BrightnessSource::Wmi;
                        monitor.wmi_instance = Some(wmi.instance_name.clone());
                    }
                    wmi_index += 1;
                }
            }
        }
        let mut names: Vec<String> = monitors.iter().map(|m| m.name.clone()).collect();
        disambiguate_names(&mut names);
        for (monitor, name) in monitors.iter_mut().zip(names) {
            monitor.name = name;
        }
        if let Ok(mut table) = routes().lock() {
            table.clear();
            for monitor in &monitors {
                table.insert(
                    monitor.id.clone(),
                    Route {
                        source: monitor.source,
                        wmi_instance: monitor.wmi_instance.clone(),
                        // 不能調的螢幕記 0，設定時會重新讀一次並回報清楚的錯誤。
                        max: if monitor.adjustable() {
                            monitor.max_brightness
                        } else {
                            0
                        },
                    },
                );
            }
        }
        Ok(monitors)
    }

    fn set_brightness(&self, id: &str, value: u32) -> DisplayResult<()> {
        let percent = clamp_brightness(value);
        // 先查這台螢幕走哪條路徑（DDC 還是 WMI）；表裡沒有才重新列舉一次。
        let cached = routes()
            .lock()
            .ok()
            .and_then(|table| table.get(id).cloned());
        let route = match cached {
            Some(route) => route,
            None => {
                let target = self
                    .monitors()?
                    .into_iter()
                    .find(|m| m.id == id)
                    .ok_or_else(|| DisplayError(format!("找不到編號為 {id} 的螢幕")))?;
                Route {
                    source: target.source,
                    wmi_instance: target.wmi_instance,
                    max: target.max_brightness,
                }
            }
        };
        match route.source {
            BrightnessSource::Wmi => {
                let instance = route
                    .wmi_instance
                    .ok_or_else(|| DisplayError("此螢幕沒有 WMI 亮度執行個體".to_string()))?;
                wmi::set_brightness(&instance, percent as u8)
            }
            BrightnessSource::Ddc => {
                let index = parse_index(id)?;
                let cached_max = route.max;
                with_physical_monitor(index, |handle| {
                    // 最大值上次列舉時讀過就直接用，省一次 DDC/CI 往返（每次幾十毫秒）。
                    let maximum = if cached_max > 0 {
                        cached_max
                    } else {
                        let mut current: u32 = 0;
                        let mut maximum: u32 = 100;
                        let ok = unsafe {
                            GetVCPFeatureAndVCPFeatureReply(
                                handle,
                                VCP_BRIGHTNESS,
                                None,
                                &mut current,
                                Some(&mut maximum),
                            )
                        };
                        if ok == 0 || maximum == 0 {
                            return Err(DisplayError("此螢幕不支援 DDC/CI 亮度調整".to_string()));
                        }
                        maximum
                    };
                    let raw = (percent * maximum + 50) / 100;
                    let ok = unsafe { SetVCPFeature(handle, VCP_BRIGHTNESS, raw) };
                    if ok == 0 {
                        return Err(DisplayError(
                            "設定亮度失敗（DDC/CI 被螢幕拒絕）".to_string(),
                        ));
                    }
                    Ok(())
                })
            }
        }
    }

    fn projection(&self) -> DisplayResult<Projection> {
        topology::projection()
    }

    fn set_projection(&self, mode: ProjectionMode) -> DisplayResult<()> {
        let result = topology::set_projection(mode);
        // 螢幕組合變了，編號跟著變：清掉亮度路徑表，下次調亮度時重新列舉。
        if let Ok(mut table) = routes().lock() {
            table.clear();
        }
        result
    }
}
