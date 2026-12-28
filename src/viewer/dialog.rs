//! 選圖片、選資料夾的系統對話框。
//!
//! Windows 直接用 `IFileOpenDialog`：GPUI 內建的 `prompt_for_paths` 不能只列出圖片。

use std::path::PathBuf;

use gpui::{App, Window};

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Pick {
    File,
    Folder,
}

/// 打開對話框；使用者取消就不會收到東西。
#[cfg(windows)]
pub fn pick(what: Pick, window: &Window, _cx: &App) -> async_channel::Receiver<PathBuf> {
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};

    let owner = match HasWindowHandle::window_handle(window).map(|handle| handle.as_raw()) {
        Ok(RawWindowHandle::Win32(handle)) => handle.hwnd.get(),
        _ => 0,
    };
    let (tx, rx) = async_channel::bounded(1);
    // 對話框自己跑訊息迴圈，放在另一條執行緒，看圖視窗才能照常重畫。
    std::thread::spawn(move || match show(what, owner) {
        Ok(path) => {
            let _ = tx.send_blocking(path);
        }
        Err(e) => eprintln!("選擇檔案：{e}"),
    });
    rx
}

#[cfg(windows)]
fn show(what: Pick, owner: isize) -> windows::core::Result<PathBuf> {
    use std::ffi::OsString;
    use std::os::windows::ffi::OsStringExt;
    use windows::Win32::Foundation::HWND;
    use windows::Win32::System::Com::{
        CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, COINIT_DISABLE_OLE1DDE, CoCreateInstance,
        CoInitializeEx, CoTaskMemFree, CoUninitialize,
    };
    use windows::Win32::UI::Shell::Common::COMDLG_FILTERSPEC;
    use windows::Win32::UI::Shell::{
        FOS_FORCEFILESYSTEM, FOS_PICKFOLDERS, FileOpenDialog, IFileOpenDialog, SIGDN_FILESYSPATH,
    };
    use windows::core::{HSTRING, PCWSTR, w};

    let patterns: Vec<String> = super::scanner::EXTENSIONS
        .iter()
        .map(|ext| format!("*.{ext}"))
        .collect();
    let patterns = HSTRING::from(patterns.join(";"));
    unsafe {
        CoInitializeEx(None, COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE).ok()?;
        let result = (|| {
            let dialog: IFileOpenDialog =
                CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER)?;
            let options = dialog.GetOptions()? | FOS_FORCEFILESYSTEM;
            if what == Pick::Folder {
                dialog.SetOptions(options | FOS_PICKFOLDERS)?;
                dialog.SetTitle(w!("開啟資料夾"))?;
            } else {
                dialog.SetOptions(options)?;
                dialog.SetTitle(w!("開啟圖片"))?;
                dialog.SetFileTypes(&[
                    COMDLG_FILTERSPEC {
                        pszName: w!("圖片"),
                        pszSpec: PCWSTR(patterns.as_ptr()),
                    },
                    COMDLG_FILTERSPEC {
                        pszName: w!("所有檔案"),
                        pszSpec: w!("*.*"),
                    },
                ])?;
            }
            dialog.Show(Some(HWND(owner as *mut _)))?;
            let name = dialog.GetResult()?.GetDisplayName(SIGDN_FILESYSPATH)?;
            let path = PathBuf::from(OsString::from_wide(name.as_wide()));
            CoTaskMemFree(Some(name.0 as *const _));
            Ok(path)
        })();
        CoUninitialize();
        result
    }
}

/// 其他平台（開發預覽）用 GPUI 內建的對話框。
#[cfg(not(windows))]
pub fn pick(what: Pick, _window: &Window, cx: &App) -> async_channel::Receiver<PathBuf> {
    let (tx, rx) = async_channel::bounded(1);
    let answer = cx.prompt_for_paths(gpui::PathPromptOptions {
        files: what == Pick::File,
        directories: what == Pick::Folder,
        multiple: false,
        prompt: None,
    });
    cx.background_executor()
        .spawn(async move {
            if let Ok(Ok(Some(paths))) = answer.await
                && let Some(path) = paths.into_iter().next()
            {
                let _ = tx.send(path).await;
            }
        })
        .detach();
    rx
}
