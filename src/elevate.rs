//! 提權 helper（v0.5，開發列表 D5）。
//!
//! 主程式維持一般權限；需要管理員權限的操作（HKLM 登錄、服務、
//! 排程工作、電源計畫）另外以 UAC 提權重啟自己執行，做完就結束。
//! 提權執行時用命令列參數（`--optimize-apply` 等）指定要做的事，
//! main.rs 會在 GPUI 啟動前先處理這些參數。

/// 目前進程是否已有管理員權限。
#[cfg(windows)]
pub fn is_admin() -> bool {
    unsafe { windows::Win32::UI::Shell::IsUserAnAdmin().as_bool() }
}

#[cfg(not(windows))]
pub fn is_admin() -> bool {
    false
}

/// 以 UAC 提權重啟自己，帶上 `args`。成功時回 Ok（新進程在背景執行），
/// 使用者拒絕 UAC 時回 Err。
#[cfg(windows)]
pub fn run_elevated(args: &[&str]) -> Result<(), String> {
    use windows::Win32::UI::Shell::ShellExecuteW;
    use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
    use windows::core::{HSTRING, PCWSTR, w};

    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let exe_str = exe.to_string_lossy().into_owned();
    let params = args.join(" ");
    unsafe {
        let ret = ShellExecuteW(
            None,
            w!("runas"),
            &HSTRING::from(exe_str.as_str()),
            &HSTRING::from(params.as_str()),
            PCWSTR::null(),
            SW_SHOWNORMAL,
        );
        // HINSTANCE <= 32 代表失敗（例如使用者拒絕 UAC 是 1223）。
        let code = ret.0 as usize;
        if code <= 32 {
            return Err(format!(
                "提權失敗（ShellExecuteW 回傳 {code}），可能是拒絕了 UAC"
            ));
        }
    }
    Ok(())
}

#[cfg(not(windows))]
pub fn run_elevated(_args: &[&str]) -> Result<(), String> {
    Err("提權僅支援 Windows".to_string())
}
