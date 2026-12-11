//! USB 省電：逐 USB root hub 停用選擇性暫停。
//!
//! 走 `root\WMI` 的 `MSPower_DeviceEnable`（未公開的 WMI 類別，
//! 沒有官方 API；optimizerDuck 的 UsbPowerService 也是走這條路）：
//! - 查詢：`SELECT * FROM MSPower_DeviceEnable`（必須全選；
//!   部分選取會讓 __PATH 為空，Put 會失敗）。
//! - 只處理 InstanceName 包含 `USB\ROOT` 的 root hub。
//! - `Enable` 屬性：Windows 是否可以為了省電關閉該裝置；
//!   設為 false＝停用該裝置的省電。
//!
//! 全部操作 fail-open：查不到類別或寫入被拒絕時回空／記錄失敗，
//! 不讓單一裝置的失敗拖垮整批。

use serde::{Deserialize, Serialize};
#[cfg(windows)]
use std::sync::Once;
#[cfg(windows)]
use windows::Win32::Foundation::VARIANT_BOOL;
#[cfg(windows)]
use windows::Win32::System::Com::{
    CLSCTX_ALL, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx, CoInitializeSecurity,
    CoSetProxyBlanket, EOAC_NONE, RPC_C_AUTHN_LEVEL_DEFAULT, RPC_C_IMP_LEVEL_IMPERSONATE,
};
#[cfg(windows)]
use windows::Win32::System::Rpc::{RPC_C_AUTHN_WINNT, RPC_C_AUTHZ_NONE};
#[cfg(windows)]
use windows::Win32::System::Variant::{VARIANT, VT_BOOL, VT_BSTR, VariantClear};
#[cfg(windows)]
use windows::Win32::System::Wmi::{
    IEnumWbemClassObject, IWbemClassObject, IWbemContext, IWbemLocator, IWbemServices,
    WBEM_FLAG_FORWARD_ONLY, WBEM_FLAG_RETURN_IMMEDIATELY, WBEM_FLAG_UPDATE_ONLY, WBEM_INFINITE,
    WbemLocator,
};
#[cfg(windows)]
use windows::core::{BSTR, PCWSTR};

/// 一台 USB root hub 的省電狀態。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UsbPowerState {
    pub instance_name: String,
    pub enable: bool,
}

/// 只在 Windows 用（Linux 的 run_op 是 stub，不走 USB 流程）。
#[allow(dead_code)]
const ROOT_HUB_MARKER: &str = "USB\\ROOT";

#[cfg(windows)]
static COM_INIT: Once = Once::new();

#[cfg(windows)]
fn ensure_com() {
    COM_INIT.call_once(|| unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        let _ = CoInitializeSecurity(
            None,
            -1,
            None,
            None,
            RPC_C_AUTHN_LEVEL_DEFAULT,
            RPC_C_IMP_LEVEL_IMPERSONATE,
            None,
            EOAC_NONE,
            None,
        );
    });
}

#[cfg(windows)]
fn connect() -> Result<IWbemServices, String> {
    ensure_com();
    let locator: IWbemLocator =
        unsafe { CoCreateInstance(&WbemLocator, None, CLSCTX_ALL).map_err(|e| e.to_string())? };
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
            .map_err(|e| e.to_string())?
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
        .map_err(|e| e.to_string())?;
    }
    Ok(services)
}

#[cfg(windows)]
fn get_property(obj: &IWbemClassObject, name: &str) -> Result<VARIANT, String> {
    let wide: Vec<u16> = name.encode_utf16().chain(std::iter::once(0)).collect();
    let mut var = unsafe { std::mem::zeroed::<VARIANT>() };
    unsafe {
        obj.Get(PCWSTR(wide.as_ptr()), 0, &mut var, None, None)
            .map_err(|e| e.to_string())?;
    }
    Ok(var)
}

#[cfg(windows)]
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

#[cfg(windows)]
fn variant_bool(var: &mut VARIANT) -> Option<bool> {
    let value = unsafe {
        let inner = &var.Anonymous.Anonymous;
        if inner.vt == VT_BOOL {
            Some(inner.Anonymous.boolVal.0 != 0)
        } else {
            None
        }
    };
    unsafe {
        let _ = VariantClear(var);
    }
    value
}

#[cfg(windows)]
fn make_bool_variant(value: bool) -> VARIANT {
    let mut var = unsafe { std::mem::zeroed::<VARIANT>() };
    unsafe {
        (*var.Anonymous.Anonymous).vt = VT_BOOL;
        (*var.Anonymous.Anonymous).Anonymous.boolVal = VARIANT_BOOL(if value { -1 } else { 0 });
    }
    var
}

#[cfg(windows)]
fn pcwstr(name: &str) -> (Vec<u16>, PCWSTR) {
    let wide: Vec<u16> = name.encode_utf16().chain(std::iter::once(0)).collect();
    let ptr = PCWSTR(wide.as_ptr());
    (wide, ptr)
}

/// 讀取全部 USB root hub 的目前狀態。查不到時回空 Vec（fail-open）。
#[cfg(windows)]
pub fn capture() -> Vec<UsbPowerState> {
    let Ok(services) = connect() else {
        return Vec::new();
    };
    let Ok(objects) = query_all(&services) else {
        return Vec::new();
    };
    objects.iter().filter_map(|obj| to_state(obj)).collect()
}

#[cfg(not(windows))]
pub fn capture() -> Vec<UsbPowerState> {
    Vec::new()
}

#[cfg(windows)]
fn query_all(services: &IWbemServices) -> Result<Vec<IWbemClassObject>, String> {
    let enumerator: IEnumWbemClassObject = unsafe {
        services
            .ExecQuery(
                &BSTR::from("WQL"),
                &BSTR::from("SELECT * FROM MSPower_DeviceEnable"),
                WBEM_FLAG_FORWARD_ONLY | WBEM_FLAG_RETURN_IMMEDIATELY,
                None::<&IWbemContext>,
            )
            .map_err(|e| e.to_string())?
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

/// 一筆 WMI 物件轉為狀態；不是 USB root hub 時回 None。
#[cfg(windows)]
fn to_state(obj: &IWbemClassObject) -> Option<UsbPowerState> {
    let mut name_var = get_property(obj, "InstanceName").ok()?;
    let name = variant_string(&mut name_var)?;
    if !name.to_uppercase().contains(ROOT_HUB_MARKER) {
        return None;
    }
    let mut enable_var = get_property(obj, "Enable").ok()?;
    let enable = variant_bool(&mut enable_var).unwrap_or(false);
    Some(UsbPowerState {
        instance_name: name,
        enable,
    })
}

/// 把一台 root hub 的 Enable 設為 `enable`。失敗回 Err（不影響其他裝置）。
#[cfg(windows)]
pub fn set_enable(instance_name: &str, enable: bool) -> Result<(), String> {
    let services = connect()?;
    let objects = query_all(&services)?;
    for obj in &objects {
        let Some(state) = to_state(obj) else {
            continue;
        };
        if !state.instance_name.eq_ignore_ascii_case(instance_name) {
            continue;
        }
        if state.enable == enable {
            return Ok(());
        }
        let var = make_bool_variant(enable);
        let (_wide, name) = pcwstr("Enable");
        unsafe {
            obj.Put(name, 0, &var, 0).map_err(|e| e.to_string())?;
            // PutInstance 的旗標型別是 WBEM_GENERIC_FLAG_TYPE；
            // WBEM_FLAG_UPDATE_ONLY（=1）是 WBEM_CHANGE_FLAG_TYPE，取 .0 轉型別。
            services
                .PutInstance(
                    obj,
                    windows::Win32::System::Wmi::WBEM_GENERIC_FLAG_TYPE(WBEM_FLAG_UPDATE_ONLY.0),
                    None::<&IWbemContext>,
                    None,
                )
                .map_err(|e| e.to_string())?;
        }
        return Ok(());
    }
    Err(format!("找不到 USB 裝置 {instance_name}"))
}

#[cfg(not(windows))]
pub fn set_enable(_instance_name: &str, _enable: bool) -> Result<(), String> {
    Err("USB 省電僅支援 Windows".to_string())
}

/// 把全部 root hub 的省電關掉（Enable=false）。
/// 回傳 (成功改了幾台, 失敗的裝置名稱)。
/// 只在 Windows 用（Linux 的 run_op 是 stub）。
#[allow(dead_code)]
pub fn disable_all() -> (usize, Vec<String>) {
    set_all(false)
}

/// 把全部 root hub 的省電打開（Enable=true）。
/// 回傳 (成功改了幾台, 失敗的裝置名稱)。
/// 只在 Windows 用（Linux 的 run_op 是 stub）。
#[allow(dead_code)]
pub fn enable_all() -> (usize, Vec<String>) {
    set_all(true)
}

#[allow(dead_code)]
fn set_all(enable: bool) -> (usize, Vec<String>) {
    let states = capture();
    let mut changed = 0;
    let mut failed = Vec::new();
    for state in states {
        if state.enable == enable {
            continue;
        }
        match set_enable(&state.instance_name, enable) {
            Ok(()) => changed += 1,
            Err(_) => failed.push(state.instance_name),
        }
    }
    (changed, failed)
}

/// 依備份還原各裝置的 Enable。回傳 (成功還原幾台, 失敗的裝置名稱)。
pub fn restore(states: &[UsbPowerState]) -> (usize, Vec<String>) {
    let mut changed = 0;
    let mut failed = Vec::new();
    for state in states {
        match set_enable(&state.instance_name, state.enable) {
            Ok(()) => changed += 1,
            Err(_) => failed.push(state.instance_name.clone()),
        }
    }
    (changed, failed)
}
