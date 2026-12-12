//! Windows 裝置電量實作（第 1 階段：通用 fallback）。
//!
//! 三條路徑，全部唯讀查詢：
//! 1. 藍牙：SetupAPI 列舉藍牙裝置，讀裝置屬性的電量值。
//! 2. Xbox 手把：XInput 電量等級。
//! 3. HID：列舉 HID 介面，讀標準電量 usage（feature／input report）。
//!
//! 任一路徑失敗只跳過該裝置，不讓整份清單失敗。

use super::{BatteryController, BatteryDevice, BatteryResult, DeviceKind, kind_from_name};
use windows::Win32::Devices::DeviceAndDriverInstallation::{
    DIGCF_DEVICEINTERFACE, DIGCF_PRESENT, GUID_DEVCLASS_BLUETOOTH, HDEVINFO,
    SP_DEVICE_INTERFACE_DATA, SP_DEVICE_INTERFACE_DETAIL_DATA_W, SP_DEVINFO_DATA,
    SetupDiDestroyDeviceInfoList, SetupDiEnumDeviceInfo, SetupDiEnumDeviceInterfaces,
    SetupDiGetClassDevsW, SetupDiGetDeviceInterfaceDetailW, SetupDiGetDevicePropertyW,
};
use windows::Win32::Devices::HumanInterfaceDevice::{
    GUID_DEVINTERFACE_HID, HIDD_ATTRIBUTES, HIDP_CAPS, HIDP_STATUS_SUCCESS, HidD_FreePreparsedData,
    HidD_GetAttributes, HidD_GetFeature, HidD_GetInputReport, HidD_GetManufacturerString,
    HidD_GetPreparsedData, HidD_GetProductString, HidP_Feature, HidP_GetCaps, HidP_GetUsageValue,
    HidP_Input, PHIDP_PREPARSED_DATA,
};
use windows::Win32::Devices::Properties::{
    DEVPKEY_Device_FriendlyName, DEVPKEY_Device_InstanceId, DEVPROPTYPE,
};
use windows::Win32::Foundation::{CloseHandle, DEVPROPKEY, HANDLE, INVALID_HANDLE_VALUE};
use windows::Win32::Storage::FileSystem::{
    CreateFileW, FILE_ATTRIBUTE_NORMAL, FILE_SHARE_READ, FILE_SHARE_WRITE, OPEN_EXISTING,
};
use windows::Win32::UI::Input::XboxController::{
    BATTERY_DEVTYPE_GAMEPAD, BATTERY_LEVEL_EMPTY, BATTERY_LEVEL_FULL, BATTERY_LEVEL_LOW,
    BATTERY_LEVEL_MEDIUM, BATTERY_TYPE_DISCONNECTED, BATTERY_TYPE_WIRED,
    XINPUT_BATTERY_INFORMATION, XInputGetBatteryInformation,
};
use windows::core::{GUID, PCWSTR};

pub struct WindowsBatteryController;

impl BatteryController for WindowsBatteryController {
    fn devices(&self) -> BatteryResult<Vec<BatteryDevice>> {
        let mut devices = Vec::new();
        devices.extend(bluetooth_devices());
        devices.extend(xinput_devices());
        devices.extend(hid_devices());
        devices.sort_by(|a, b| a.name.cmp(&b.name));
        Ok(devices)
    }
}

// ---------------------------------------------------------------------------
// 藍牙：裝置屬性電量
// ---------------------------------------------------------------------------

/// Windows 藍牙裝置電量屬性（「設定」App 顯示的那個值，0~100 的 byte）。
const DEVPROPKEY_BLUETOOTH_BATTERY_LEVEL: DEVPROPKEY = DEVPROPKEY {
    fmtid: GUID::from_u128(0x104ea319_6ee2_4701_bd47_8ddbf425bbe5),
    pid: 2,
};

fn bluetooth_devices() -> Vec<BatteryDevice> {
    let mut out = Vec::new();
    unsafe {
        let Ok(set) = SetupDiGetClassDevsW(
            Some(&GUID_DEVCLASS_BLUETOOTH),
            PCWSTR::null(),
            None,
            DIGCF_PRESENT,
        ) else {
            return out;
        };
        let mut index = 0u32;
        loop {
            let mut devinfo = SP_DEVINFO_DATA {
                cbSize: size_of::<SP_DEVINFO_DATA>() as u32,
                ..Default::default()
            };
            if SetupDiEnumDeviceInfo(set, index, &mut devinfo).is_err() {
                break;
            }
            index += 1;
            // 只有讀得到電量屬性的才列（藍牙介面卡本身沒有這個屬性）。
            let Some(percent) =
                device_property_byte(set, &devinfo, &DEVPROPKEY_BLUETOOTH_BATTERY_LEVEL)
            else {
                continue;
            };
            if percent > 100 {
                continue;
            }
            let name = device_property_string(set, &devinfo, &DEVPKEY_Device_FriendlyName)
                .unwrap_or_else(|| "藍牙裝置".to_string());
            let key = device_property_string(set, &devinfo, &DEVPKEY_Device_InstanceId)
                .unwrap_or_else(|| format!("bt:{name}"));
            out.push(BatteryDevice {
                key,
                kind: kind_from_name(&name),
                name,
                percent: Some(percent),
                charging: false,
                connected: true,
                source: "藍牙",
            });
        }
        let _ = SetupDiDestroyDeviceInfoList(set);
    }
    out
}

/// 讀一筆裝置屬性的原始 bytes；讀不到回 `None`。
unsafe fn device_property_bytes(
    set: HDEVINFO,
    devinfo: &SP_DEVINFO_DATA,
    key: &DEVPROPKEY,
) -> Option<Vec<u8>> {
    unsafe {
        let mut prop_type = DEVPROPTYPE(0);
        let mut required = 0u32;
        // 第一次呼叫只問大小（buffer 給空，預期失敗但會填 required）。
        let _ = SetupDiGetDevicePropertyW(
            set,
            devinfo,
            key,
            &mut prop_type,
            None,
            Some(&mut required),
            0,
        );
        if required == 0 {
            return None;
        }
        let mut buffer = vec![0u8; required as usize];
        SetupDiGetDevicePropertyW(
            set,
            devinfo,
            key,
            &mut prop_type,
            Some(&mut buffer),
            Some(&mut required),
            0,
        )
        .ok()?;
        buffer.truncate(required as usize);
        Some(buffer)
    }
}

unsafe fn device_property_byte(
    set: HDEVINFO,
    devinfo: &SP_DEVINFO_DATA,
    key: &DEVPROPKEY,
) -> Option<u8> {
    let bytes = unsafe { device_property_bytes(set, devinfo, key)? };
    bytes.first().copied()
}

unsafe fn device_property_string(
    set: HDEVINFO,
    devinfo: &SP_DEVINFO_DATA,
    key: &DEVPROPKEY,
) -> Option<String> {
    let bytes = unsafe { device_property_bytes(set, devinfo, key)? };
    let units: Vec<u16> = bytes
        .chunks_exact(2)
        .map(|c| u16::from_le_bytes([c[0], c[1]]))
        .take_while(|&u| u != 0)
        .collect();
    let text = String::from_utf16_lossy(&units).trim().to_string();
    if text.is_empty() { None } else { Some(text) }
}

// ---------------------------------------------------------------------------
// Xbox 手把：XInput
// ---------------------------------------------------------------------------

fn xinput_devices() -> Vec<BatteryDevice> {
    let mut out = Vec::new();
    for index in 0..4u32 {
        let mut info = XINPUT_BATTERY_INFORMATION::default();
        let rc = unsafe { XInputGetBatteryInformation(index, BATTERY_DEVTYPE_GAMEPAD, &mut info) };
        if rc != 0 || info.BatteryType == BATTERY_TYPE_DISCONNECTED {
            continue;
        }
        // XInput 只有粗略等級，換算成約略百分比顯示。
        let (name, percent) = if info.BatteryType == BATTERY_TYPE_WIRED {
            (format!("Xbox 手把 {}（有線）", index + 1), None)
        } else {
            let percent = match info.BatteryLevel {
                BATTERY_LEVEL_EMPTY => 5,
                BATTERY_LEVEL_LOW => 30,
                BATTERY_LEVEL_MEDIUM => 60,
                BATTERY_LEVEL_FULL => 100,
                _ => continue,
            };
            (format!("Xbox 手把 {}", index + 1), Some(percent))
        };
        out.push(BatteryDevice {
            key: format!("xinput:{index}"),
            name,
            kind: DeviceKind::Controller,
            percent,
            charging: false,
            connected: true,
            source: "XInput",
        });
    }
    out
}

// ---------------------------------------------------------------------------
// HID 通用電量 usage
// ---------------------------------------------------------------------------

/// 標準電量 usage：(usage page, usage)。
/// 0x06/0x20 = Generic Device Controls / Battery Strength；
/// 0x85/0x66 = Battery System / Absolute State Of Charge。
const BATTERY_USAGES: [(u16, u16); 2] = [(0x06, 0x20), (0x85, 0x66)];

fn hid_devices() -> Vec<BatteryDevice> {
    let mut out = Vec::new();
    unsafe {
        let Ok(set) = SetupDiGetClassDevsW(
            Some(&GUID_DEVINTERFACE_HID),
            PCWSTR::null(),
            None,
            DIGCF_PRESENT | DIGCF_DEVICEINTERFACE,
        ) else {
            return out;
        };
        let mut index = 0u32;
        loop {
            let mut iface = SP_DEVICE_INTERFACE_DATA {
                cbSize: size_of::<SP_DEVICE_INTERFACE_DATA>() as u32,
                ..Default::default()
            };
            if SetupDiEnumDeviceInterfaces(set, None, &GUID_DEVINTERFACE_HID, index, &mut iface)
                .is_err()
            {
                break;
            }
            index += 1;
            let Some(path) = device_interface_path(set, &iface) else {
                continue;
            };
            if let Some(device) = hid_device_battery(&path) {
                // 同一台裝置可能有多個 collection 都讀得到電量，
                // 以 key 去重（VID:PID＋名稱）。
                if !out.iter().any(|d: &BatteryDevice| d.key == device.key) {
                    out.push(device);
                }
            }
        }
        let _ = SetupDiDestroyDeviceInfoList(set);
    }
    out
}

/// 取得 HID 介面的裝置路徑（`\\?\hid#...`）。
unsafe fn device_interface_path(
    set: HDEVINFO,
    iface: &SP_DEVICE_INTERFACE_DATA,
) -> Option<Vec<u16>> {
    unsafe {
        let mut required = 0u32;
        let _ = SetupDiGetDeviceInterfaceDetailW(set, iface, None, 0, Some(&mut required), None);
        if required == 0 {
            return None;
        }
        let mut buffer = vec![0u8; required as usize];
        let detail = buffer.as_mut_ptr() as *mut SP_DEVICE_INTERFACE_DETAIL_DATA_W;
        (*detail).cbSize = size_of::<SP_DEVICE_INTERFACE_DETAIL_DATA_W>() as u32;
        SetupDiGetDeviceInterfaceDetailW(
            set,
            iface,
            Some(detail),
            required,
            Some(&mut required),
            None,
        )
        .ok()?;
        // DevicePath 是緊接在 cbSize 後面的 null 結尾寬字串。
        let path_ptr = (*detail).DevicePath.as_ptr();
        let mut len = 0usize;
        while *path_ptr.add(len) != 0 {
            len += 1;
        }
        Some(std::slice::from_raw_parts(path_ptr, len + 1).to_vec())
    }
}

/// 開一台 HID 裝置讀標準電量 usage；讀不到回 `None`。
unsafe fn hid_device_battery(path: &[u16]) -> Option<BatteryDevice> {
    unsafe {
        // 鍵盤／滑鼠不允許 GENERIC_READ 開啟；zero-access 仍可讀 feature report。
        let handle = CreateFileW(
            PCWSTR(path.as_ptr()),
            0,
            FILE_SHARE_READ | FILE_SHARE_WRITE,
            None,
            OPEN_EXISTING,
            FILE_ATTRIBUTE_NORMAL,
            None,
        )
        .ok()?;
        if handle == INVALID_HANDLE_VALUE {
            return None;
        }
        let result = hid_device_battery_inner(handle);
        let _ = CloseHandle(handle);
        result
    }
}

unsafe fn hid_device_battery_inner(handle: HANDLE) -> Option<BatteryDevice> {
    unsafe {
        let mut attrs = HIDD_ATTRIBUTES {
            Size: size_of::<HIDD_ATTRIBUTES>() as u32,
            ..Default::default()
        };
        if !HidD_GetAttributes(handle, &mut attrs) {
            return None;
        }
        let mut preparsed = PHIDP_PREPARSED_DATA(0);
        if !HidD_GetPreparsedData(handle, &mut preparsed) || preparsed.0 == 0 {
            return None;
        }
        let result = hid_battery_from_preparsed(handle, &attrs, preparsed);
        let _ = HidD_FreePreparsedData(preparsed);
        result
    }
}

unsafe fn hid_battery_from_preparsed(
    handle: HANDLE,
    attrs: &HIDD_ATTRIBUTES,
    preparsed: PHIDP_PREPARSED_DATA,
) -> Option<BatteryDevice> {
    unsafe {
        let mut caps = HIDP_CAPS::default();
        if HidP_GetCaps(preparsed, &mut caps) != HIDP_STATUS_SUCCESS {
            return None;
        }
        // 先 feature report，再 input report；兩種電量 usage 都試。
        let mut percent = None;
        for (report_type, report_len, is_feature) in [
            (HidP_Feature, caps.FeatureReportByteLength, true),
            (HidP_Input, caps.InputReportByteLength, false),
        ] {
            if report_len == 0 {
                continue;
            }
            let mut report = vec![0u8; report_len as usize];
            let got = if is_feature {
                HidD_GetFeature(
                    handle,
                    report.as_mut_ptr() as *mut core::ffi::c_void,
                    report_len as u32,
                )
            } else {
                HidD_GetInputReport(
                    handle,
                    report.as_mut_ptr() as *mut core::ffi::c_void,
                    report_len as u32,
                )
            };
            if !got {
                continue;
            }
            for (page, usage) in BATTERY_USAGES {
                let mut value = 0u32;
                let status = HidP_GetUsageValue(
                    report_type,
                    page,
                    None,
                    usage,
                    &mut value,
                    preparsed,
                    &report,
                );
                if status == HIDP_STATUS_SUCCESS && value <= 100 {
                    percent = Some(value as u8);
                    break;
                }
            }
            if percent.is_some() {
                break;
            }
        }
        let percent = percent?;

        let product = hid_string(handle, true);
        let manufacturer = hid_string(handle, false);
        let name = match (manufacturer, product) {
            (Some(m), Some(p)) if !p.starts_with(&m) => format!("{m} {p}"),
            (_, Some(p)) => p,
            (Some(m), None) => m,
            (None, None) => format!("HID 裝置 {:04X}:{:04X}", attrs.VendorID, attrs.ProductID),
        };
        // 種類：先看 top-level usage（Generic Desktop），再看名稱關鍵字。
        let kind = if caps.UsagePage == 0x01 {
            match caps.Usage {
                0x02 => DeviceKind::Mouse,
                0x06 => DeviceKind::Keyboard,
                0x04 | 0x05 => DeviceKind::Controller,
                _ => kind_from_name(&name),
            }
        } else {
            kind_from_name(&name)
        };
        Some(BatteryDevice {
            key: format!(
                "hid:{:04x}:{:04x}:{}",
                attrs.VendorID, attrs.ProductID, name
            ),
            name,
            kind,
            percent: Some(percent),
            charging: false,
            connected: true,
            source: "HID",
        })
    }
}

/// 讀 HID 裝置字串（product／manufacturer）；讀不到回 `None`。
unsafe fn hid_string(handle: HANDLE, product: bool) -> Option<String> {
    unsafe {
        let mut buffer = [0u16; 256];
        let ok = if product {
            HidD_GetProductString(
                handle,
                buffer.as_mut_ptr() as *mut core::ffi::c_void,
                (buffer.len() * 2) as u32,
            )
        } else {
            HidD_GetManufacturerString(
                handle,
                buffer.as_mut_ptr() as *mut core::ffi::c_void,
                (buffer.len() * 2) as u32,
            )
        };
        if !ok {
            return None;
        }
        let len = buffer.iter().position(|&u| u == 0).unwrap_or(buffer.len());
        let text = String::from_utf16_lossy(&buffer[..len]).trim().to_string();
        if text.is_empty() { None } else { Some(text) }
    }
}
