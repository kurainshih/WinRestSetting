//! 提權 helper（v0.5，開發列表 D5）。
//!
//! 主程式維持一般權限；需要管理員權限的操作（HKLM 登錄、服務、
//! 排程工作、電源計畫）另外以 UAC 提權重啟自己執行，做完就結束。
//! 提權執行時用命令列參數（`--optimize-apply` 等）指定要做的事，
//! main.rs 會在 GPUI 啟動前先處理這些參數。
//!
//! v0.10：改用 `ShellExecuteExW` 拿到提權程序的 handle，在背景執行緒等它結束，
//! 再把結束代碼交給呼叫端（主視窗會自動重新整理，不用再手動按「重新整理」）；
//! 參數也照 Windows 命令列規則加引號，含空白的參數不會被拆開。

/// 目前進程是否已有管理員權限。
#[cfg(windows)]
pub fn is_admin() -> bool {
    unsafe { windows::Win32::UI::Shell::IsUserAnAdmin().as_bool() }
}

#[cfg(not(windows))]
pub fn is_admin() -> bool {
    false
}

/// 依 `CommandLineToArgvW` 的規則替一個參數加引號（有空白、tab、引號或空字串才加）。
#[cfg_attr(not(windows), allow(dead_code))]
fn quote_arg(arg: &str) -> String {
    if !arg.is_empty() && !arg.contains([' ', '\t', '\n', '\u{b}', '"']) {
        return arg.to_string();
    }
    let mut out = String::with_capacity(arg.len() + 2);
    out.push('"');
    let mut backslashes = 0usize;
    for c in arg.chars() {
        match c {
            '\\' => backslashes += 1,
            '"' => {
                // 引號前的反斜線要加倍，引號本身再跳脫。
                out.extend(std::iter::repeat_n('\\', backslashes * 2 + 1));
                out.push('"');
                backslashes = 0;
            }
            _ => {
                out.extend(std::iter::repeat_n('\\', backslashes));
                out.push(c);
                backslashes = 0;
            }
        }
    }
    // 結尾的反斜線後面接的是我們加的結束引號，也要加倍。
    out.extend(std::iter::repeat_n('\\', backslashes * 2));
    out.push('"');
    out
}

/// 以 UAC 提權重啟自己，帶上 `args`，在背景執行緒等它結束。
///
/// `on_exit` 在背景執行緒被呼叫：`Ok(結束代碼)`，或 `Err(原因)`（例如拒絕了 UAC）。
#[cfg(windows)]
pub fn run_elevated(args: &[&str], on_exit: impl FnOnce(Result<u32, String>) + Send + 'static) {
    let args: Vec<String> = args.iter().map(|a| a.to_string()).collect();
    std::thread::spawn(move || {
        let args: Vec<&str> = args.iter().map(String::as_str).collect();
        on_exit(launch_elevated(&args).map(|process| process.wait()));
    });
}

/// 已經提權啟動的程序；drop 只關 handle，不會結束它。
#[cfg(windows)]
pub struct Elevated(windows::Win32::Foundation::HANDLE);

#[cfg(windows)]
impl Elevated {
    pub fn pid(&self) -> u32 {
        unsafe { windows::Win32::System::Threading::GetProcessId(self.0) }
    }

    pub fn is_running(&self) -> bool {
        use windows::Win32::Foundation::WAIT_TIMEOUT;
        use windows::Win32::System::Threading::WaitForSingleObject;
        unsafe { WaitForSingleObject(self.0, 0) == WAIT_TIMEOUT }
    }

    /// 等它結束，回傳結束代碼。
    fn wait(&self) -> u32 {
        use windows::Win32::System::Threading::{
            GetExitCodeProcess, INFINITE, WaitForSingleObject,
        };
        let mut code = 0u32;
        // 沒拿到 handle（極少見）：當作已啟動，只是不知道何時結束。
        if !self.0.is_invalid() {
            unsafe {
                WaitForSingleObject(self.0, INFINITE);
                let _ = GetExitCodeProcess(self.0, &mut code);
            }
        }
        code
    }
}

#[cfg(windows)]
impl Drop for Elevated {
    fn drop(&mut self) {
        if !self.0.is_invalid() {
            unsafe {
                let _ = windows::Win32::Foundation::CloseHandle(self.0);
            }
        }
    }
}

/// 以 UAC 提權重啟自己，帶上 `args`；會等到使用者回應 UAC 才回傳，請在背景執行緒呼叫。
#[cfg(windows)]
pub fn launch_elevated(args: &[&str]) -> Result<Elevated, String> {
    use windows::Win32::Foundation::ERROR_CANCELLED;
    use windows::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx};
    use windows::Win32::UI::Shell::{
        SEE_MASK_NOASYNC, SEE_MASK_NOCLOSEPROCESS, SHELLEXECUTEINFOW, ShellExecuteExW,
    };
    use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
    use windows::core::{HSTRING, w};

    let params = args
        .iter()
        .map(|a| quote_arg(a))
        .collect::<Vec<_>>()
        .join(" ");
    // ShellExecuteEx 可能交給 Shell 擴充處理，官方建議在 STA 執行緒呼叫。
    unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
    }
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let exe = HSTRING::from(exe.as_os_str());
    let params = HSTRING::from(params);
    let mut info = SHELLEXECUTEINFOW {
        cbSize: std::mem::size_of::<SHELLEXECUTEINFOW>() as u32,
        fMask: SEE_MASK_NOCLOSEPROCESS | SEE_MASK_NOASYNC,
        lpVerb: w!("runas"),
        lpFile: windows::core::PCWSTR(exe.as_ptr()),
        lpParameters: windows::core::PCWSTR(params.as_ptr()),
        nShow: SW_SHOWNORMAL.0,
        ..Default::default()
    };
    if let Err(e) = unsafe { ShellExecuteExW(&mut info) } {
        return Err(if e.code() == ERROR_CANCELLED.to_hresult() {
            "已取消：沒有在 UAC 視窗按「是」。".to_string()
        } else {
            format!("提權失敗：{e}")
        });
    }
    Ok(Elevated(info.hProcess))
}

#[cfg(not(windows))]
pub fn run_elevated(_args: &[&str], on_exit: impl FnOnce(Result<u32, String>) + Send + 'static) {
    on_exit(Err("提權僅支援 Windows".to_string()));
}

#[cfg(test)]
mod tests {
    use super::quote_arg;

    #[test]
    fn quote_arg_follows_windows_rules() {
        assert_eq!(quote_arg("--tool"), "--tool");
        assert_eq!(quote_arg(""), "\"\"");
        assert_eq!(quote_arg("a b"), "\"a b\"");
        assert_eq!(quote_arg("say \"hi\""), "\"say \\\"hi\\\"\"");
        assert_eq!(
            quote_arg("C:\\Program Files\\"),
            "\"C:\\Program Files\\\\\""
        );
        assert_eq!(quote_arg("C:\\no-space\\"), "C:\\no-space\\");
    }
}
