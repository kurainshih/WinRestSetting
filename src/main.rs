//! WinRestSetting v0.3.0
//!
//! 純 Rust 的 Windows 設定工具：
//! - 音量：逐程式音量與主音量，參考 EarTrumpet（Windows Core Audio API）
//! - 螢幕：逐螢幕亮度，參考 Twinkle Tray（DDC/CI, VCP 0x10；內建螢幕走 WMI）
//! - UI：GPUI 0.3（Zed 的 UI 框架）
//!
//! Windows 上使用真實系統 API；非 Windows 平台使用範例資料，
//! 讓 UI 與專案結構可以在 Linux/macOS 上編譯、檢查。
//!
//! v0.3：系統匣常駐、開機啟動、全域快捷鍵。
//! 關閉主視窗不會結束程式（`QuitMode::Explicit`），程式常駐系統匣，
//! 要離開請用匣選單「離開」。

mod audio;
mod display;
mod normalize;
mod schedule;
mod settings;
mod startup;
mod tray;
mod ui;

use std::sync::{Arc, Mutex, mpsc};
use std::time::Duration;

use gpui::{
    App, Bounds, Entity, QuitMode, TitlebarOptions, WindowBounds, WindowOptions, prelude::*, px,
    size,
};
use gpui_platform::application;
use tray::{TrayCommand, TrayRequest};

type SharedEntity = Arc<Mutex<Option<Entity<ui::WinRestApp>>>>;

fn open_main_window(cx: &mut App, shared: &SharedEntity, tray_tx: mpsc::Sender<TrayRequest>) {
    let bounds = Bounds::centered(None, size(px(760.), px(600.)), cx);
    let shared = shared.clone();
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
        move |_, cx| {
            cx.new(|cx| {
                let app = ui::WinRestApp::new(Some(tray_tx));
                *shared.lock().unwrap() = Some(cx.entity());
                app
            })
        },
    )
    .detach_and_log_err(cx);
}

fn main() {
    application()
        .with_quit_mode(QuitMode::Explicit)
        .run(|cx: &mut App| {
            let tray_handle = tray::start();
            let cmd_rx = tray_handle.commands;
            let req_tx = tray_handle.requests;
            let shared: SharedEntity = Arc::new(Mutex::new(None));

            // 視窗關閉時清除 entity 紀錄，bridge 才知道要重新開窗。
            // Subscription 必須在程式生命週期內一直活著，刻意 forget。
            let shared_for_close = shared.clone();
            cx.on_window_closed(move |_, _| *shared_for_close.lock().unwrap() = None)
                .detach();

            open_main_window(cx, &shared, req_tx.clone());
            cx.activate(true);

            // Bridge：把匣執行緒的命令轉進 GPUI。每 100ms 輪詢一次。
            let shared_for_bridge = shared.clone();
            cx.spawn(async move |cx| {
                loop {
                    while let Ok(cmd) = cmd_rx.try_recv() {
                        match cmd {
                            TrayCommand::Quit => {
                                let _ = req_tx.send(TrayRequest::Shutdown);
                                cx.update(|cx| cx.quit());
                                return;
                            }
                            TrayCommand::ToggleWindow => {
                                if tray::main_window_visible() {
                                    tray::hide_main_window();
                                } else if tray::main_window_exists() {
                                    tray::show_main_window();
                                } else {
                                    let shared = shared_for_bridge.clone();
                                    let req_tx = req_tx.clone();
                                    cx.update(|cx| {
                                        open_main_window(cx, &shared, req_tx);
                                    });
                                }
                            }
                            TrayCommand::ShowWindow => {
                                if tray::main_window_exists() {
                                    tray::show_main_window();
                                } else {
                                    let shared = shared_for_bridge.clone();
                                    let req_tx = req_tx.clone();
                                    cx.update(|cx| {
                                        open_main_window(cx, &shared, req_tx);
                                    });
                                }
                            }
                            TrayCommand::HideWindow => {
                                tray::hide_main_window();
                            }
                            TrayCommand::Refresh => {
                                if let Some(entity) = shared_for_bridge.lock().unwrap().clone() {
                                    cx.update_entity(&entity, |app, cx| {
                                        app.refresh();
                                        cx.notify();
                                    });
                                }
                            }
                            TrayCommand::StartupChanged(enabled) => {
                                if let Some(entity) = shared_for_bridge.lock().unwrap().clone() {
                                    cx.update_entity(&entity, |app, cx| {
                                        app.set_startup_enabled(enabled);
                                        cx.notify();
                                    });
                                }
                            }
                            TrayCommand::Status(message) => {
                                if let Some(entity) = shared_for_bridge.lock().unwrap().clone() {
                                    cx.update_entity(&entity, |app, cx| {
                                        app.set_status(message);
                                        cx.notify();
                                    });
                                }
                            }
                        }
                    }
                    cx.background_executor()
                        .timer(Duration::from_millis(100))
                        .await;
                }
            })
            .detach();
        });
}
