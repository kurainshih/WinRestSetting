//! WMI 亮度：筆電內建螢幕的亮度讀寫。
//!
//! 走 `root\WMI` 命名空間：
//! - `WmiMonitorBrightness`：讀目前亮度（`CurrentBrightness`，uint8，0~100）
//! - `WmiMonitorBrightnessMethods`：`WmiSetBrightness(Brightness, Timeout)`
//!   寫入亮度。
//!
//! 這是 Twinkle Tray 對內建螢幕的做法。WMI 連線每次操作重新建立，
//! 不保留跨呼叫的 COM 物件；COM 初始化見 `crate::com`。

use super::{DisplayError, DisplayResult};
use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};
use windows::Win32::System::Com::{
    CLSCTX_ALL, CoCreateInstance, CoSetProxyBlanket, EOAC_NONE, RPC_C_AUTHN_LEVEL_DEFAULT,
    RPC_C_IMP_LEVEL_IMPERSONATE,
};
use windows::Win32::System::Rpc::{RPC_C_AUTHN_WINNT, RPC_C_AUTHZ_NONE};
use windows::Win32::System::Variant::{VARIANT, VT_BSTR, VT_UI1, VT_UI4, VariantClear};
use windows::Win32::System::Wmi::{
    IEnumWbemClassObject, IWbemClassObject, IWbemContext, IWbemLocator, IWbemServices,
    WBEM_FLAG_FORWARD_ONLY, WBEM_FLAG_RETURN_IMMEDIATELY, WBEM_GENERIC_FLAG_TYPE, WBEM_INFINITE,
    WbemLocator,
};
use windows::core::{BSTR, PCWSTR};

/// 一台 WMI 看得到的內建螢幕。
#[derive(Debug, Clone)]
pub struct WmiMonitor {
    /// `WmiMonitorBrightness` 的 InstanceName，例如
    /// `DISPLAY\...\` 開頭的字串；用來配對 Methods 執行個體。
    pub instance_name: String,
    /// 目前亮度，0~100。
    pub current_brightness: u8,
    /// `WmiMonitorBrightnessMethods` 執行個體的 `__PATH`，設定亮度時用。
    pub methods_path: String,
}

/// InstanceName → `WmiMonitorBrightnessMethods` 的 `__PATH`。列舉時更新；設定亮度時直接查表，
/// 不用每調一次就把兩個 WMI 類別都重查一遍（拖曳滑桿時每次省下兩次 WMI 查詢）。
fn method_paths() -> &'static Mutex<HashMap<String, String>> {
    static PATHS: OnceLock<Mutex<HashMap<String, String>>> = OnceLock::new();
    PATHS.get_or_init(|| Mutex::new(HashMap::new()))
}

fn connect() -> DisplayResult<IWbemServices> {
    crate::com::ensure();
    let locator: IWbemLocator = unsafe {
        CoCreateInstance(&WbemLocator, None, CLSCTX_ALL)
            .map_err(|e| DisplayError(format!("建立 WMI 連線器失敗：{e}")))?
    };
    let services = unsafe {
        locator
            .ConnectServer(
                &BSTR::from("ROOT\\WMI"),
                &BSTR::from(""),
                &BSTR::from(""),
                &BSTR::from(""),
                0,
                &BSTR::from(""),
                None::<&IWbemContext>,
            )
            .map_err(|e| DisplayError(format!("連線到 WMI ROOT\\WMI 失敗：{e}")))?
    };
    unsafe {
        CoSetProxyBlanket(
            &services,
            RPC_C_AUTHN_WINNT,
            RPC_C_AUTHZ_NONE,
            PCWSTR::null(),
            RPC_C_AUTHN_LEVEL_DEFAULT,
            RPC_C_IMP_LEVEL_IMPERSONATE,
            None,
            EOAC_NONE,
        )
        .map_err(|e| DisplayError(format!("設定 WMI 安全層失敗：{e}")))?;
    }
    Ok(services)
}

fn exec_query(services: &IWbemServices, query: &str) -> DisplayResult<Vec<IWbemClassObject>> {
    let enumerator: IEnumWbemClassObject = unsafe {
        services
            .ExecQuery(
                &BSTR::from("WQL"),
                &BSTR::from(query),
                WBEM_FLAG_FORWARD_ONLY | WBEM_FLAG_RETURN_IMMEDIATELY,
                None::<&IWbemContext>,
            )
            .map_err(|e| DisplayError(format!("執行 WMI 查詢失敗：{e}")))?
    };
    let mut objects = Vec::new();
    loop {
        let mut slot: [Option<IWbemClassObject>; 1] = [None];
        let mut returned: u32 = 0;
        let hr = unsafe { enumerator.Next(WBEM_INFINITE, &mut slot, &mut returned) };
        if hr.0 != 0 || returned == 0 {
            break;
        }
        if let Some(obj) = slot[0].take() {
            objects.push(obj);
        }
    }
    Ok(objects)
}

fn get_property(obj: &IWbemClassObject, name: &str) -> DisplayResult<VARIANT> {
    let wide: Vec<u16> = name.encode_utf16().chain(std::iter::once(0)).collect();
    let mut var = unsafe { std::mem::zeroed::<VARIANT>() };
    unsafe {
        obj.Get(PCWSTR(wide.as_ptr()), 0, &mut var, None, None)
            .map_err(|e| DisplayError(format!("讀取 WMI 屬性 {name} 失敗：{e}")))?;
    }
    Ok(var)
}

fn variant_u8(var: &mut VARIANT) -> Option<u8> {
    let value = unsafe {
        let inner = &var.Anonymous.Anonymous;
        if inner.vt == VT_UI1 {
            Some(inner.Anonymous.bVal)
        } else if inner.vt == VT_UI4 {
            Some(inner.Anonymous.uintVal as u8)
        } else {
            None
        }
    };
    unsafe {
        let _ = VariantClear(var);
    }
    value
}

fn variant_string(var: &mut VARIANT) -> Option<String> {
    let value = unsafe {
        let inner = &var.Anonymous.Anonymous;
        if inner.vt == VT_BSTR {
            Some(inner.Anonymous.bstrVal.to_string())
        } else {
            None
        }
    };
    unsafe {
        let _ = VariantClear(var);
    }
    value
}

fn make_u8_variant(value: u8) -> VARIANT {
    let mut var = unsafe { std::mem::zeroed::<VARIANT>() };
    unsafe {
        (*var.Anonymous.Anonymous).vt = VT_UI1;
        (*var.Anonymous.Anonymous).Anonymous.bVal = value;
    }
    var
}

fn make_u32_variant(value: u32) -> VARIANT {
    let mut var = unsafe { std::mem::zeroed::<VARIANT>() };
    unsafe {
        (*var.Anonymous.Anonymous).vt = VT_UI4;
        (*var.Anonymous.Anonymous).Anonymous.uintVal = value;
    }
    var
}

fn pcwstr(name: &str) -> (Vec<u16>, PCWSTR) {
    let wide: Vec<u16> = name.encode_utf16().chain(std::iter::once(0)).collect();
    let ptr = PCWSTR(wide.as_ptr());
    (wide, ptr)
}

/// 列出所有 WMI 看得到的內建螢幕與目前亮度。
/// 沒有內建螢幕或 WMI 查不到時回傳空 Vec（不報錯，呼叫端視為不支援）。
pub fn list_brightness() -> DisplayResult<Vec<WmiMonitor>> {
    let services = connect()?;
    list_brightness_with(&services)
}

/// 設定指定 InstanceName 的內建螢幕亮度（0~100）。
pub fn set_brightness(instance_name: &str, brightness: u8) -> DisplayResult<()> {
    let services = connect()?;
    let cached = method_paths()
        .lock()
        .ok()
        .and_then(|paths| paths.get(instance_name).cloned());
    let methods_path = match cached {
        Some(path) => path,
        None => list_brightness_with(&services)?
            .into_iter()
            .find(|m| m.instance_name == instance_name)
            .map(|m| m.methods_path)
            .ok_or_else(|| DisplayError(format!("找不到 WMI 螢幕 {instance_name}")))?,
    };

    let mut class_obj: Option<IWbemClassObject> = None;
    unsafe {
        services
            .GetObject(
                &BSTR::from("WmiMonitorBrightnessMethods"),
                WBEM_GENERIC_FLAG_TYPE(0),
                None::<&IWbemContext>,
                Some(&mut class_obj),
                None,
            )
            .map_err(|e| DisplayError(format!("取得 WMI 方法定義失敗：{e}")))?;
    }
    let class_obj = class_obj.ok_or_else(|| DisplayError("取得 WMI 方法定義失敗".to_string()))?;
    let mut in_signature: Option<IWbemClassObject> = None;
    let mut out_signature: Option<IWbemClassObject> = None;
    let (_wide, method_name) = pcwstr("WmiSetBrightness");
    unsafe {
        class_obj
            .GetMethod(method_name, 0, &mut in_signature, &mut out_signature)
            .map_err(|e| DisplayError(format!("取得 WmiSetBrightness 簽名失敗：{e}")))?;
    }
    let in_signature =
        in_signature.ok_or_else(|| DisplayError("取得 WmiSetBrightness 簽名失敗".to_string()))?;
    let in_params = unsafe {
        in_signature
            .SpawnInstance(0)
            .map_err(|e| DisplayError(format!("建立 WMI 方法參數失敗：{e}")))?
    };
    let brightness_var = make_u8_variant(brightness);
    let timeout_var = make_u32_variant(0);
    let (_w1, brightness_name) = pcwstr("Brightness");
    let (_w2, timeout_name) = pcwstr("Timeout");
    unsafe {
        in_params
            .Put(brightness_name, 0, &brightness_var, 0)
            .map_err(|e| DisplayError(format!("設定 WMI 亮度參數失敗：{e}")))?;
        in_params
            .Put(timeout_name, 0, &timeout_var, 0)
            .map_err(|e| DisplayError(format!("設定 WMI 逾時參數失敗：{e}")))?;
    }
    let mut out_params: Option<IWbemClassObject> = None;
    unsafe {
        services
            .ExecMethod(
                &BSTR::from(methods_path.as_str()),
                &BSTR::from("WmiSetBrightness"),
                WBEM_GENERIC_FLAG_TYPE(0),
                None::<&IWbemContext>,
                &in_params,
                Some(&mut out_params),
                None,
            )
            .map_err(|e| DisplayError(format!("執行 WmiSetBrightness 失敗：{e}")))?;
    }
    if let Some(out_params) = out_params {
        let mut return_var = get_property(&out_params, "ReturnValue")?;
        if let Some(code) = variant_u8(&mut return_var) {
            if code != 0 {
                return Err(DisplayError(format!("WmiSetBrightness 回傳錯誤碼 {code}")));
            }
        }
    }
    Ok(())
}

fn list_brightness_with(services: &IWbemServices) -> DisplayResult<Vec<WmiMonitor>> {
    let brightness_rows = exec_query(
        services,
        "SELECT CurrentBrightness, InstanceName FROM WmiMonitorBrightness",
    )?;
    let methods_rows = exec_query(
        services,
        "SELECT __PATH, InstanceName FROM WmiMonitorBrightnessMethods",
    )?;
    let mut methods_by_instance: Vec<(String, String)> = Vec::new();
    for row in &methods_rows {
        let mut path_var = get_property(row, "__PATH")?;
        let mut name_var = get_property(row, "InstanceName")?;
        if let (Some(path), Some(name)) =
            (variant_string(&mut path_var), variant_string(&mut name_var))
        {
            methods_by_instance.push((name, path));
        }
    }
    let mut monitors = Vec::new();
    for row in &brightness_rows {
        let mut brightness_var = get_property(row, "CurrentBrightness")?;
        let mut name_var = get_property(row, "InstanceName")?;
        let (Some(brightness), Some(name)) = (
            variant_u8(&mut brightness_var),
            variant_string(&mut name_var),
        ) else {
            continue;
        };
        let methods_path = methods_by_instance
            .iter()
            .find(|(n, _)| n == &name)
            .map(|(_, p)| p.clone())
            .unwrap_or_default();
        if methods_path.is_empty() {
            continue;
        }
        monitors.push(WmiMonitor {
            instance_name: name,
            current_brightness: brightness,
            methods_path,
        });
    }
    if let Ok(mut paths) = method_paths().lock() {
        paths.clear();
        for monitor in &monitors {
            paths.insert(monitor.instance_name.clone(), monitor.methods_path.clone());
        }
    }
    Ok(monitors)
}
