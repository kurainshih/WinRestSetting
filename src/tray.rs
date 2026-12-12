//! 系統匣常駐與全域快捷鍵（Windows）。
//!
//! 架構：獨立的背景執行緒擁有系統匣圖示、選單與全域快捷鍵（`tray-icon` /
//! `global-hotkey`），用 channel 跟 GPUI 主執行緒溝通：
//! - 匣執行緒 → 主執行緒（`TrayCommand`）：切換／顯示／隱藏視窗、離開、
//!   重新整理畫面、開機啟動狀態改變、狀態列訊息。
//! - 主執行緒 → 匣執行緒（`TrayRequest`）：設定開機啟動、同步選單勾選、關閉。
//!
//! 音量／亮度／靜音這類動作由匣執行緒直接呼叫控制器執行，不經過 GPUI，
//! 執行完再發 `Refresh` 讓主視窗（若開著）重新讀取最新狀態。
//! 視窗顯示／隱藏走 Win32 `ShowWindow`，用視窗標題找 HWND，
//! 不依賴 GPUI 0.3 尚未提供的視窗隱藏 API。
//!
//! 關閉主視窗不會結束程式（main.rs 把 GPUI 設為 `QuitMode::Explicit`），
//! 要離開請用匣選單「離開」。

use std::sync::mpsc;
#[cfg(windows)]
use std::time::Duration;

#[cfg(windows)]
use std::collections::HashSet;
#[cfg(windows)]
use std::time::Instant;

#[cfg(windows)]
use crate::audio;
#[cfg(windows)]
use crate::battery;
#[cfg(windows)]
use crate::display;
#[cfg(windows)]
use crate::normalize;
#[cfg(windows)]
use crate::notify;
#[cfg(windows)]
use crate::schedule;
#[cfg(windows)]
use crate::settings;
#[cfg(windows)]
use crate::startup;

/// 匣執行緒 → 主執行緒。
/// 只在 Windows 匣執行緒建構，非 Windows 平台編譯時不會被用到。
#[allow(dead_code)]
#[derive(Debug, Clone)]
pub enum TrayCommand {
    /// 切換主視窗顯示／隱藏（視窗已關閉時重新開啟）。
    ToggleWindow,
    ShowWindow,
    HideWindow,
    /// 結束程式。
    Quit,
    /// 匣執行緒改了系統狀態（快捷鍵／選單），主視窗重新讀取。
    Refresh,
    /// 開機啟動狀態改變（由匣選單切換時），主視窗同步按鈕狀態。
    StartupChanged(bool),
    /// 顯示在狀態列的訊息。
    Status(String),
    /// Windows 選用功能狀態查詢完成（背景執行緒送回，feature id → 是否啟用）。
    FeatureStates(std::collections::HashMap<String, bool>),
}

/// 主執行緒 → 匣執行緒。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TrayRequest {
    /// 同步選單的勾選狀態（由主視窗按鈕切換時；登錄由主視窗直接寫）。
    SyncStartupCheckbox(bool),
    /// 關閉匣執行緒（程式結束前）。
    Shutdown,
}

pub struct TrayHandle {
    /// 接收匣執行緒送來的命令（主執行緒的 bridge task 輪詢）。
    pub commands: mpsc::Receiver<TrayCommand>,
    /// 送命令給主執行緒的 clone（UI 背景工作回報結果用）。
    pub commands_tx: mpsc::Sender<TrayCommand>,
    /// 送命令給匣執行緒。
    pub requests: mpsc::Sender<TrayRequest>,
}

/// 啟動匣執行緒（Windows）或空轉執行緒（非 Windows），回傳溝通用的 channel。
pub fn start() -> TrayHandle {
    let (cmd_tx, cmd_rx) = mpsc::channel::<TrayCommand>();
    let commands_tx = cmd_tx.clone();
    let (req_tx, req_rx) = mpsc::channel::<TrayRequest>();
    #[cfg(windows)]
    {
        std::thread::spawn(move || tray_thread(cmd_tx, req_rx));
    }
    #[cfg(not(windows))]
    {
        // 非 Windows 沒有系統匣：留一個空轉執行緒接住請求，讓傳送方不會出錯。
        std::thread::spawn(move || while req_rx.recv().is_ok() {});
    }
    TrayHandle {
        commands: cmd_rx,
        commands_tx,
        requests: req_tx,
    }
}

/// 用視窗標題找主視窗的 HWND。
#[cfg(windows)]
fn find_main_window() -> Option<*mut std::ffi::c_void> {
    use windows::Win32::Foundation::HWND;
    use windows::Win32::UI::WindowsAndMessaging::FindWindowW;
    use windows::core::{PCWSTR, w};
    let hwnd: HWND = unsafe { FindWindowW(PCWSTR::null(), w!("WinRestSetting")) }.ok()?;
    if hwnd.0.is_null() { None } else { Some(hwnd.0) }
}

#[cfg(not(windows))]
fn find_main_window() -> Option<*mut std::ffi::c_void> {
    None
}

/// 顯示主視窗（已隱藏時）並移到前景。
pub fn show_main_window() {
    #[cfg(windows)]
    {
        use windows::Win32::Foundation::HWND;
        use windows::Win32::UI::WindowsAndMessaging::{SW_SHOW, SetForegroundWindow, ShowWindow};
        if let Some(hwnd) = find_main_window() {
            unsafe {
                let _ = ShowWindow(HWND(hwnd), SW_SHOW);
                let _ = SetForegroundWindow(HWND(hwnd));
            }
        }
    }
}

/// 把主視窗隱藏到系統匣（不關閉、不結束程式）。
pub fn hide_main_window() {
    #[cfg(windows)]
    {
        use windows::Win32::Foundation::HWND;
        use windows::Win32::UI::WindowsAndMessaging::{SW_HIDE, ShowWindow};
        if let Some(hwnd) = find_main_window() {
            unsafe {
                let _ = ShowWindow(HWND(hwnd), SW_HIDE);
            }
        }
    }
}

/// 主視窗目前是否看得到（不存在也算看不到）。
pub fn main_window_visible() -> bool {
    #[cfg(windows)]
    {
        use windows::Win32::Foundation::HWND;
        use windows::Win32::UI::WindowsAndMessaging::IsWindowVisible;
        find_main_window()
            .map(|hwnd| unsafe { IsWindowVisible(HWND(hwnd)).as_bool() })
            .unwrap_or(false)
    }
    #[cfg(not(windows))]
    {
        false
    }
}

/// 主視窗是否還存在（關閉後為 false，要重新開啟）。
pub fn main_window_exists() -> bool {
    find_main_window().is_some()
}

#[cfg(windows)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum HotkeyAction {
    VolumeUp,
    VolumeDown,
    Mute,
    BrightnessUp,
    BrightnessDown,
}

#[cfg(windows)]
fn build_tray_icon() -> Option<tray_icon::Icon> {
    // 32x32 喇叭圖示：藍色圓角方塊＋白色喇叭。
    const SIZE: u32 = 32;
    let mut rgba = vec![0u8; (SIZE * SIZE * 4) as usize];
    let set = |rgba: &mut [u8], x: u32, y: u32, r: u8, g: u8, b: u8| {
        let i = ((y * SIZE + x) * 4) as usize;
        rgba[i] = r;
        rgba[i + 1] = g;
        rgba[i + 2] = b;
        rgba[i + 3] = 255;
    };
    for y in 0..SIZE {
        for x in 0..SIZE {
            // 圓角半徑 7 的方塊。
            let (cx, cy) = (x as i32, y as i32);
            let in_corner = |ox: i32, oy: i32| {
                let dx = cx - ox;
                let dy = cy - oy;
                dx * dx + dy * dy < 7 * 7
            };
            let inside = (cx >= 7 && cx < 25 && cy >= 0 && cy < 32)
                || (cy >= 7 && cy < 25 && cx >= 0 && cx < 32)
                || in_corner(7, 7)
                || in_corner(24, 7)
                || in_corner(7, 24)
                || in_corner(24, 24);
            if inside {
                set(&mut rgba, x, y, 0x4f, 0x8c, 0xff);
            }
            // 喇叭：左邊小矩形＋向右張開的錐形＋一根音量條。
            let speaker = (x >= 7 && x < 11 && y >= 13 && y < 19)
                || (x >= 11 && x < 19 && (y as i32 - 16).abs() <= (x as i32 - 10))
                || (x >= 21 && x < 24 && y >= 12 && y < 20);
            if speaker {
                set(&mut rgba, x, y, 0xff, 0xff, 0xff);
            }
        }
    }
    tray_icon::Icon::from_rgba(rgba, SIZE, SIZE).ok()
}

#[cfg(windows)]
fn adjust_master(delta: f32) {
    if let Ok(master) = audio::controller().master() {
        let _ = audio::controller().set_master_volume((master.volume + delta).clamp(0.0, 1.0));
    }
}

#[cfg(windows)]
fn toggle_mute() {
    if let Ok(master) = audio::controller().master() {
        let _ = audio::controller().set_master_mute(!master.muted);
    }
}

#[cfg(windows)]
fn adjust_brightness(delta: i32) {
    if let Ok(monitors) = display::controller().monitors() {
        for monitor in monitors.iter().filter(|m| m.adjustable()) {
            let next = (monitor.brightness_percent() as i32 + delta).clamp(0, 100) as u32;
            let _ = display::controller().set_brightness(&monitor.id, next);
        }
    }
}

#[cfg(windows)]
fn apply_hotkey(action: HotkeyAction, cmd_tx: &mpsc::Sender<TrayCommand>) {
    match action {
        HotkeyAction::VolumeUp => adjust_master(0.05),
        HotkeyAction::VolumeDown => adjust_master(-0.05),
        HotkeyAction::Mute => toggle_mute(),
        HotkeyAction::BrightnessUp => adjust_brightness(5),
        HotkeyAction::BrightnessDown => adjust_brightness(-5),
    }
    let _ = cmd_tx.send(TrayCommand::Refresh);
}

#[cfg(windows)]
fn tray_thread(cmd_tx: mpsc::Sender<TrayCommand>, req_rx: mpsc::Receiver<TrayRequest>) {
    use global_hotkey::hotkey::{Code, HotKey, Modifiers};
    use global_hotkey::{GlobalHotKeyEvent, GlobalHotKeyManager, HotKeyState};
    use tray_icon::menu::{CheckMenuItem, Menu, MenuEvent, MenuItem, PredefinedMenuItem};
    use tray_icon::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};

    let menu = Menu::new();
    let show_item = MenuItem::with_id("show", "顯示主視窗", true, None);
    let hide_item = MenuItem::with_id("hide", "隱藏到系統匣", true, None);
    let vol_up_item = MenuItem::with_id("vol-up", "音量 ＋5%", true, None);
    let vol_down_item = MenuItem::with_id("vol-down", "音量 －5%", true, None);
    let mute_item = MenuItem::with_id("mute", "靜音切換", true, None);
    let bri_up_item = MenuItem::with_id("bri-up", "亮度 ＋5%", true, None);
    let bri_down_item = MenuItem::with_id("bri-down", "亮度 －5%", true, None);
    let startup_item =
        CheckMenuItem::with_id("startup", "開機啟動", true, startup::is_enabled(), None);
    let quit_item = MenuItem::with_id("quit", "離開", true, None);
    let _ = menu.append_items(&[
        &show_item,
        &hide_item,
        &PredefinedMenuItem::separator(),
        &vol_up_item,
        &vol_down_item,
        &mute_item,
        &PredefinedMenuItem::separator(),
        &bri_up_item,
        &bri_down_item,
        &PredefinedMenuItem::separator(),
        &startup_item,
        &PredefinedMenuItem::separator(),
        &quit_item,
    ]);

    let mut builder = TrayIconBuilder::new()
        .with_menu(Box::new(menu))
        .with_tooltip("WinRestSetting");
    if let Some(icon) = build_tray_icon() {
        builder = builder.with_icon(icon);
    }
    let _tray_icon = match builder.build() {
        Ok(tray) => tray,
        Err(e) => {
            let _ = cmd_tx.send(TrayCommand::Status(format!(
                "建立系統匣圖示失敗：{e}，系統匣功能無法使用"
            )));
            return;
        }
    };

    // 全域快捷鍵：Ctrl+Alt+↑/↓ 音量、Ctrl+Alt+M 靜音、
    // Ctrl+Alt+Shift+↑/↓ 亮度。
    // 注意：部分 Intel 內顯驅動會佔用 Ctrl+Alt+方向鍵做螢幕旋轉，
    // 註冊失敗時會在狀態列提示。
    let manager = GlobalHotKeyManager::new().ok();
    let mut hotkeys: Vec<(u32, HotkeyAction)> = Vec::new();
    let mut failed_hotkeys: Vec<&str> = Vec::new();
    if let Some(manager) = &manager {
        let defs: [(Option<Modifiers>, Code, HotkeyAction, &str); 5] = [
            (
                Some(Modifiers::CONTROL | Modifiers::ALT),
                Code::ArrowUp,
                HotkeyAction::VolumeUp,
                "音量＋",
            ),
            (
                Some(Modifiers::CONTROL | Modifiers::ALT),
                Code::ArrowDown,
                HotkeyAction::VolumeDown,
                "音量－",
            ),
            (
                Some(Modifiers::CONTROL | Modifiers::ALT),
                Code::KeyM,
                HotkeyAction::Mute,
                "靜音",
            ),
            (
                Some(Modifiers::CONTROL | Modifiers::ALT | Modifiers::SHIFT),
                Code::ArrowUp,
                HotkeyAction::BrightnessUp,
                "亮度＋",
            ),
            (
                Some(Modifiers::CONTROL | Modifiers::ALT | Modifiers::SHIFT),
                Code::ArrowDown,
                HotkeyAction::BrightnessDown,
                "亮度－",
            ),
        ];
        for (mods, code, action, name) in defs {
            let hotkey = HotKey::new(mods, code);
            match manager.register(hotkey) {
                Ok(()) => hotkeys.push((hotkey.id(), action)),
                Err(_) => failed_hotkeys.push(name),
            }
        }
    } else {
        failed_hotkeys.push("全部（快捷鍵管理員建立失敗）");
    }
    if !failed_hotkeys.is_empty() {
        let _ = cmd_tx.send(TrayCommand::Status(format!(
            "全域快捷鍵註冊失敗：{}（可能被其他程式佔用）",
            failed_hotkeys.join("、")
        )));
    }

    // 背景引擎：自動正規化（每秒）與亮度排程（每 30 秒）。
    // 啟動時先跑一次排程，正在時段內就馬上套用，不用等 30 秒。
    let mut scheduler = schedule::Scheduler::new();
    if scheduler.tick() {
        let _ = cmd_tx.send(TrayCommand::Refresh);
    }
    // 裝置電量監控：依設定間隔輪詢，低電量跳氣球通知（每台只通知一次）。
    let mut battery_notified: HashSet<String> = HashSet::new();
    let mut next_battery_check = Instant::now();
    let mut loop_count: u32 = 0;

    loop {
        while let Ok(event) = TrayIconEvent::receiver().try_recv() {
            match event {
                TrayIconEvent::Click {
                    button,
                    button_state,
                    ..
                } if button == MouseButton::Left && button_state == MouseButtonState::Up => {
                    let _ = cmd_tx.send(TrayCommand::ToggleWindow);
                }
                TrayIconEvent::DoubleClick { button, .. } if button == MouseButton::Left => {
                    let _ = cmd_tx.send(TrayCommand::ShowWindow);
                }
                _ => {}
            }
        }
        while let Ok(event) = MenuEvent::receiver().try_recv() {
            let id = event.id;
            if id == "show" {
                let _ = cmd_tx.send(TrayCommand::ShowWindow);
            } else if id == "hide" {
                let _ = cmd_tx.send(TrayCommand::HideWindow);
            } else if id == "vol-up" {
                apply_hotkey(HotkeyAction::VolumeUp, &cmd_tx);
            } else if id == "vol-down" {
                apply_hotkey(HotkeyAction::VolumeDown, &cmd_tx);
            } else if id == "mute" {
                apply_hotkey(HotkeyAction::Mute, &cmd_tx);
            } else if id == "bri-up" {
                apply_hotkey(HotkeyAction::BrightnessUp, &cmd_tx);
            } else if id == "bri-down" {
                apply_hotkey(HotkeyAction::BrightnessDown, &cmd_tx);
            } else if id == "startup" {
                let enabled = !startup::is_enabled();
                match startup::set_enabled(enabled) {
                    Ok(()) => {
                        startup_item.set_checked(enabled);
                        let _ = cmd_tx.send(TrayCommand::StartupChanged(enabled));
                    }
                    Err(e) => {
                        let _ = cmd_tx.send(TrayCommand::Status(e));
                        let _ = cmd_tx.send(TrayCommand::StartupChanged(startup::is_enabled()));
                    }
                }
            } else if id == "quit" {
                let _ = cmd_tx.send(TrayCommand::Quit);
            }
        }
        while let Ok(event) = GlobalHotKeyEvent::receiver().try_recv() {
            if event.state() == HotKeyState::Pressed {
                if let Some((_, action)) = hotkeys.iter().find(|(id, _)| *id == event.id()) {
                    apply_hotkey(*action, &cmd_tx);
                }
            }
        }
        let mut shutdown = false;
        while let Ok(req) = req_rx.try_recv() {
            match req {
                TrayRequest::SyncStartupCheckbox(enabled) => {
                    startup_item.set_checked(enabled);
                }
                TrayRequest::Shutdown => {
                    shutdown = true;
                    break;
                }
            }
        }
        if shutdown {
            break;
        }
        loop_count = loop_count.wrapping_add(1);
        if loop_count % 50 == 0 && normalize::tick() {
            let _ = cmd_tx.send(TrayCommand::Refresh);
        }
        if loop_count % 1500 == 0 && scheduler.tick() {
            let _ = cmd_tx.send(TrayCommand::Refresh);
        }
        // 裝置電量：間隔到就檢查（到期時才重讀設定，改間隔不用重啟）。
        if Instant::now() >= next_battery_check {
            let poll_secs = settings::load().battery_poll_secs.max(10) as u64;
            next_battery_check = Instant::now() + Duration::from_secs(poll_secs);
            battery_tick(&mut battery_notified);
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    // 離開迴圈時 _tray_icon 被 drop，系統匣圖示隨之移除。
}

/// 裝置電量檢查：低於門檻且沒通知過的裝置跳氣球通知；
/// 充回門檻 +5% 以上後清除通知紀錄（下次低電量會再通知）。
#[cfg(windows)]
fn battery_tick(notified: &mut HashSet<String>) {
    let settings = settings::load();
    let threshold = settings.battery_low_threshold;
    let Ok(devices) = battery::controller().devices() else {
        return;
    };
    for device in &devices {
        if settings.battery_hidden.contains(&device.key) {
            continue;
        }
        let Some(percent) = device.percent else {
            continue;
        };
        if u32::from(percent) <= threshold && !device.charging {
            if notified.insert(device.key.clone()) {
                notify::show_balloon(
                    "裝置電量低",
                    &format!("{} 只剩 {}%，建議充電。", device.name, percent),
                );
            }
        } else if u32::from(percent) > threshold + 5 {
            notified.remove(&device.key);
        }
    }
}
