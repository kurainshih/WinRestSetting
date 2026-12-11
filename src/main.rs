//! WinRestSetting v0.1.0
//!
//! 純 Rust 的 Windows 設定工具：
//! - 音量：逐程式音量與主音量，參考 EarTrumpet（Windows Core Audio API）
//! - 螢幕：逐螢幕亮度，參考 Twinkle Tray（DDC/CI, VCP 0x10）
//! - UI：GPUI 0.3（Zed 的 UI 框架）
//!
//! Windows 上使用真實系統 API；非 Windows 平台使用範例資料，
//! 讓 UI 與專案結構可以在 Linux/macOS 上編譯、檢查。

mod audio;
mod display;
mod settings;
mod ui;

use gpui::{App, Bounds, TitlebarOptions, WindowBounds, WindowOptions, prelude::*, px, size};
use gpui_platform::application;

fn main() {
    let app = ui::WinRestApp::new();
    application().run(|cx: &mut App| {
        let bounds = Bounds::centered(None, size(px(760.), px(600.)), cx);
        cx.open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                titlebar: Some(TitlebarOptions {
                    title: Some("WinRestSetting".into()),
                    appears_transparent: false,
                    traffic_light_position: None,
                }),
                ..Default::default()
            },
            |_, cx| cx.new(move |_| app),
        )
        .detach_and_log_err(cx);
        cx.activate(true);
    });
}
