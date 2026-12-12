//! WinRestSetting v0.9.0
//!
//! 純 Rust 的 Windows 設定工具：
//! - 音量：逐程式音量與主音量，參考 EarTrumpet（Windows Core Audio API）
//! - 螢幕：逐螢幕亮度，參考 Twinkle Tray（DDC/CI, VCP 0x10；內建螢幕走 WMI）
//! - 最佳化／自訂：參考 optimizerDuck 與 winutil 的設定內容，Rust 重寫（登錄／服務／
//!   排程／電源計畫，一次性套用，預設不啟動）
//! - UI：GPUI 0.3（Zed 的 UI 框架）
//!
//! Windows 上使用真實系統 API；非 Windows 平台使用範例資料，
//! 讓 UI 與專案結構可以在 Linux/macOS 上編譯、檢查。
//!
//! v0.3：系統匣常駐、開機啟動、全域快捷鍵。
//! 關閉主視窗不會結束程式（`QuitMode::Explicit`），程式常駐系統匣，
//! 要離開請用匣選單「離開」。
//!
//! v0.6：最佳化第 2～5 批全做完（自訂 Gaming＋System 16 項、最佳化 Safe 32／Moderate 27／Risky 3；
//! 可設定服務群組拆成 6 項，UI 共 67 項）。
//! v0.7：最佳化第 6～7 批（參考 winutil：Safe 11 項＋Moderate 3 項，最佳化共 81 項）。
//! v0.8：裝置電量監控第 1 階段（藍牙裝置屬性／XInput／HID 通用電量，
//! 低電量氣球通知；參考 BatteryHub 功能構想，clean-room 重寫）。
//! v0.9：工具分頁（系統還原點／DNS 切換／Windows 選用功能／修復工具／
//! OneDrive 移除；參考 winutil 行為，Rust 重寫）。提權工具走
//! `--tool <id> [args]` 命令列模式在主控台視窗執行。
//! 提權操作走命令列模式：`--optimize-apply <id> <on|off>`、
//! `--optimize-choice <id> <index>`、`--optimize-revert <id>`、
//! `--optimize-revert-all`，執行完即結束，不開 UI。

mod audio;
mod battery;
mod display;
mod elevate;
mod normalize;
mod notify;
mod opt_customize;
mod opt_table;
mod optimize;
mod schedule;
mod settings;
mod startup;
mod tools;
mod tray;
mod ui;
mod usbpower;

use std::sync::{Arc, Mutex, mpsc};
use std::time::Duration;

use gpui::{
    App, Bounds, Entity, QuitMode, TitlebarOptions, WindowBounds, WindowOptions, prelude::*, px,
    size,
};
use gpui_platform::application;
use tray::{TrayCommand, TrayRequest};

type SharedEntity = Arc<Mutex<Option<Entity<ui::WinRestApp>>>>;

fn run_optimize_cli(args: &[String]) -> i32 {
    let result = match args[0].as_str() {
        "--optimize-apply" if args.len() >= 3 => {
            let on = args[2] == "on";
            // 自訂項目與最佳化項目共用 id 命名空間：先找自訂，找不到再找最佳化。
            if optimize::item_by_id(&args[1]).is_some() {
                optimize::apply_customize(&args[1], on)
            } else if optimize::optimize_item_by_id(&args[1]).is_some() {
                if on {
                    optimize::apply_optimize(&args[1])
                } else {
                    optimize::apply_optimize_off(&args[1])
                }
            } else {
                Err(format!("找不到項目：{}", args[1]))
            }
        }
        "--optimize-choice" if args.len() >= 3 => {
            let index: usize = args[2].parse().unwrap_or(usize::MAX);
            if optimize::item_by_id(&args[1]).is_some() {
                optimize::apply_choice(&args[1], index)
            } else if optimize::optimize_item_by_id(&args[1]).is_some() {
                optimize::apply_optimize_choice(&args[1], index)
            } else {
                Err(format!("找不到項目：{}", args[1]))
            }
        }
        "--optimize-revert" if args.len() >= 2 => {
            if optimize::item_by_id(&args[1]).is_some() {
                optimize::revert_customize(&args[1])
            } else if optimize::optimize_item_by_id(&args[1]).is_some() {
                optimize::revert_optimize(&args[1])
            } else {
                Err(format!("找不到項目：{}", args[1]))
            }
        }
        "--optimize-revert-all" => match optimize::revert_all_items() {
            Ok(n) => Ok(format!("已還原 {n} 項")),
            Err(e) => Err(e),
        },
        _ => Err("用法：--optimize-apply <id> <on|off> | --optimize-choice <id> <index> | --optimize-revert <id> | --optimize-revert-all".to_string()),
    };
    match result {
        Ok(message) => {
            println!("{message}");
            0
        }
        Err(e) => {
            eprintln!("{e}");
            1
        }
    }
}

fn open_main_window(
    cx: &mut App,
    shared: &SharedEntity,
    tray_tx: mpsc::Sender<TrayRequest>,
    cmd_tx: mpsc::Sender<TrayCommand>,
) {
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
                let app = ui::WinRestApp::new(Some(tray_tx), Some(cmd_tx));
                *shared.lock().unwrap() = Some(cx.entity());
                app
            })
        },
    )
    .detach_and_log_err(cx);
}

fn main() {
    // 提權 helper 模式：執行指定的最佳化操作後即結束，不開 UI。
    let args: Vec<String> = std::env::args().collect();
    if args.len() >= 2 && args[1].starts_with("--optimize-") {
        std::process::exit(run_optimize_cli(&args[1..]));
    }
    // 提權 helper 模式：執行指定的工具後即結束，不開 UI（進度印在主控台）。
    if args.len() >= 3 && args[1] == "--tool" {
        let tool_args: Vec<&str> = args[3..].iter().map(String::as_str).collect();
        match tools::run_tool(&args[2], &tool_args) {
            Ok(message) => {
                println!("{message}");
                println!("（5 秒後自動關閉）");
                std::thread::sleep(Duration::from_secs(5));
                std::process::exit(0);
            }
            Err(e) => {
                eprintln!("{e}");
                println!("（5 秒後自動關閉）");
                std::thread::sleep(Duration::from_secs(5));
                std::process::exit(1);
            }
        }
    }

    application()
        .with_quit_mode(QuitMode::Explicit)
        .run(|cx: &mut App| {
            let tray_handle = tray::start();
            let cmd_rx = tray_handle.commands;
            let cmd_tx = tray_handle.commands_tx;
            let req_tx = tray_handle.requests;
            let shared: SharedEntity = Arc::new(Mutex::new(None));

            // 視窗關閉時清除 entity 紀錄，bridge 才知道要重新開窗。
            // Subscription 必須在程式生命週期內一直活著，刻意 forget。
            let shared_for_close = shared.clone();
            cx.on_window_closed(move |_, _| *shared_for_close.lock().unwrap() = None)
                .detach();

            open_main_window(cx, &shared, req_tx.clone(), cmd_tx.clone());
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
                                    let cmd_tx = cmd_tx.clone();
                                    cx.update(|cx| {
                                        open_main_window(cx, &shared, req_tx, cmd_tx);
                                    });
                                }
                            }
                            TrayCommand::ShowWindow => {
                                if tray::main_window_exists() {
                                    tray::show_main_window();
                                } else {
                                    let shared = shared_for_bridge.clone();
                                    let req_tx = req_tx.clone();
                                    let cmd_tx = cmd_tx.clone();
                                    cx.update(|cx| {
                                        open_main_window(cx, &shared, req_tx, cmd_tx);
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
                            TrayCommand::FeatureStates(states) => {
                                if let Some(entity) = shared_for_bridge.lock().unwrap().clone() {
                                    cx.update_entity(&entity, |app, cx| {
                                        app.set_feature_states(states);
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
