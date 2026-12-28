//! 把看圖功能加到 Windows 的「開啟檔案」（Open with）清單。
//!
//! 只寫目前使用者的登錄（HKCU），而且使用者在「看圖」頁打開開關才寫。這裡只是登記
//! 「WinRestSetting 會開這些檔案」，不會動到目前的預設程式；Windows 10／11 的預設程式只能由
//! 使用者自己在 Windows 設定裡選。
//!
//! 寫入的位置（關掉開關時全部移除）：
//! - `Software\Classes\WinRestSetting.Image`：名稱、圖示、開啟指令
//! - `Software\Classes\.<副檔名>\OpenWithProgids` 裡的 `WinRestSetting.Image` 值
//! - `Software\WinRestSetting\Capabilities` 與 `Software\RegisteredApplications` 裡的
//!   `WinRestSetting` 值：讓 Windows 的「預設應用程式」頁找得到

#[cfg(windows)]
use winreg::{
    RegKey,
    enums::{HKEY_CURRENT_USER, KEY_SET_VALUE, REG_NONE},
};

/// 可以選「開啟檔案」的副檔名：`scanner::EXTENSIONS` 裡一般人會點兩下的圖片。
#[cfg_attr(not(windows), allow(dead_code))]
const EXTENSIONS: [&str; 13] = [
    "jpg", "jpeg", "jfif", "png", "gif", "webp", "bmp", "tif", "tiff", "ico", "svg", "tga", "qoi",
];

#[cfg(windows)]
const PROG_ID: &str = "WinRestSetting.Image";
#[cfg(windows)]
const CLASSES: &str = r"Software\Classes";
#[cfg(windows)]
const APP_KEY: &str = r"Software\WinRestSetting";
#[cfg(windows)]
const CAPABILITIES: &str = r"Software\WinRestSetting\Capabilities";
#[cfg(windows)]
const REGISTERED: &str = r"Software\RegisteredApplications";
#[cfg(windows)]
const APP_NAME: &str = "WinRestSetting";

/// 登錄裡的開啟指令；沒登記過就是 None。
#[cfg(windows)]
fn registered_command() -> Option<String> {
    RegKey::predef(HKEY_CURRENT_USER)
        .open_subkey(format!(r"{CLASSES}\{PROG_ID}\shell\open\command"))
        .ok()?
        .get_value("")
        .ok()
}

#[cfg(windows)]
fn command_line() -> Result<String, String> {
    let exe = std::env::current_exe().map_err(|e| format!("取不到執行檔路徑：{e}"))?;
    Ok(format!("\"{}\" {} \"%1\"", exe.display(), super::ARG))
}

pub fn is_enabled() -> bool {
    #[cfg(windows)]
    {
        registered_command().is_some()
    }
    #[cfg(not(windows))]
    {
        false
    }
}

/// 登記或移除。
pub fn set_enabled(enabled: bool) -> Result<(), String> {
    #[cfg(windows)]
    {
        let result = if enabled {
            register(&command_line()?)
        } else {
            unregister()
        };
        notify_shell();
        result.map_err(|e| format!("寫入登錄失敗：{e}"))
    }
    #[cfg(not(windows))]
    {
        let _ = enabled;
        Err("「開啟檔案」清單僅支援 Windows".to_string())
    }
}

/// 換了新版的 exe（檔名或位置不同）之後，把登記的路徑改成現在這個。沒登記過就不動。
pub fn refresh_path() {
    #[cfg(windows)]
    if let (Some(old), Ok(new)) = (registered_command(), command_line())
        && !old.eq_ignore_ascii_case(&new)
        && let Err(e) = register(&new)
    {
        eprintln!("更新「開啟檔案」清單的路徑失敗：{e}");
    }
}

/// 打開 Windows 設定裡 WinRestSetting 的「預設應用程式」頁（Windows 10 會停在清單）。
pub fn open_default_apps() {
    crate::tray::open_uri("ms-settings:defaultapps?registeredAppUser=WinRestSetting");
}

#[cfg(windows)]
fn register(command: &str) -> std::io::Result<()> {
    let hkcu = RegKey::predef(HKEY_CURRENT_USER);
    let set_default = |path: String, value: &str| -> std::io::Result<()> {
        hkcu.create_subkey(path)?.0.set_value("", &value)
    };
    let class = format!(r"{CLASSES}\{PROG_ID}");
    // 開啟指令最後寫：`is_enabled` 看的是它，中途失敗就還是「關閉」。
    set_default(class.clone(), "圖片")?;
    // Windows 內建的「圖片」圖示。
    let windows = std::env::var("SystemRoot").unwrap_or_else(|_| r"C:\Windows".to_string());
    set_default(
        format!(r"{class}\DefaultIcon"),
        &format!(r"{windows}\System32\imageres.dll,-72"),
    )?;
    let (app, _) = hkcu.create_subkey(format!(r"{class}\Application"))?;
    app.set_value("ApplicationName", &APP_NAME)?;
    let (capabilities, _) = hkcu.create_subkey(CAPABILITIES)?;
    capabilities.set_value("ApplicationName", &APP_NAME)?;
    capabilities.set_value("ApplicationDescription", &"WinRestSetting 的看圖視窗")?;
    let (types, _) = capabilities.create_subkey("FileAssociations")?;
    for ext in EXTENSIONS {
        types.set_value(format!(".{ext}"), &PROG_ID)?;
        let (progids, _) = hkcu.create_subkey(format!(r"{CLASSES}\.{ext}\OpenWithProgids"))?;
        progids.set_raw_value(
            PROG_ID,
            &winreg::RegValue {
                bytes: Vec::new().into(),
                vtype: REG_NONE,
            },
        )?;
    }
    hkcu.create_subkey(REGISTERED)?
        .0
        .set_value(APP_NAME, &CAPABILITIES)?;
    set_default(format!(r"{class}\shell\open\command"), command)
}

#[cfg(windows)]
fn unregister() -> std::io::Result<()> {
    let hkcu = RegKey::predef(HKEY_CURRENT_USER);
    let ignore_missing = |result: std::io::Result<()>| match result {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e),
        _ => Ok(()),
    };
    let delete_value = |path: String, name: &str| {
        ignore_missing(
            hkcu.open_subkey_with_flags(path, KEY_SET_VALUE)
                .and_then(|key| key.delete_value(name)),
        )
    };
    for ext in EXTENSIONS {
        delete_value(format!(r"{CLASSES}\.{ext}\OpenWithProgids"), PROG_ID)?;
    }
    delete_value(REGISTERED.to_string(), APP_NAME)?;
    ignore_missing(hkcu.delete_subkey_all(CAPABILITIES))?;
    // 上一層只有在空的時候才刪得掉，裡面有別的東西就留著。
    let _ = hkcu.delete_subkey(APP_KEY);
    ignore_missing(hkcu.delete_subkey_all(format!(r"{CLASSES}\{PROG_ID}")))
}

/// 通知檔案總管重新讀取，不用登出。
#[cfg(windows)]
fn notify_shell() {
    use windows::Win32::UI::Shell::{SHCNE_ASSOCCHANGED, SHCNF_IDLIST, SHChangeNotify};
    unsafe { SHChangeNotify(SHCNE_ASSOCCHANGED, SHCNF_IDLIST, None, None) };
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_registers_types_the_viewer_opens() {
        for ext in EXTENSIONS {
            assert!(super::super::scanner::EXTENSIONS.contains(&ext), "{ext}");
        }
    }

    /// 真的寫 HKCU 再移除（只有 Windows 會跑）。
    #[cfg(windows)]
    #[test]
    fn registers_and_cleans_up() {
        if is_enabled() {
            return; // 開發機上已經在用，不要動它。
        }
        let hkcu = RegKey::predef(HKEY_CURRENT_USER);
        let progid = || -> std::io::Result<winreg::RegValue> {
            hkcu.open_subkey(format!(r"{CLASSES}\.png\OpenWithProgids"))?
                .get_raw_value(PROG_ID)
        };
        set_enabled(true).unwrap();
        assert!(is_enabled());
        assert!(registered_command().unwrap().ends_with("\" --view \"%1\""));
        assert!(progid().is_ok());
        set_enabled(false).unwrap();
        assert!(!is_enabled());
        assert!(progid().is_err());
        assert!(hkcu.open_subkey(CAPABILITIES).is_err());
        // 沒登記時再關一次也不算錯。
        set_enabled(false).unwrap();
    }
}
