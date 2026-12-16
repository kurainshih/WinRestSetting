//! 多螢幕（v0.12）：螢幕名稱與 Win+P 顯示方式。
//!
//! - 名稱：`QueryDisplayConfig` 列出目前在顯示的路徑，每條路徑用
//!   `DisplayConfigGetDeviceInfo` 讀來源的 GDI 裝置名稱（`\\.\DISPLAY1`，跟
//!   `GetMonitorInfoW` 的 `szDevice` 一樣，用來對到 HMONITOR）和目標螢幕的
//!   EDID 名稱（`monitorFriendlyDeviceName`，「顯示器」設定頁看到的名稱）。
//!   DDC/CI 的 `szPhysicalMonitorDescription` 通常只是「一般 PnP 監視器」。
//! - 顯示方式：`QueryDisplayConfig(QDC_DATABASE_CURRENT)` 回傳目前的拓撲
//!   （內部／同步／延伸／外部），`SetDisplayConfig(SDC_APPLY | SDC_TOPOLOGY_*)`
//!   切換，跟 Win+P 面板與 `DisplaySwitch.exe` 一樣。
//!   接了幾台螢幕用 `QDC_ALL_PATHS` 數 `targetAvailable` 的目標。

use super::{DisplayError, DisplayResult, Projection, ProjectionMode};
use std::collections::{HashMap, HashSet};
use windows::Win32::Devices::Display::{
    DISPLAYCONFIG_DEVICE_INFO_GET_SOURCE_NAME, DISPLAYCONFIG_DEVICE_INFO_GET_TARGET_NAME,
    DISPLAYCONFIG_MODE_INFO, DISPLAYCONFIG_OUTPUT_TECHNOLOGY_DISPLAYPORT_EMBEDDED,
    DISPLAYCONFIG_OUTPUT_TECHNOLOGY_INTERNAL, DISPLAYCONFIG_OUTPUT_TECHNOLOGY_UDI_EMBEDDED,
    DISPLAYCONFIG_PATH_INFO, DISPLAYCONFIG_SOURCE_DEVICE_NAME, DISPLAYCONFIG_TARGET_DEVICE_NAME,
    DISPLAYCONFIG_TOPOLOGY_CLONE, DISPLAYCONFIG_TOPOLOGY_EXTEND, DISPLAYCONFIG_TOPOLOGY_EXTERNAL,
    DISPLAYCONFIG_TOPOLOGY_ID, DISPLAYCONFIG_TOPOLOGY_INTERNAL,
    DISPLAYCONFIG_VIDEO_OUTPUT_TECHNOLOGY, DisplayConfigGetDeviceInfo, GetDisplayConfigBufferSizes,
    QDC_ALL_PATHS, QDC_DATABASE_CURRENT, QDC_ONLY_ACTIVE_PATHS, QUERY_DISPLAY_CONFIG_FLAGS,
    QueryDisplayConfig, SDC_APPLY, SDC_TOPOLOGY_CLONE, SDC_TOPOLOGY_EXTEND, SDC_TOPOLOGY_EXTERNAL,
    SDC_TOPOLOGY_INTERNAL, SetDisplayConfig,
};
use windows::Win32::Foundation::{ERROR_INSUFFICIENT_BUFFER, ERROR_SUCCESS};

/// 一台在顯示中的螢幕（一條顯示路徑的目標端）。
#[derive(Debug, Clone)]
pub struct TargetName {
    /// EDID 名稱；筆電內建面板常常是空的。
    pub name: String,
    /// 內建面板（筆電螢幕）。
    pub internal: bool,
}

fn wide_to_string(raw: &[u16]) -> String {
    let end = raw.iter().position(|&c| c == 0).unwrap_or(raw.len());
    String::from_utf16_lossy(&raw[..end]).trim().to_string()
}

fn is_internal(tech: DISPLAYCONFIG_VIDEO_OUTPUT_TECHNOLOGY) -> bool {
    tech == DISPLAYCONFIG_OUTPUT_TECHNOLOGY_INTERNAL
        || tech == DISPLAYCONFIG_OUTPUT_TECHNOLOGY_DISPLAYPORT_EMBEDDED
        || tech == DISPLAYCONFIG_OUTPUT_TECHNOLOGY_UDI_EMBEDDED
}

/// `QueryDisplayConfig`：先問緩衝區大小再查；中途螢幕變動（大小不夠）就重試幾次。
fn query(
    flags: QUERY_DISPLAY_CONFIG_FLAGS,
) -> DisplayResult<(Vec<DISPLAYCONFIG_PATH_INFO>, DISPLAYCONFIG_TOPOLOGY_ID)> {
    for _ in 0..3 {
        let (mut path_count, mut mode_count) = (0u32, 0u32);
        let err = unsafe { GetDisplayConfigBufferSizes(flags, &mut path_count, &mut mode_count) };
        if err != ERROR_SUCCESS {
            return Err(DisplayError(format!(
                "讀取顯示設定失敗（錯誤碼 {}）",
                err.0
            )));
        }
        let mut paths = vec![DISPLAYCONFIG_PATH_INFO::default(); path_count as usize];
        let mut modes = vec![DISPLAYCONFIG_MODE_INFO::default(); mode_count as usize];
        let mut topology = DISPLAYCONFIG_TOPOLOGY_ID::default();
        // 只有 QDC_DATABASE_CURRENT 可以（也必須）傳拓撲指標，其他旗標傳了會回參數錯誤。
        let topology_ptr = if flags == QDC_DATABASE_CURRENT {
            Some(&mut topology as *mut DISPLAYCONFIG_TOPOLOGY_ID)
        } else {
            None
        };
        let err = unsafe {
            QueryDisplayConfig(
                flags,
                &mut path_count,
                paths.as_mut_ptr(),
                &mut mode_count,
                modes.as_mut_ptr(),
                topology_ptr,
            )
        };
        if err == ERROR_INSUFFICIENT_BUFFER {
            continue;
        }
        if err != ERROR_SUCCESS {
            return Err(DisplayError(format!(
                "讀取顯示設定失敗（錯誤碼 {}）",
                err.0
            )));
        }
        paths.truncate(path_count as usize);
        return Ok((paths, topology));
    }
    Err(DisplayError(
        "讀取顯示設定失敗（螢幕一直在變動）".to_string(),
    ))
}

fn source_gdi_name(path: &DISPLAYCONFIG_PATH_INFO) -> Option<String> {
    let mut request = DISPLAYCONFIG_SOURCE_DEVICE_NAME::default();
    request.header.r#type = DISPLAYCONFIG_DEVICE_INFO_GET_SOURCE_NAME;
    request.header.size = std::mem::size_of::<DISPLAYCONFIG_SOURCE_DEVICE_NAME>() as u32;
    request.header.adapterId = path.sourceInfo.adapterId;
    request.header.id = path.sourceInfo.id;
    if unsafe { DisplayConfigGetDeviceInfo(&mut request.header) } != 0 {
        return None;
    }
    Some(wide_to_string(&request.viewGdiDeviceName))
}

fn target_name(path: &DISPLAYCONFIG_PATH_INFO) -> TargetName {
    let mut request = DISPLAYCONFIG_TARGET_DEVICE_NAME::default();
    request.header.r#type = DISPLAYCONFIG_DEVICE_INFO_GET_TARGET_NAME;
    request.header.size = std::mem::size_of::<DISPLAYCONFIG_TARGET_DEVICE_NAME>() as u32;
    request.header.adapterId = path.targetInfo.adapterId;
    request.header.id = path.targetInfo.id;
    let internal_by_path = is_internal(path.targetInfo.outputTechnology);
    if unsafe { DisplayConfigGetDeviceInfo(&mut request.header) } != 0 {
        return TargetName {
            name: String::new(),
            internal: internal_by_path,
        };
    }
    TargetName {
        name: wide_to_string(&request.monitorFriendlyDeviceName),
        internal: internal_by_path || is_internal(request.outputTechnology),
    }
}

/// GDI 裝置名稱（`\\.\DISPLAY1`）→ 那個來源上的螢幕（同步顯示時一個來源有好幾台）。
/// 讀不到時回傳空表，呼叫端退回 DDC/CI 的描述。
pub fn names_by_gdi_device() -> HashMap<String, Vec<TargetName>> {
    let mut table: HashMap<String, Vec<TargetName>> = HashMap::new();
    let Ok((paths, _)) = query(QDC_ONLY_ACTIVE_PATHS) else {
        return table;
    };
    for path in &paths {
        let Some(gdi) = source_gdi_name(path) else {
            continue;
        };
        table
            .entry(gdi.to_ascii_uppercase())
            .or_default()
            .push(target_name(path));
    }
    table
}

pub fn projection() -> DisplayResult<Projection> {
    let (all_paths, _) = query(QDC_ALL_PATHS)?;
    // QDC_ALL_PATHS 是「每個來源 × 每個目標」的組合，同一台螢幕會出現很多次。
    let connected: HashSet<(u32, i32, u32)> = all_paths
        .iter()
        .filter(|p| p.targetInfo.targetAvailable.as_bool())
        .map(|p| {
            (
                p.targetInfo.adapterId.LowPart,
                p.targetInfo.adapterId.HighPart,
                p.targetInfo.id,
            )
        })
        .collect();
    // 讀不到拓撲（少數驅動不支援資料庫查詢）就當成自訂排列，仍可切換。
    let mode = query(QDC_DATABASE_CURRENT)
        .ok()
        .and_then(|(_, topology)| match topology {
            DISPLAYCONFIG_TOPOLOGY_INTERNAL => Some(ProjectionMode::PcScreenOnly),
            DISPLAYCONFIG_TOPOLOGY_CLONE => Some(ProjectionMode::Duplicate),
            DISPLAYCONFIG_TOPOLOGY_EXTEND => Some(ProjectionMode::Extend),
            DISPLAYCONFIG_TOPOLOGY_EXTERNAL => Some(ProjectionMode::SecondScreenOnly),
            _ => None,
        });
    Ok(Projection {
        connected: connected.len(),
        mode,
    })
}

pub fn set_projection(mode: ProjectionMode) -> DisplayResult<()> {
    let topology = match mode {
        ProjectionMode::PcScreenOnly => SDC_TOPOLOGY_INTERNAL,
        ProjectionMode::Duplicate => SDC_TOPOLOGY_CLONE,
        ProjectionMode::Extend => SDC_TOPOLOGY_EXTEND,
        ProjectionMode::SecondScreenOnly => SDC_TOPOLOGY_EXTERNAL,
    };
    let code = unsafe { SetDisplayConfig(None, None, SDC_APPLY | topology) };
    if code != 0 {
        return Err(DisplayError(format!(
            "Windows 沒有切換成「{}」（錯誤碼 {code}）",
            mode.label()
        )));
    }
    Ok(())
}
