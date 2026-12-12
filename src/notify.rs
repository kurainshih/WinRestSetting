//! 系統匣氣球通知（低電量提醒用）。
//!
//! tray-icon crate 沒有公開它註冊圖示用的 uID，所以這裡自己建一個
//! message-only 隱藏視窗，用獨立的圖示 id 跳氣球通知，10 秒後移除圖示。
//! 非 Windows 平台是 no-op。

/// 跳一個氣球通知（非阻塞，背景執行緒處理圖示的加入與移除）。
/// 只在 Windows 匣執行緒呼叫。
#[allow(dead_code)]
pub fn show_balloon(title: &str, text: &str) {
    #[cfg(windows)]
    {
        let title = title.to_string();
        let text = text.to_string();
        std::thread::spawn(move || windows_impl::show_balloon(&title, &text));
    }
    #[cfg(not(windows))]
    {
        let _ = (title, text);
    }
}

#[cfg(windows)]
mod windows_impl {
    use std::time::Duration;
    use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
    use windows::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows::Win32::UI::Shell::{
        NIF_INFO, NIF_STATE, NIIF_INFO, NIM_ADD, NIM_DELETE, NIS_HIDDEN, NOTIFYICONDATAW,
        Shell_NotifyIconW,
    };
    use windows::Win32::UI::WindowsAndMessaging::{
        CreateWindowExW, DefWindowProcW, DestroyWindow, HWND_MESSAGE, RegisterClassW,
        WINDOW_EX_STYLE, WINDOW_STYLE, WNDCLASSW,
    };
    use windows::core::{PCWSTR, w};

    pub fn show_balloon(title: &str, text: &str) {
        unsafe {
            let Ok(instance) = GetModuleHandleW(None) else {
                return;
            };
            let class_name = w!("WinRestSettingNotify");
            let class = WNDCLASSW {
                lpfnWndProc: Some(wnd_proc),
                hInstance: instance.into(),
                lpszClassName: class_name,
                ..Default::default()
            };
            // 類別可能已註冊（第二次通知），RegisterClassW 失敗沒關係。
            let _ = RegisterClassW(&class);
            let Ok(hwnd) = CreateWindowExW(
                WINDOW_EX_STYLE(0),
                class_name,
                PCWSTR::null(),
                WINDOW_STYLE(0),
                0,
                0,
                0,
                0,
                Some(HWND_MESSAGE),
                None,
                Some(instance.into()),
                None,
            ) else {
                return;
            };
            let mut nid = NOTIFYICONDATAW {
                cbSize: size_of::<NOTIFYICONDATAW>() as u32,
                hWnd: hwnd,
                uID: 1,
                uFlags: NIF_INFO | NIF_STATE,
                dwState: NIS_HIDDEN,
                dwStateMask: NIS_HIDDEN,
                dwInfoFlags: NIIF_INFO,
                ..Default::default()
            };
            fill_wide(&mut nid.szInfoTitle, title);
            fill_wide(&mut nid.szInfo, text);
            if Shell_NotifyIconW(NIM_ADD, &nid).as_bool() {
                // 氣球顯示期間圖示保持註冊，之後移除。
                std::thread::sleep(Duration::from_secs(10));
                let _ = Shell_NotifyIconW(NIM_DELETE, &nid);
            }
            let _ = DestroyWindow(hwnd);
        }
    }

    /// 隱藏視窗的訊息處理：全部交給預設處理（只為了讓氣球通知有宿主視窗）。
    unsafe extern "system" fn wnd_proc(
        hwnd: HWND,
        msg: u32,
        wparam: WPARAM,
        lparam: LPARAM,
    ) -> LRESULT {
        unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
    }

    fn fill_wide(buffer: &mut [u16], text: &str) {
        let units: Vec<u16> = text.encode_utf16().collect();
        let len = units.len().min(buffer.len() - 1);
        buffer[..len].copy_from_slice(&units[..len]);
        buffer[len] = 0;
    }
}
