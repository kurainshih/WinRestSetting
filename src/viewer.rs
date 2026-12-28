//! 看圖視窗（v0.17）。
//!
//! 看圖的核心改自 [ViewRS](https://github.com/pandaJS404/ViewRS) v0.2.36，commit
//! `24345f30cb6b6f69355383e67efd048b6b4eba29`（MIT，見 THIRD_PARTY_NOTICES.md）：解碼、縮放平移、
//! 資料夾掃描與排序、EXIF。視窗重寫成跟設定視窗一樣的 Windows 11 樣式。
//!
//! 看圖跑在自己的程序（同一個 exe 加 `--view [圖片或資料夾]`），不受「只能執行一份」限制，
//! 可以同時開好幾個視窗；某張圖讓它當掉也不會影響系統匣、音量、限速等常駐功能。

pub mod associations;
mod cache;
mod decoder;
mod dialog;
mod metadata;
mod scanner;
mod viewport;
mod window;

use std::ffi::OsString;
use std::path::{Path, PathBuf};

use gpui::{
    App, Bounds, Pixels, QuitMode, TitlebarOptions, WindowBounds, WindowOptions, prelude::*, px,
    size,
};

/// 看圖模式的命令列參數。
pub const ARG: &str = "--view";

/// 命令列是不是要看圖：`--view [路徑]`，或直接給一個存在的檔案、資料夾（把圖片拖到 exe 上）。
/// 回傳要打開的路徑；`Some(None)` 是開一個空的看圖視窗。
pub fn requested(args: &[OsString]) -> Option<Option<PathBuf>> {
    let first = args.get(1)?;
    if first == ARG {
        return Some(args.get(2).map(PathBuf::from));
    }
    let path = Path::new(first);
    (!first.to_string_lossy().starts_with("--") && path.exists()).then(|| Some(path.to_path_buf()))
}

/// 從常駐的主程式開一個看圖視窗（另一個程序）。
pub fn launch() -> Result<(), String> {
    let exe = std::env::current_exe().map_err(|e| format!("取不到執行檔路徑：{e}"))?;
    std::process::Command::new(exe)
        .arg(ARG)
        .spawn()
        .map(|_| ())
        .map_err(|e| format!("開啟看圖視窗失敗：{e}"))
}

/// 看圖程序的進入點，視窗關掉才回來。
pub fn run(path: Option<PathBuf>) {
    gpui_platform::application()
        .with_quit_mode(QuitMode::LastWindowClosed)
        .run(move |cx: &mut App| {
            // 小螢幕（例如 1366×768）放不下預設大小，標題列會跑到畫面外面。
            let screen = cx.primary_display().map(|display| display.bounds().size);
            let fit = |wanted: f32, screen: Option<Pixels>| match screen {
                Some(screen) => px(wanted).min(screen * 0.85),
                None => px(wanted),
            };
            let wanted = size(
                fit(1100., screen.map(|s| s.width)),
                fit(760., screen.map(|s| s.height)),
            );
            let bounds = Bounds::centered(None, wanted, cx);
            let task = cx.open_window(
                WindowOptions {
                    window_bounds: Some(WindowBounds::Windowed(bounds)),
                    window_min_size: Some(size(px(480.), px(360.))),
                    titlebar: Some(TitlebarOptions {
                        title: Some(window::TITLE.into()),
                        appears_transparent: false,
                        traffic_light_position: None,
                    }),
                    ..Default::default()
                },
                move |window, cx| cx.new(|cx| window::ViewerWindow::new(path, window, cx)),
            );
            cx.spawn(async move |cx| {
                if let Err(e) = task.await {
                    eprintln!("開啟看圖視窗失敗：{e}");
                    cx.update(|cx| cx.quit());
                }
            })
            .detach();
            cx.activate(true);
        });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn command_line_picks_the_viewer() {
        let args = |list: &[&str]| -> Vec<OsString> {
            std::iter::once("exe")
                .chain(list.iter().copied())
                .map(OsString::from)
                .collect()
        };
        assert_eq!(requested(&args(&[])), None);
        assert_eq!(requested(&args(&["--tool", "dns"])), None);
        assert_eq!(requested(&args(&["no-such-file.png"])), None);
        assert_eq!(requested(&args(&["--view"])), Some(None));
        assert_eq!(
            requested(&args(&["--view", "C:\\圖 片.png"])),
            Some(Some(PathBuf::from("C:\\圖 片.png")))
        );
        assert_eq!(requested(&args(&["src"])), Some(Some(PathBuf::from("src"))));
    }
}
