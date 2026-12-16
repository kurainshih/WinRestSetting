//! 內建工具類（v0.9）：一鍵動作，不是開關。
//!
//! 參考 winutil（MIT）的 Config／Features 構想，只參考行為、Rust 重寫：
//! - 建立系統還原點（WMI SystemRestore）
//! - DNS 切換（預設集寫入網卡登錄值＋清除快取）
//! - Windows 選用功能開關（DISM）
//! - 修復工具（DISM／SFC／網路重設／Windows Update 重設）
//! - OneDrive 移除（官方解除安裝程式）
//!
//! 需要管理員權限的工具由 UI 走 UAC 提權、以 `--tool <id>` 命令列模式
//! 在主控台視窗執行（使用者看得到進度），主程式本身不提權。

/// DNS 預設集（名稱、主要、次要）。資料對照 winutil 的 dns.json。
/// 次要與 IPv6 欄位只在 Windows 實作讀取。
#[allow(dead_code)]
pub struct DnsPreset {
    pub id: &'static str,
    pub name: &'static str,
    pub primary: &'static str,
    pub secondary: &'static str,
    pub primary6: &'static str,
    pub secondary6: &'static str,
}

pub static DNS_PRESETS: &[DnsPreset] = &[
    DnsPreset {
        id: "cloudflare",
        name: "Cloudflare",
        primary: "1.1.1.1",
        secondary: "1.0.0.1",
        primary6: "2606:4700:4700::1111",
        secondary6: "2606:4700:4700::1001",
    },
    DnsPreset {
        id: "google",
        name: "Google",
        primary: "8.8.8.8",
        secondary: "8.8.4.4",
        primary6: "2001:4860:4860::8888",
        secondary6: "2001:4860:4860::8844",
    },
    DnsPreset {
        id: "quad9",
        name: "Quad9",
        primary: "9.9.9.9",
        secondary: "149.112.112.112",
        primary6: "2620:fe::fe",
        secondary6: "2620:fe::9",
    },
    DnsPreset {
        id: "adguard",
        name: "AdGuard（擋廣告）",
        primary: "94.140.14.14",
        secondary: "94.140.15.15",
        primary6: "2a10:50c0::ad1:ff",
        secondary6: "2a10:50c0::ad2:ff",
    },
    DnsPreset {
        id: "cloudflare-malware",
        name: "Cloudflare（擋惡意網站）",
        primary: "1.1.1.2",
        secondary: "1.0.0.2",
        primary6: "2606:4700:4700::1112",
        secondary6: "2606:4700:4700::1002",
    },
    DnsPreset {
        id: "opendns",
        name: "OpenDNS",
        primary: "208.67.222.222",
        secondary: "208.67.220.220",
        primary6: "2620:119:35::35",
        secondary6: "2620:119:53::53",
    },
];

pub fn dns_preset_by_id(id: &str) -> Option<&'static DnsPreset> {
    DNS_PRESETS.iter().find(|p| p.id == id)
}

/// Windows 選用功能（精選清單，對照 winutil 的 feature.json）。
/// 一列可能對應多個 DISM 功能名稱（例如 WSL 需要兩個）。
/// dism_names 只在 Windows 實作讀取。
#[allow(dead_code)]
pub struct WindowsFeature {
    pub id: &'static str,
    pub name: &'static str,
    pub desc: &'static str,
    pub dism_names: &'static [&'static str],
}

pub static WINDOWS_FEATURES: &[WindowsFeature] = &[
    WindowsFeature {
        id: "netfx3",
        name: ".NET Framework 3.5",
        desc: "舊版 .NET（2.0／3.0／3.5），部分舊程式需要",
        dism_names: &["NetFx3"],
    },
    WindowsFeature {
        id: "hyperv",
        name: "Hyper-V",
        desc: "微軟虛擬化平台（需 Pro 以上版本與虛擬化支援）",
        dism_names: &["Microsoft-Hyper-V-All"],
    },
    WindowsFeature {
        id: "sandbox",
        name: "Windows 沙箱",
        desc: "一次性隔離桌面環境（需 Pro 以上版本）",
        dism_names: &["Containers-DisposableClientVM"],
    },
    WindowsFeature {
        id: "wsl",
        name: "WSL（Linux 子系統）",
        desc: "Windows Subsystem for Linux＋虛擬機器平台",
        dism_names: &[
            "VirtualMachinePlatform",
            "Microsoft-Windows-Subsystem-Linux",
        ],
    },
    WindowsFeature {
        id: "wmp",
        name: "Windows Media Player",
        desc: "傳統媒體播放器",
        dism_names: &["WindowsMediaPlayer"],
    },
    WindowsFeature {
        id: "directplay",
        name: "DirectPlay",
        desc: "舊遊戲需要的 DirectX 元件",
        dism_names: &["DirectPlay"],
    },
    WindowsFeature {
        id: "telnet",
        name: "Telnet 用戶端",
        desc: "命令列 Telnet 工具",
        dism_names: &["TelnetClient"],
    },
    WindowsFeature {
        id: "tftp",
        name: "TFTP 用戶端",
        desc: "命令列 TFTP 工具",
        dism_names: &["TFTP"],
    },
    WindowsFeature {
        id: "nfs",
        name: "NFS 用戶端",
        desc: "掛載 NFS 網路檔案系統",
        dism_names: &["ServicesForNFS-ClientOnly", "ClientForNFS-Infrastructure"],
    },
    WindowsFeature {
        id: "print-to-pdf",
        name: "Microsoft 列印成 PDF",
        desc: "虛擬 PDF 印表機",
        dism_names: &["Printing-PrintToPDFServices-Features"],
    },
];

pub fn windows_feature_by_id(id: &str) -> Option<&'static WindowsFeature> {
    WINDOWS_FEATURES.iter().find(|f| f.id == id)
}

/// 修復工具的一筆。
pub struct RepairTool {
    pub id: &'static str,
    pub name: &'static str,
    pub desc: &'static str,
    /// 破壞性較高、UI 要兩次確認。
    pub destructive: bool,
}

pub static REPAIR_TOOLS: &[RepairTool] = &[
    RepairTool {
        id: "repair-dism",
        name: "DISM 系統映像修復",
        desc: "DISM /Online /Cleanup-Image /RestoreHealth，修復系統元件存放區（需數分鐘）",
        destructive: false,
    },
    RepairTool {
        id: "repair-sfc",
        name: "SFC 系統檔案檢查",
        desc: "sfc /scannow，檢查並修復受保護的系統檔案（需數分鐘）",
        destructive: false,
    },
    RepairTool {
        id: "repair-network",
        name: "網路重設",
        desc: "重設 Winsock 與 TCP/IP、釋放並更新 IP、清除 DNS 快取（完成後需重新開機）",
        destructive: true,
    },
    RepairTool {
        id: "repair-windows-update",
        name: "Windows Update 重設",
        desc: "停止更新服務、把 SoftwareDistribution 與 catroot2 改名備份、重啟服務",
        destructive: true,
    },
];

pub fn repair_tool_by_id(id: &str) -> Option<&'static RepairTool> {
    REPAIR_TOOLS.iter().find(|t| t.id == id)
}

/// 工具是否需要管理員權限（UI 決定要不要走 UAC 提權）。
pub fn tool_needs_elevation(id: &str) -> bool {
    // OneDrive 解除安裝是 per-user，不需提權；其餘全部需要。
    id != "remove-onedrive"
}

/// 執行一個工具（命令列模式與 UI 直接執行共用）。
/// `arg` 依工具而定：DNS 預設 id／"dhcp"、功能 id＋"on"/"off" 等。
/// 進度以 println 輸出（提權主控台視窗看得到）。
pub fn run_tool(id: &str, args: &[&str]) -> Result<String, String> {
    match id {
        "create-restore-point" => create_restore_point(),
        "set-dns" => {
            let preset_id = args.first().copied().unwrap_or("dhcp");
            if preset_id == "dhcp" {
                set_dns(None)
            } else {
                let preset = dns_preset_by_id(preset_id)
                    .ok_or_else(|| format!("找不到 DNS 預設：{preset_id}"))?;
                set_dns(Some(preset))
            }
        }
        "set-feature" => {
            let feature_id = args.first().copied().unwrap_or_default();
            let enable = args.get(1).copied() == Some("on");
            let feature = windows_feature_by_id(feature_id)
                .ok_or_else(|| format!("找不到 Windows 功能：{feature_id}"))?;
            set_feature(feature, enable)
        }
        "remove-onedrive" => remove_onedrive(),
        _ if repair_tool_by_id(id).is_some() => run_repair(id),
        _ => Err(format!("找不到工具：{id}")),
    }
}

// ---------------------------------------------------------------------------
// Windows 實作
// ---------------------------------------------------------------------------

#[cfg(windows)]
fn create_restore_point() -> Result<String, String> {
    windows_impl::create_restore_point()
}

#[cfg(not(windows))]
fn create_restore_point() -> Result<String, String> {
    Err("工具僅支援 Windows".to_string())
}

/// 目前網卡設定的 DNS（顯示用）；`None` 代表自動取得（DHCP）或讀不到。
pub fn current_dns() -> Option<String> {
    #[cfg(windows)]
    {
        windows_impl::current_dns()
    }
    #[cfg(not(windows))]
    {
        None
    }
}

#[cfg(windows)]
fn set_dns(preset: Option<&DnsPreset>) -> Result<String, String> {
    windows_impl::set_dns(preset)
}

#[cfg(not(windows))]
fn set_dns(_preset: Option<&DnsPreset>) -> Result<String, String> {
    Err("工具僅支援 Windows".to_string())
}

/// 查詢精選 Windows 功能的啟用狀態（DISM，慢，UI 在背景執行緒呼叫）。
/// 回傳 feature id → 是否啟用（多個 DISM 名稱時全部啟用才算啟用）。
pub fn feature_states() -> std::collections::HashMap<String, bool> {
    #[cfg(windows)]
    {
        windows_impl::feature_states()
    }
    #[cfg(not(windows))]
    {
        std::collections::HashMap::new()
    }
}

#[cfg(windows)]
fn set_feature(feature: &WindowsFeature, enable: bool) -> Result<String, String> {
    windows_impl::set_feature(feature, enable)
}

#[cfg(not(windows))]
fn set_feature(_feature: &WindowsFeature, _enable: bool) -> Result<String, String> {
    Err("工具僅支援 Windows".to_string())
}

#[cfg(windows)]
fn remove_onedrive() -> Result<String, String> {
    windows_impl::remove_onedrive()
}

#[cfg(not(windows))]
fn remove_onedrive() -> Result<String, String> {
    Err("工具僅支援 Windows".to_string())
}

#[cfg(windows)]
fn run_repair(id: &str) -> Result<String, String> {
    windows_impl::run_repair(id)
}

#[cfg(not(windows))]
fn run_repair(_id: &str) -> Result<String, String> {
    Err("工具僅支援 Windows".to_string())
}

/// 解析 `DISM /Online /Get-Features /Format:Table` 輸出：
/// 功能名稱 → 是否啟用。輸出本地化，狀態同時認英文與繁中。
/// 純函式，可單元測試。只在 Windows 用（Linux 的查詢是 stub）。
#[allow(dead_code)]
pub fn parse_dism_features(text: &str) -> std::collections::HashMap<String, bool> {
    let mut out = std::collections::HashMap::new();
    for line in text.lines() {
        let mut parts = line.split('|');
        let (Some(name), Some(state)) = (parts.next(), parts.next()) else {
            continue;
        };
        let name = name.trim();
        let state = state.trim();
        if name.is_empty() || name.starts_with('-') {
            continue;
        }
        // 「Disabled with Payload Removed」「Enable Pending」這類狀態也要認得；
        // 先看停用（英文 "Disabled" 不含 "Enabled"，但中文「已停用」要先比）。
        let lower = state.to_ascii_lowercase();
        let enabled = if lower.starts_with("disable") || state.contains("停用") {
            Some(false)
        } else if lower.starts_with("enable") || state.contains("啟用") {
            Some(true)
        } else {
            None
        };
        if let Some(enabled) = enabled {
            out.insert(name.to_string(), enabled);
        }
    }
    out
}

#[cfg(windows)]
mod windows_impl {
    use super::{DnsPreset, WindowsFeature, parse_dism_features};
    use std::collections::HashMap;

    fn run_command(program: &str, args: &[&str]) -> Result<String, String> {
        println!("> {program} {}", args.join(" "));
        let output = crate::process::command(program)
            .args(args)
            .output()
            .map_err(|e| format!("{program} 執行失敗：{e}"))?;
        let stdout = crate::process::decode_output(&output.stdout);
        let stderr = crate::process::decode_output(&output.stderr);
        if !stdout.trim().is_empty() {
            println!("{}", stdout.trim());
        }
        if output.status.success() {
            Ok(stdout.to_string())
        } else {
            Err(format!(
                "{program} 失敗（exit {}）：{}",
                output.status,
                stderr.trim()
            ))
        }
    }

    // -- 系統還原點（WMI root\default SystemRestore）-------------------------

    pub fn create_restore_point() -> Result<String, String> {
        use windows::Win32::System::Com::{
            CLSCTX_ALL, CoCreateInstance, CoSetProxyBlanket, EOAC_NONE, RPC_C_AUTHN_LEVEL_DEFAULT,
            RPC_C_IMP_LEVEL_IMPERSONATE,
        };
        use windows::Win32::System::Rpc::{RPC_C_AUTHN_WINNT, RPC_C_AUTHZ_NONE};
        use windows::Win32::System::Variant::{VARIANT, VT_BSTR, VT_I4};
        use windows::Win32::System::Wmi::{
            IWbemClassObject, IWbemContext, IWbemLocator, WBEM_GENERIC_FLAG_TYPE, WbemLocator,
        };
        use windows::core::{BSTR, PCWSTR};

        crate::com::ensure();

        fn pcwstr(name: &str) -> (Vec<u16>, PCWSTR) {
            let wide: Vec<u16> = name.encode_utf16().chain(std::iter::once(0)).collect();
            let ptr = PCWSTR(wide.as_ptr());
            (wide, ptr)
        }

        unsafe {
            let locator: IWbemLocator =
                CoCreateInstance(&WbemLocator, None, CLSCTX_ALL).map_err(|e| e.to_string())?;
            let services = locator
                .ConnectServer(
                    &BSTR::from("ROOT\\default"),
                    &BSTR::from(""),
                    &BSTR::from(""),
                    &BSTR::from(""),
                    0,
                    &BSTR::from(""),
                    None::<&IWbemContext>,
                )
                .map_err(|e| format!("連接 WMI 失敗：{e}"))?;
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
            .map_err(|e| format!("設定 WMI 安全層失敗：{e}"))?;

            let mut class_obj: Option<IWbemClassObject> = None;
            services
                .GetObject(
                    &BSTR::from("SystemRestore"),
                    WBEM_GENERIC_FLAG_TYPE(0),
                    None::<&IWbemContext>,
                    Some(&mut class_obj),
                    None,
                )
                .map_err(|e| format!("取得 SystemRestore 類別失敗：{e}"))?;
            let class_obj = class_obj.ok_or("取得 SystemRestore 類別失敗")?;

            let mut in_signature: Option<IWbemClassObject> = None;
            let mut out_signature: Option<IWbemClassObject> = None;
            let (_wide, method_name) = pcwstr("CreateRestorePoint");
            class_obj
                .GetMethod(method_name, 0, &mut in_signature, &mut out_signature)
                .map_err(|e| format!("取得 CreateRestorePoint 簽名失敗：{e}"))?;
            let in_signature = in_signature.ok_or("取得 CreateRestorePoint 簽名失敗")?;
            let in_params = in_signature
                .SpawnInstance(0)
                .map_err(|e| format!("建立還原點參數失敗：{e}"))?;

            let mut desc_var = std::mem::zeroed::<VARIANT>();
            (*desc_var.Anonymous.Anonymous).vt = VT_BSTR;
            (*desc_var.Anonymous.Anonymous).Anonymous.bstrVal =
                std::mem::ManuallyDrop::new(BSTR::from("WinRestSetting 建立的還原點"));
            let mut type_var = std::mem::zeroed::<VARIANT>();
            (*type_var.Anonymous.Anonymous).vt = VT_I4;
            (*type_var.Anonymous.Anonymous).Anonymous.lVal = 12; // MODIFY_SETTINGS
            let mut event_var = std::mem::zeroed::<VARIANT>();
            (*event_var.Anonymous.Anonymous).vt = VT_I4;
            (*event_var.Anonymous.Anonymous).Anonymous.lVal = 100; // BEGIN_SYSTEM_CHANGE

            let (_w1, desc_name) = pcwstr("Description");
            let (_w2, type_name) = pcwstr("RestorePointType");
            let (_w3, event_name) = pcwstr("EventType");
            in_params
                .Put(desc_name, 0, &desc_var, 0)
                .map_err(|e| e.to_string())?;
            in_params
                .Put(type_name, 0, &type_var, 0)
                .map_err(|e| e.to_string())?;
            in_params
                .Put(event_name, 0, &event_var, 0)
                .map_err(|e| e.to_string())?;

            let mut out_params: Option<IWbemClassObject> = None;
            services
                .ExecMethod(
                    &BSTR::from("SystemRestore"),
                    &BSTR::from("CreateRestorePoint"),
                    WBEM_GENERIC_FLAG_TYPE(0),
                    None::<&IWbemContext>,
                    &in_params,
                    Some(&mut out_params),
                    None,
                )
                .map_err(|e| format!("建立還原點失敗（需管理員權限）：{e}"))?;
            if let Some(out_params) = out_params {
                let (_w4, return_name) = pcwstr("ReturnValue");
                let mut return_var = std::mem::zeroed::<VARIANT>();
                if out_params
                    .Get(return_name, 0, &mut return_var, None, None)
                    .is_ok()
                {
                    let code = (*return_var.Anonymous.Anonymous).Anonymous.lVal;
                    if code != 0 {
                        return Err(format!(
                            "建立還原點失敗（ReturnValue={code}；系統保護可能未開啟，或 24 小時內已建立過）"
                        ));
                    }
                }
            }
            Ok("已建立系統還原點。".to_string())
        }
    }

    // -- DNS 切換（網卡登錄值）------------------------------------------------

    const TCPIP_INTERFACES: &str =
        "SYSTEM\\CurrentControlSet\\Services\\Tcpip\\Parameters\\Interfaces";
    const TCPIP6_INTERFACES: &str =
        "SYSTEM\\CurrentControlSet\\Services\\Tcpip6\\Parameters\\Interfaces";

    /// 有 IP 的網卡介面機碼路徑（略過沒有位址的虛擬介面）。
    fn active_interfaces(base: &str) -> Vec<String> {
        let hklm = winreg::RegKey::predef(winreg::enums::HKEY_LOCAL_MACHINE);
        let Ok(interfaces) = hklm.open_subkey(base) else {
            return Vec::new();
        };
        let mut out = Vec::new();
        for name in interfaces.enum_keys().flatten() {
            let Ok(key) = interfaces.open_subkey(&name) else {
                continue;
            };
            let has_ip = ["DhcpIPAddress", "IPAddress"].iter().any(|value_name| {
                key.get_value::<String, _>(value_name)
                    .map(|v| !v.trim().is_empty() && v.trim() != "0.0.0.0")
                    .unwrap_or(false)
                    || key
                        .get_value::<Vec<String>, _>(value_name)
                        .map(|v| {
                            v.iter()
                                .any(|s| !s.trim().is_empty() && s.trim() != "0.0.0.0")
                        })
                        .unwrap_or(false)
            });
            if has_ip {
                out.push(format!("{base}\\{name}"));
            }
        }
        out
    }

    pub fn current_dns() -> Option<String> {
        let hklm = winreg::RegKey::predef(winreg::enums::HKEY_LOCAL_MACHINE);
        for path in active_interfaces(TCPIP_INTERFACES) {
            if let Ok(key) = hklm.open_subkey(&path)
                && let Ok(value) = key.get_value::<String, _>("NameServer")
                && !value.trim().is_empty()
            {
                return Some(value.trim().to_string());
            }
        }
        None
    }

    pub fn set_dns(preset: Option<&DnsPreset>) -> Result<String, String> {
        let hklm = winreg::RegKey::predef(winreg::enums::HKEY_LOCAL_MACHINE);
        let mut changed = 0usize;
        for (base, servers) in [
            (
                TCPIP_INTERFACES,
                preset.map(|p| format!("{},{}", p.primary, p.secondary)),
            ),
            (
                TCPIP6_INTERFACES,
                preset.map(|p| format!("{},{}", p.primary6, p.secondary6)),
            ),
        ] {
            for path in active_interfaces(base) {
                let (key, _) = hklm
                    .create_subkey(&path)
                    .map_err(|e| format!("開啟網卡機碼失敗（需管理員權限）：{e}"))?;
                match &servers {
                    Some(value) => key
                        .set_value("NameServer", value)
                        .map_err(|e| e.to_string())?,
                    None => {
                        // 自動取得：刪掉 NameServer，回到 DHCP。
                        let _ = key.delete_value("NameServer");
                    }
                }
                changed += 1;
            }
        }
        if changed == 0 {
            return Err("找不到有 IP 的網卡介面".to_string());
        }
        let _ = run_command("ipconfig", &["/flushdns"]);
        Ok(match preset {
            Some(p) => format!(
                "已把 {} 個網卡介面的 DNS 設為 {}（{} / {}），並清除 DNS 快取。",
                changed, p.name, p.primary, p.secondary
            ),
            None => format!("已把 {changed} 個網卡介面的 DNS 改回自動取得（DHCP）。"),
        })
    }

    // -- Windows 選用功能（DISM）---------------------------------------------

    pub fn feature_states() -> HashMap<String, bool> {
        let Ok(output) = crate::process::command("DISM")
            .args(["/Online", "/Get-Features", "/Format:Table"])
            .output()
        else {
            return HashMap::new();
        };
        let all = parse_dism_features(&crate::process::decode_output(&output.stdout));
        let mut out = HashMap::new();
        for feature in super::WINDOWS_FEATURES {
            let states: Vec<Option<bool>> = feature
                .dism_names
                .iter()
                .map(|name| all.get(*name).copied())
                .collect();
            if states.iter().all(|s| s.is_some()) {
                out.insert(
                    feature.id.to_string(),
                    states.iter().all(|s| *s == Some(true)),
                );
            }
        }
        out
    }

    pub fn set_feature(feature: &WindowsFeature, enable: bool) -> Result<String, String> {
        for name in feature.dism_names {
            let mut args = vec!["/Online"];
            if enable {
                args.push("/Enable-Feature");
            } else {
                args.push("/Disable-Feature");
            }
            let feature_arg = format!("/FeatureName:{name}");
            args.push(&feature_arg);
            args.push("/All");
            args.push("/NoRestart");
            run_command("DISM", &args)?;
        }
        Ok(format!(
            "已{}「{}」（部分功能需重新開機才生效）。",
            if enable { "啟用" } else { "停用" },
            feature.name
        ))
    }

    // -- OneDrive 移除 --------------------------------------------------------

    pub fn remove_onedrive() -> Result<String, String> {
        // 先結束 OneDrive 程序（沒在跑也沒關係）。
        let _ = crate::process::command("taskkill")
            .args(["/f", "/im", "OneDrive.exe"])
            .output();
        let system_root = std::env::var("SystemRoot").unwrap_or_else(|_| "C:\\Windows".into());
        let candidates = [
            format!("{system_root}\\SysWOW64\\OneDriveSetup.exe"),
            format!("{system_root}\\System32\\OneDriveSetup.exe"),
        ];
        let setup = candidates
            .iter()
            .find(|p| std::path::Path::new(p).exists())
            .ok_or("找不到 OneDriveSetup.exe（可能已移除）")?;
        println!("> {setup} /uninstall");
        let status = crate::process::command(setup)
            .arg("/uninstall")
            .status()
            .map_err(|e| format!("執行 OneDrive 解除安裝失敗：{e}"))?;
        if status.success() {
            Ok(
                "已移除 OneDrive。你的檔案還在使用者資料夾的 OneDrive 目錄裡；\
                要裝回來可執行 winget install Microsoft.OneDrive。"
                    .to_string(),
            )
        } else {
            Err(format!("OneDrive 解除安裝失敗（exit {status}）"))
        }
    }

    // -- 修復工具 --------------------------------------------------------------

    pub fn run_repair(id: &str) -> Result<String, String> {
        match id {
            "repair-dism" => {
                run_command("DISM", &["/Online", "/Cleanup-Image", "/RestoreHealth"])?;
                Ok("DISM 系統映像修復完成。".to_string())
            }
            "repair-sfc" => {
                run_command("sfc", &["/scannow"])?;
                Ok("SFC 系統檔案檢查完成。".to_string())
            }
            "repair-network" => {
                run_command("netsh", &["winsock", "reset"])?;
                run_command("netsh", &["int", "ip", "reset"])?;
                let _ = run_command("ipconfig", &["/release"]);
                let _ = run_command("ipconfig", &["/renew"]);
                let _ = run_command("ipconfig", &["/flushdns"]);
                Ok("網路重設完成，請重新開機讓設定完全生效。".to_string())
            }
            "repair-windows-update" => {
                for service in ["wuauserv", "bits", "cryptsvc"] {
                    let _ = run_command("net", &["stop", service]);
                }
                let system_root =
                    std::env::var("SystemRoot").unwrap_or_else(|_| "C:\\Windows".into());
                let mut rename_error = None;
                for dir in [
                    format!("{system_root}\\SoftwareDistribution"),
                    format!("{system_root}\\System32\\catroot2"),
                ] {
                    let backup = format!("{dir}.old");
                    if std::path::Path::new(&dir).exists() {
                        // 舊備份還在就先刪掉，避免改名失敗。
                        let _ = std::fs::remove_dir_all(&backup);
                        match std::fs::rename(&dir, &backup) {
                            Ok(()) => println!("已把 {dir} 改名為 {backup}"),
                            Err(e) => {
                                rename_error = Some(format!("改名 {dir} 失敗：{e}"));
                                break;
                            }
                        }
                    }
                }
                // 不管改名成不成功，都要把剛才停掉的服務開回來，不然 Windows Update 會一直壞著。
                for service in ["cryptsvc", "bits", "wuauserv"] {
                    let _ = run_command("net", &["start", service]);
                }
                if let Some(e) = rename_error {
                    return Err(format!("{e}（服務已重新啟動，可以重開機後再試一次）"));
                }
                Ok("Windows Update 重設完成（舊快取已改名備份為 .old）。".to_string())
            }
            _ => Err(format!("找不到修復工具：{id}")),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_dism_features_reads_table() {
        let text = "\
Feature Name | State
------------ | -----
NetFx3 | Enabled
TelnetClient | Disabled
Microsoft-Hyper-V-All | 已啟用
TFTP | 已停用
";
        let states = parse_dism_features(text);
        assert_eq!(states.get("NetFx3"), Some(&true));
        assert_eq!(states.get("TelnetClient"), Some(&false));
        assert_eq!(states.get("Microsoft-Hyper-V-All"), Some(&true));
        assert_eq!(states.get("TFTP"), Some(&false));
    }

    #[test]
    fn parse_dism_features_payload_removed_is_disabled() {
        let text = "\
Feature Name | State
------------ | -----
SMB1Protocol | Disabled with Payload Removed
NetFx3 | Enable Pending
";
        let states = parse_dism_features(text);
        assert_eq!(states.get("SMB1Protocol"), Some(&false));
        assert_eq!(states.get("NetFx3"), Some(&true));
    }

    #[test]
    fn tool_tables_are_consistent() {
        assert_eq!(DNS_PRESETS.len(), 6);
        assert_eq!(WINDOWS_FEATURES.len(), 10);
        assert_eq!(REPAIR_TOOLS.len(), 4);
        for preset in DNS_PRESETS {
            assert!(dns_preset_by_id(preset.id).is_some());
        }
        for feature in WINDOWS_FEATURES {
            assert!(!feature.dism_names.is_empty());
            assert!(windows_feature_by_id(feature.id).is_some());
        }
    }
}
