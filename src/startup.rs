//! 開機啟動：寫入 HKCU 的 Run 登錄機碼。
//!
//! 機碼：`HKEY_CURRENT_USER\Software\Microsoft\Windows\CurrentVersion\Run`，
//! 值名稱 `WinRestSetting`，值是目前執行檔的完整路徑。
//! 登出／重開機後 Windows 會自動執行這個路徑的程式。
//!
//! 注意：路徑是啟用當下的執行檔位置，自己搬移或改名執行檔後要重新啟用一次
//! （「關於」頁的直接更新會自己改好）。

#[cfg(windows)]
use winreg::RegKey;
#[cfg(windows)]
use winreg::enums::{HKEY_CURRENT_USER, KEY_QUERY_VALUE, KEY_SET_VALUE};

#[cfg(windows)]
const RUN_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
#[cfg(windows)]
const VALUE_NAME: &str = "WinRestSetting";

#[cfg(windows)]
fn current_exe_string() -> Option<String> {
    std::env::current_exe()
        .ok()
        .and_then(|p| p.to_str().map(|s| s.to_string()))
}

/// 是否已啟用開機啟動（登錄值存在，且指向目前的執行檔）。
pub fn is_enabled() -> bool {
    #[cfg(windows)]
    {
        let Some(exe) = current_exe_string() else {
            return false;
        };
        let Ok(run) = RegKey::predef(HKEY_CURRENT_USER).open_subkey(RUN_KEY) else {
            return false;
        };
        match run.get_value::<String, _>(VALUE_NAME) {
            // 舊版寫的是沒加引號的路徑，新版有加引號：兩種都算。
            Ok(value) => value.trim().trim_matches('"').eq_ignore_ascii_case(&exe),
            Err(_) => false,
        }
    }
    #[cfg(not(windows))]
    {
        false
    }
}

/// 執行檔從 `old` 換成現在這個位置（直接更新後檔名變了）：開機啟動有開就跟著改。
pub fn follow_rename(old: &std::path::Path) -> Result<(), String> {
    #[cfg(windows)]
    if let Ok(run) = RegKey::predef(HKEY_CURRENT_USER).open_subkey(RUN_KEY)
        && let Ok(value) = run.get_value::<String, _>(VALUE_NAME)
        && old
            .to_str()
            .is_some_and(|old| value.trim().trim_matches('"').eq_ignore_ascii_case(old))
    {
        return set_enabled(true);
    }
    let _ = old;
    Ok(())
}

/// 啟用或停用開機啟動。失敗時回傳原因字串。
pub fn set_enabled(enabled: bool) -> Result<(), String> {
    #[cfg(windows)]
    {
        let run = RegKey::predef(HKEY_CURRENT_USER)
            .open_subkey_with_flags(RUN_KEY, KEY_QUERY_VALUE | KEY_SET_VALUE)
            .map_err(|e| format!("開啟 Run 登錄機碼失敗：{e}"))?;
        if enabled {
            let exe = current_exe_string().ok_or_else(|| "取不到執行檔路徑".to_string())?;
            // 路徑加引號：執行檔放在有空白的資料夾（例如「C:\Program Files\…」或使用者名稱
            // 有空白）時，沒加引號的 Run 值可能啟動失敗，或被同名的其他程式搶先執行。
            run.set_value(VALUE_NAME, &format!("\"{exe}\""))
                .map_err(|e| format!("寫入 Run 登錄值失敗：{e}"))?;
        } else {
            // 值不存在也算停用成功。
            match run.delete_value(VALUE_NAME) {
                Ok(()) => {}
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                Err(e) => return Err(format!("刪除 Run 登錄值失敗：{e}")),
            }
        }
        Ok(())
    }
    #[cfg(not(windows))]
    {
        let _ = enabled;
        Err("開機啟動僅支援 Windows".to_string())
    }
}
