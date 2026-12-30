//! WinRestSetting v0.17.0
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
//! v0.10：介面改成 EarTrumpet 的樣子：只常駐系統匣，喇叭圖示點一下跳出音量面板、
//! 太陽圖示點一下跳出亮度面板（`flyout.rs`）；主視窗改由匣選單「設定…」開啟。
//! 正式版改成 Windows GUI 子系統，不再跳出黑色命令列視窗。
//! v0.11：音量面板切換輸出／輸入裝置。
//! v0.12：螢幕面板顯示螢幕名稱（EDID）、多螢幕顯示方式切換（Win+P 四種）、「更多顯示設定」。
//! v0.14：設定視窗改成 Windows 11「設定」App 的版面（左側導覽、卡片清單，`fluent.rs`）。
//! v0.15：喇叭、太陽按鈕接在工作列網速旁邊；網路面板看各軟體流量、限速、斷網（`netcontrol.rs`）。
//! v0.16：設定視窗的「網路」頁（`ui/network.rs`），跟網路面板共用 `traffic.rs`。
//! v0.17：看圖視窗（`viewer.rs`，核心改自 ViewRS），`--view [路徑]` 在自己的程序裡跑。
//! v0.18：「關於」頁檢查新版並直接更新（`update.rs`、`ui/about.rs`）。

// 正式版是 GUI 程式，不要多一個黑色命令列視窗；debug 版保留主控台方便看 log。
#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

mod audio;
mod battery;
mod com;
mod display;
mod elevate;
mod fluent;
mod flyout;
mod http;
mod icons;
mod netcontrol;
mod netspeed;
mod normalize;
mod notify;
mod opt_customize;
mod opt_table;
mod optimize;
mod process;
mod schedule;
mod settings;
mod startup;
mod taskbar_layout;
mod taskbar_speed;
mod theme;
mod tools;
mod traffic;
mod tray;
mod ui;
mod update;
mod usbpower;
mod viewer;

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::mpsc;
use std::time::Duration;

use gpui::{
    App, AsyncApp, Bounds, Entity, QuitMode, TitlebarOptions, WindowBounds, WindowId,
    WindowOptions, prelude::*, px, size,
};
use gpui_platform::application;
use tray::{TrayCommand, TrayRequest};

/// 主視窗狀態；只在 GPUI 主執行緒使用。
#[derive(Default)]
struct MainState {
    /// 開著的主視窗（id＋root view entity），關閉後為 None。
    window: Option<(WindowId, Entity<ui::WinRestApp>)>,
    /// 正在開窗（`open_window` 是非同步的）。
    opening: bool,
}

type MainWindow = Rc<RefCell<MainState>>;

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

/// 主視窗：設定、最佳化、裝置電量、工具等（音量／亮度日常調整走匣圖示的面板）。
/// 已存在就顯示並移到前景，不存在就重新開啟。`page` 有指定時切到那一頁。
fn show_main_window(
    cx: &mut App,
    main: &MainWindow,
    page: Option<ui::Tab>,
    tray_tx: mpsc::Sender<TrayRequest>,
    cmd_tx: mpsc::Sender<TrayCommand>,
) {
    let open = main.borrow().window.as_ref().map(|(_, app)| app.clone());
    if let (Some(page), Some(app)) = (page, open) {
        app.update(cx, |app, cx| app.select_tab(page, cx));
    }
    if tray::main_window_exists() {
        tray::show_main_window();
        return;
    }
    {
        let mut state = main.borrow_mut();
        if state.opening || state.window.is_some() {
            // 正在開（GPUI 開窗是非同步的），或 Windows 以外的平台找不到 HWND：不要重複開。
            return;
        }
        state.opening = true;
    }
    let bounds = Bounds::centered(None, size(px(1000.), px(700.)), cx);
    let main_for_build = main.clone();
    let main_for_result = main.clone();
    let task = cx.open_window(
        WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(bounds)),
            titlebar: Some(TitlebarOptions {
                title: Some("WinRestSetting".into()),
                appears_transparent: false,
                traffic_light_position: None,
            }),
            ..Default::default()
        },
        move |window, cx| {
            let window_id = window.window_handle().window_id();
            cx.new(|cx| {
                let mut app = ui::WinRestApp::new(Some(tray_tx), Some(cmd_tx));
                if let Some(page) = page {
                    app.select_tab(page, cx);
                }
                main_for_build.borrow_mut().window = Some((window_id, cx.entity()));
                app
            })
        },
    );
    cx.spawn(async move |_| {
        let result = task.await;
        main_for_result.borrow_mut().opening = false;
        if let Err(e) = result {
            eprintln!("開啟主視窗失敗：{e}");
        }
    })
    .detach();
}

/// 主視窗的 entity（bridge 用來轉送重新整理／狀態訊息）；關閉後為 None。
fn with_main(cx: &mut AsyncApp, main: &MainWindow, f: impl FnOnce(&mut ui::WinRestApp)) {
    let entity = main
        .borrow()
        .window
        .as_ref()
        .map(|(_, entity)| entity.clone());
    if let Some(entity) = entity {
        cx.update_entity(&entity, |app, cx| {
            f(app);
            cx.notify();
        });
    }
}

/// 用具名 mutex 確認只有一份 GUI 在跑；已經有一份時跳訊息告訴使用者圖示在哪裡，回傳 false。
/// （提權 helper 的 `--optimize-*`／`--tool` 模式在這之前就處理掉了，不受影響。）
#[cfg(windows)]
fn acquire_single_instance() -> bool {
    use windows::Win32::Foundation::{ERROR_ALREADY_EXISTS, GetLastError};
    use windows::Win32::System::Threading::CreateMutexW;
    use windows::Win32::UI::WindowsAndMessaging::{MB_ICONINFORMATION, MB_OK, MessageBoxW};
    use windows::core::w;

    unsafe {
        // handle 刻意不關：程式結束時系統會自動釋放。
        let handle = CreateMutexW(None, false, w!("Local\\WinRestSetting.SingleInstance"));
        if handle.is_ok() && GetLastError() == ERROR_ALREADY_EXISTS {
            MessageBoxW(
                None,
                w!(
                    "WinRestSetting 已經在執行了。\n\n點工作列右下角的網速、喇叭或太陽（放不下時會收在「^」裡）；在上面按右鍵選「設定…」可以開設定視窗。"
                ),
                w!("WinRestSetting"),
                MB_OK | MB_ICONINFORMATION,
            );
            return false;
        }
    }
    true
}

fn main() {
    // 看圖：獨立的程序，不受下面「只允許一份」限制。檔名可能不是合法的 Unicode，
    // 要在 `env::args()`（遇到會 panic）之前處理。
    let raw_args: Vec<std::ffi::OsString> = std::env::args_os().collect();
    if let Some(path) = viewer::requested(&raw_args) {
        viewer::run(path);
        return;
    }

    let args: Vec<String> = std::env::args().collect();

    // 直接更新：舊版換檔之前先試跑新版，看它跑不跑得起來。
    if args.get(1).is_some_and(|arg| arg == update::CHECK_ARG) {
        std::process::exit(update::self_check_exit_code(
            args.get(2).map(String::as_str),
        ));
    }

    // 提權 helper 模式：執行指定的最佳化操作後即結束，不開 UI。
    if args.len() >= 2 && args[1].starts_with("--optimize-") {
        std::process::exit(run_optimize_cli(&args[1..]));
    }
    // 提權 helper 模式：執行指定的工具後即結束，不開 UI（進度印在主控台）。
    if args.len() >= 3 && args[1] == "--tool" {
        // GUI 子系統沒有主控台：工具要讓使用者看到進度，自己開一個。
        #[cfg(windows)]
        unsafe {
            let _ = windows::Win32::System::Console::AllocConsole();
        }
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

    // 提權 helper 模式：各軟體的流量監看與限制（沒有視窗，主程式結束就跟著結束）。
    #[cfg(windows)]
    if args.len() >= 3 && args[1] == "--netctl" {
        std::process::exit(netcontrol::run_helper(&args[2..]));
    }

    // 剛換上新版：等舊版結束，不然會被下面的檢查當成重複執行。
    if args.get(1).is_some_and(|arg| arg == update::RESTART_ARG) {
        update::wait_for_exit(args.get(2).map(String::as_str));
    }

    // 只允許一份在跑：開機啟動後又手動點兩下，會變成兩組匣圖示、兩個背景引擎互搶設定。
    #[cfg(windows)]
    if !acquire_single_instance() {
        return;
    }

    application()
        .with_quit_mode(QuitMode::Explicit)
        .run(|cx: &mut App| {
            let tray_handle = tray::start();
            // 工作列右下角的即時網速（自己一條執行緒，見 taskbar_speed.rs）。
            taskbar_speed::start(settings::load().net_speed_taskbar);
            let cmd_rx = tray_handle.commands;
            let cmd_tx = tray_handle.commands_tx;
            let req_tx = tray_handle.requests;
            let main: MainWindow = Rc::new(RefCell::new(MainState::default()));
            let flyouts = flyout::new_shared();

            // 主視窗關閉時清除紀錄，下次「設定…」才會重新開窗。
            // （面板視窗關閉不影響主視窗紀錄。）
            let main_for_close = main.clone();
            cx.on_window_closed(move |_, closed_id| {
                let mut state = main_for_close.borrow_mut();
                if state
                    .window
                    .as_ref()
                    .is_some_and(|(id, _)| *id == closed_id)
                {
                    state.window = None;
                }
            })
            .detach();

            // exe 換了位置或檔名（例如下載新版）：更新「開啟檔案」清單裡登記的路徑。
            std::thread::spawn(viewer::associations::refresh_path);

            if cfg!(windows) {
                // 跟 EarTrumpet 一樣只常駐系統匣：啟動時不開視窗，
                // 點喇叭／太陽圖示開面板，右鍵選單「設定…」開主視窗。
                // 但音量／亮度要套用上次的設定（原本由主視窗啟動時做）。
                ui::apply_saved_settings(cmd_tx.clone());
                // 剛更新完：打開「關於」頁讓使用者看到結果，不然程式只是靜靜回到工作列。
                if update::finish() {
                    let page = Some(ui::Tab::About);
                    show_main_window(cx, &main, page, req_tx.clone(), cmd_tx.clone());
                    cx.activate(true);
                }
            } else {
                // 其他平台沒有系統匣（開發預覽）：直接開主視窗。
                show_main_window(cx, &main, None, req_tx.clone(), cmd_tx.clone());
                cx.activate(true);
                // 開發預覽：`WINREST_FLYOUT=traffic`（或 volume／display）順便打開面板。
                let kind = match std::env::var("WINREST_FLYOUT").as_deref() {
                    Ok("traffic") => Some(flyout::FlyoutKind::Traffic),
                    Ok("volume") => Some(flyout::FlyoutKind::Volume),
                    Ok("display") => Some(flyout::FlyoutKind::Display),
                    _ => None,
                };
                if let Some(kind) = kind {
                    flyout::show(cx, &flyouts, kind, None, cmd_tx.clone());
                }
            }

            // Bridge：把匣執行緒的命令轉進 GPUI。一條小執行緒阻塞等 std channel，
            // 收到就轉進 async channel 叫醒 GPUI；以前每 20ms 輪詢一次，程式閒置在系統匣時
            // 主執行緒每秒也要醒來 50 次（耗電），點圖示還要多等最多 20ms。
            let (bridge_tx, bridge_rx) = async_channel::unbounded::<TrayCommand>();
            std::thread::Builder::new()
                .name("tray-bridge".into())
                .spawn(move || {
                    while let Ok(cmd) = cmd_rx.recv() {
                        if bridge_tx.send_blocking(cmd).is_err() {
                            break;
                        }
                    }
                })
                .expect("無法建立 tray-bridge 執行緒");
            cx.spawn(async move |cx| {
                while let Ok(cmd) = bridge_rx.recv().await {
                    match cmd {
                        TrayCommand::Quit => {
                            // 先把工作列上的網速拿掉（Win10 會把工作列按鈕區改回原本大小）。
                            taskbar_speed::shutdown();
                            // 流量控制的 helper 會跟著結束，所有限制解除。
                            netcontrol::stop();
                            let _ = req_tx.send(TrayRequest::Shutdown);
                            cx.update(|cx| cx.quit());
                            return;
                        }
                        TrayCommand::ToggleFlyout { kind, anchor } => {
                            let cmd_tx = cmd_tx.clone();
                            cx.update(|cx| flyout::toggle(cx, &flyouts, kind, anchor, cmd_tx));
                        }
                        TrayCommand::OpenFlyout { kind, anchor } => {
                            let cmd_tx = cmd_tx.clone();
                            cx.update(|cx| flyout::show(cx, &flyouts, kind, anchor, cmd_tx));
                        }
                        TrayCommand::ShowWindow
                        | TrayCommand::ShowNetwork
                        | TrayCommand::ShowAbout => {
                            let page = match cmd {
                                TrayCommand::ShowNetwork => Some(ui::Tab::Network),
                                TrayCommand::ShowAbout => Some(ui::Tab::About),
                                _ => None,
                            };
                            let (req_tx, cmd_tx) = (req_tx.clone(), cmd_tx.clone());
                            cx.update(|cx| {
                                flyout::close(cx, &flyouts);
                                show_main_window(cx, &main, page, req_tx, cmd_tx);
                            });
                        }
                        TrayCommand::Refresh => {
                            with_main(cx, &main, |app| app.refresh());
                            cx.update(|cx| flyout::refresh(cx, &flyouts));
                        }
                        TrayCommand::AudioChanged => {
                            with_main(cx, &main, |app| app.refresh_audio());
                            cx.update(|cx| flyout::refresh(cx, &flyouts));
                        }
                        TrayCommand::SettingsChanged => {
                            with_main(cx, &main, |app| app.reload_settings());
                        }
                        TrayCommand::UpdateChanged => with_main(cx, &main, |_| {}),
                        TrayCommand::StartupChanged(enabled) => {
                            with_main(cx, &main, |app| app.set_startup_enabled(enabled));
                        }
                        TrayCommand::FeatureStates(states) => {
                            with_main(cx, &main, |app| app.set_feature_states(states));
                        }
                        TrayCommand::Status(message) => {
                            with_main(cx, &main, |app| app.set_status(message));
                        }
                    }
                }
            })
            .detach();
        });
}
