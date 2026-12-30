//! 系統匣常駐與全域快捷鍵（Windows）。
//!
//! v0.10 起跟 EarTrumpet 一樣常駐在工作列右下角，有兩個圖示。v0.15 起它們平常接在
//! 工作列網速旁邊（`taskbar_speed.rs`），點擊一樣由這裡處理；網速關掉或工作列放不下時，
//! 才換回通知區域裡的系統匣圖示（`IconPlacement`），兩邊功能相同：
//! - 喇叭：左鍵點一下開／關音量面板（`flyout::VolumeFlyout`），中鍵切換靜音；
//!   圖示跟著音量變化（0～3 道聲波、靜音時畫 ×），游標停上去顯示目前音量。
//! - 太陽：左鍵點一下開／關亮度面板（`flyout::DisplayFlyout`）。
//! - 右鍵：各自的選單（Windows 音效／顯示設定、靜音、亮度、設定視窗、開機啟動、離開）。
//! - 網速文字：左鍵點一下開／關各軟體流量面板（`flyout::TrafficFlyout`）。
//!
//! 圖示跟著系統淺色／深色模式畫成黑色或白色字形（`icons.rs`、`theme.rs`）。
//!
//! 架構：獨立的背景執行緒擁有兩個系統匣圖示、選單與全域快捷鍵（`tray-icon` /
//! `global-hotkey`），用 channel 跟 GPUI 主執行緒溝通：
//! - 匣執行緒 → 主執行緒（`TrayCommand`）：開關面板、顯示設定視窗、離開、
//!   重新整理畫面、設定檔已更新、開機啟動狀態改變、狀態列訊息。
//! - 主執行緒 → 匣執行緒（`TrayRequest`）：設定開機啟動、同步選單勾選、關閉。
//!
//! 音量／亮度／靜音這類動作由匣執行緒直接呼叫控制器執行，不經過 GPUI，
//! 執行完再發 `Refresh` 讓主視窗與面板（若開著）重新讀取最新狀態。
//! 主視窗顯示／隱藏走 Win32 `ShowWindow`，用視窗標題找 HWND，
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

use crate::flyout::FlyoutKind;

#[cfg(windows)]
use crate::audio;
#[cfg(windows)]
use crate::battery;
#[cfg(windows)]
use crate::display;
#[cfg(windows)]
use crate::icons::{Glyph, ICON_SIZE};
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
#[cfg(windows)]
use crate::taskbar_layout::Button;
#[cfg(windows)]
use crate::taskbar_speed::{self, MouseKey};
#[cfg(windows)]
use crate::theme;

/// 匣執行緒 → 主執行緒。
/// 大部分只在 Windows 匣執行緒建構，非 Windows 平台編譯時不會被用到。
#[allow(dead_code)]
#[derive(Debug, Clone)]
pub enum TrayCommand {
    /// 左鍵點了匣圖示：開／關對應的彈出面板。`anchor` 是點擊位置（實體像素），
    /// 面板會出現在那台螢幕上。
    ToggleFlyout {
        kind: FlyoutKind,
        anchor: Option<(i32, i32)>,
    },
    /// 打開面板；已經開著就維持開著（不像 `ToggleFlyout` 會收起來）。
    OpenFlyout {
        kind: FlyoutKind,
        anchor: Option<(i32, i32)>,
    },
    /// 顯示主視窗（設定／最佳化／工具…），視窗已關閉時重新開啟。
    ShowWindow,
    /// 顯示主視窗並切到「網路」頁（網路面板的齒輪）。
    ShowNetwork,
    /// 顯示主視窗並切到「關於」頁（右鍵選單）。
    ShowAbout,
    /// 結束程式。
    Quit,
    /// 匣執行緒改了系統狀態（快捷鍵／選單），主視窗與面板重新讀取。
    Refresh,
    /// 只有音量變了（音量快捷鍵、正規化、音量面板）：只重讀音量，
    /// 不重讀螢幕（DDC/CI 每台要幾十到上百毫秒）。
    AudioChanged,
    /// `settings.json` 被別處（面板、匣執行緒）改了，主視窗重讀設定。
    SettingsChanged,
    /// 開機啟動狀態改變（由匣選單切換時），主視窗同步按鈕狀態。
    StartupChanged(bool),
    /// 檢查新版或更新的進度變了，「關於」頁要重畫。
    UpdateChanged,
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
    /// 同步「工作列網速」的勾選狀態（由主視窗切換時；設定檔與網速執行緒由主視窗處理）。
    SyncNetSpeedCheckbox(bool),
    /// 跟選單的「離開」一樣：拿掉匣圖示，再結束整個程式（換上新版時用）。
    Quit,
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

/// 找主視窗的 HWND：標題是「WinRestSetting」、而且是我們這個程序的頂層視窗。
///
/// 以前用 `FindWindowW(NULL, "WinRestSetting")` 找整個桌面：檔案總管開著一個叫
/// WinRestSetting 的資料夾（解壓縮的資料夾、原始碼資料夾）時，標題一模一樣，
/// 「設定…」會把檔案總管叫到前面、「縮到系統匣」會把檔案總管藏起來。
#[cfg(windows)]
fn find_main_window() -> Option<*mut std::ffi::c_void> {
    use windows::Win32::Foundation::{HWND, LPARAM};
    use windows::Win32::System::Threading::GetCurrentProcessId;
    use windows::Win32::UI::WindowsAndMessaging::{
        EnumWindows, GetWindowTextW, GetWindowThreadProcessId,
    };
    use windows::core::BOOL;

    struct Search {
        pid: u32,
        found: Option<HWND>,
    }

    unsafe extern "system" fn visit(hwnd: HWND, lparam: LPARAM) -> BOOL {
        let search = unsafe { &mut *(lparam.0 as *mut Search) };
        let mut pid = 0u32;
        unsafe { GetWindowThreadProcessId(hwnd, Some(&mut pid)) };
        if pid == search.pid {
            let mut buffer = [0u16; 64];
            let len = unsafe { GetWindowTextW(hwnd, &mut buffer) }.max(0) as usize;
            if String::from_utf16_lossy(&buffer[..len]) == "WinRestSetting" {
                search.found = Some(hwnd);
                return BOOL(0);
            }
        }
        BOOL(1)
    }

    let mut search = Search {
        pid: unsafe { GetCurrentProcessId() },
        found: None,
    };
    unsafe {
        let _ = EnumWindows(Some(visit), LPARAM(&mut search as *mut Search as isize));
    }
    search.found.map(|hwnd| hwnd.0)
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
        use windows::Win32::UI::WindowsAndMessaging::{
            IsIconic, SW_RESTORE, SW_SHOW, SetForegroundWindow, ShowWindow,
        };
        if let Some(hwnd) = find_main_window() {
            unsafe {
                // 最小化的視窗要用 SW_RESTORE 才會還原，SW_SHOW 只會讓它留在工作列上。
                let command = if IsIconic(HWND(hwnd)).as_bool() {
                    SW_RESTORE
                } else {
                    SW_SHOW
                };
                let _ = ShowWindow(HWND(hwnd), command);
                let _ = SetForegroundWindow(HWND(hwnd));
            }
        }
    }
}

/// 把主視窗隱藏到系統匣（不關閉、不結束程式）。
#[cfg_attr(not(windows), allow(dead_code))]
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

/// 主視窗看不看得到（藏在系統匣或最小化時不用一直更新畫面）。
pub fn main_window_visible() -> bool {
    #[cfg(windows)]
    {
        use windows::Win32::Foundation::HWND;
        use windows::Win32::UI::WindowsAndMessaging::{IsIconic, IsWindowVisible};
        find_main_window().is_some_and(|hwnd| unsafe {
            IsWindowVisible(HWND(hwnd)).as_bool() && !IsIconic(HWND(hwnd)).as_bool()
        })
    }
    #[cfg(not(windows))]
    {
        true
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

/// 匣圖示 id：喇叭（音量）與太陽（亮度）。
#[cfg(windows)]
const VOLUME_ICON_ID: &str = "volume";
#[cfg(windows)]
const DISPLAY_ICON_ID: &str = "display";

#[cfg(windows)]
fn make_icon(glyph: Glyph, light_taskbar: bool) -> Option<tray_icon::Icon> {
    tray_icon::Icon::from_rgba(glyph.rgba(light_taskbar), ICON_SIZE, ICON_SIZE).ok()
}

/// 太陽圖示的游標提示（工作列放不下網速時，後面會接網速）。
#[cfg(windows)]
const DISPLAY_TOOLTIP: &str = "螢幕亮度";

#[cfg(windows)]
const ICON_UPDATE_INTERVAL: Duration = Duration::from_millis(500);
#[cfg(windows)]
const THEME_CHECK_INTERVAL: Duration = Duration::from_secs(2);
#[cfg(windows)]
const NORMALIZE_INTERVAL: Duration = Duration::from_secs(1);
#[cfg(windows)]
const SCHEDULE_INTERVAL: Duration = Duration::from_secs(30);

/// 取出並分派這條執行緒的所有 Win32 訊息；收到 `WM_QUIT` 回傳 false。
#[cfg(windows)]
fn pump_messages() -> bool {
    use windows::Win32::UI::WindowsAndMessaging::{
        DispatchMessageW, MSG, PM_REMOVE, PeekMessageW, TranslateMessage, WM_QUIT,
    };
    let mut msg = MSG::default();
    unsafe {
        while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
            if msg.message == WM_QUIT {
                return false;
            }
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
    true
}

/// 睡到有新訊息進來或 `timeout` 到期（點圖示、按快捷鍵會立刻叫醒，不用等輪詢）。
#[cfg(windows)]
fn wait_for_messages(timeout: Duration) {
    use windows::Win32::UI::WindowsAndMessaging::{
        MWMO_INPUTAVAILABLE, MsgWaitForMultipleObjectsEx, QS_ALLINPUT,
    };
    unsafe {
        let _ = MsgWaitForMultipleObjectsEx(
            None,
            timeout.as_millis() as u32,
            QS_ALLINPUT,
            MWMO_INPUTAVAILABLE,
        );
    }
}

/// 工作列網速多久沒出現就換回系統匣圖示。Explorer 重新啟動時會消失一兩秒，
/// 太急著換，圖示會閃一下。
#[cfg(any(windows, test))]
const PLACEMENT_GRACE: std::time::Duration = std::time::Duration::from_secs(3);

/// 喇叭與太陽該顯示在哪裡：平常在工作列網速旁邊，那裡沒有時才用系統匣圖示。
#[cfg(any(windows, test))]
struct IconPlacement {
    /// 系統匣圖示目前有沒有顯示。
    in_tray: bool,
    missing_since: Option<std::time::Instant>,
}

#[cfg(any(windows, test))]
impl IconPlacement {
    fn new() -> Self {
        Self {
            in_tray: true,
            missing_since: None,
        }
    }

    /// 依工作列網速的狀態決定系統匣圖示要不要顯示；需要改變時回傳新的值。
    fn update(
        &mut self,
        status: &crate::taskbar_speed::Status,
        now: std::time::Instant,
    ) -> Option<bool> {
        let wanted = if status.embedded {
            self.missing_since = None;
            false
        } else if !status.enabled || status.problem.is_some() {
            // 使用者關掉了，或工作列放不下：馬上換回來，不能兩邊都沒有。
            true
        } else {
            let since = *self.missing_since.get_or_insert(now);
            self.in_tray || now.saturating_duration_since(since) >= PLACEMENT_GRACE
        };
        (wanted != self.in_tray).then(|| {
            self.in_tray = wanted;
            wanted
        })
    }
}

/// 目前主音量對應的喇叭字形與提示文字。
#[cfg(windows)]
fn volume_state() -> (Glyph, String) {
    match audio::controller().master() {
        Ok(master) => {
            let tooltip = if master.muted {
                "音量：靜音".to_string()
            } else {
                format!("音量：{}%", (master.volume * 100.0).round() as u32)
            };
            (
                Glyph::Speaker {
                    level: master.volume,
                    muted: master.muted,
                },
                tooltip,
            )
        }
        Err(_) => (
            Glyph::Speaker {
                level: 0.0,
                muted: true,
            },
            "音量：找不到輸出裝置".to_string(),
        ),
    }
}

/// 用預設程式開 `ms-settings:` 之類的 URI（Windows 內建設定頁）。
/// 匣選單與亮度面板的「更多顯示設定」共用。
#[cfg(windows)]
pub(crate) fn open_uri(uri: &str) {
    use windows::Win32::UI::Shell::ShellExecuteW;
    use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
    use windows::core::{HSTRING, PCWSTR, w};
    unsafe {
        ShellExecuteW(
            None,
            w!("open"),
            &HSTRING::from(uri),
            PCWSTR::null(),
            PCWSTR::null(),
            SW_SHOWNORMAL,
        );
    }
}

/// 非 Windows（開發預覽）沒有設定頁可開。
#[cfg(not(windows))]
pub(crate) fn open_uri(_uri: &str) {}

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
    let command = match action {
        HotkeyAction::BrightnessUp | HotkeyAction::BrightnessDown => TrayCommand::Refresh,
        _ => TrayCommand::AudioChanged,
    };
    let _ = cmd_tx.send(command);
}

#[cfg(windows)]
fn tray_thread(cmd_tx: mpsc::Sender<TrayCommand>, req_rx: mpsc::Receiver<TrayRequest>) {
    use global_hotkey::hotkey::{Code, HotKey, Modifiers};
    use global_hotkey::{GlobalHotKeyEvent, GlobalHotKeyManager, HotKeyState};
    use tray_icon::menu::{
        CheckMenuItem, ContextMenu, Menu, MenuEvent, MenuItem, PredefinedMenuItem,
    };
    use tray_icon::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};

    // 這條執行緒會呼叫音量（Core Audio）與 WMI 亮度；COM 是每條執行緒各自初始化的。
    crate::com::ensure();

    // ---------- 右鍵選單 ----------
    // 喇叭、太陽、網速各一份選單；「開機啟動」前兩個都有，切換時兩個勾選一起同步。
    let volume_menu = Menu::new();
    let display_menu = Menu::new();
    let speed_menu = Menu::new();
    let startup_enabled = startup::is_enabled();
    let startup_items = [
        CheckMenuItem::with_id("startup-v", "開機啟動", true, startup_enabled, None),
        CheckMenuItem::with_id("startup-d", "開機啟動", true, startup_enabled, None),
    ];
    // 「工作列網速」三份都有，切換時一起同步。
    let net_speed_enabled = settings::load().net_speed_taskbar;
    let net_speed_items = [
        CheckMenuItem::with_id("netspeed-v", "工作列網速", true, net_speed_enabled, None),
        CheckMenuItem::with_id("netspeed-d", "工作列網速", true, net_speed_enabled, None),
        CheckMenuItem::with_id("netspeed-n", "工作列網速", true, net_speed_enabled, None),
    ];
    let _ = volume_menu.append_items(&[
        &MenuItem::with_id("sound-mixer", "音量混音器（Windows）", true, None),
        &MenuItem::with_id("sound-settings", "音效設定（Windows）", true, None),
        &PredefinedMenuItem::separator(),
        &MenuItem::with_id("mute", "靜音切換", true, None),
        &PredefinedMenuItem::separator(),
        &MenuItem::with_id("traffic-v", "各軟體的網路流量…", true, None),
        &MenuItem::with_id("view-v", "看圖…", true, None),
        &MenuItem::with_id("show-v", "設定…", true, None),
        &net_speed_items[0],
        &startup_items[0],
        &PredefinedMenuItem::separator(),
        &MenuItem::with_id("about-v", "關於…", true, None),
        &MenuItem::with_id("quit-v", "離開", true, None),
    ]);
    let _ = display_menu.append_items(&[
        &MenuItem::with_id("display-settings", "顯示器設定（Windows）", true, None),
        &PredefinedMenuItem::separator(),
        &MenuItem::with_id("bri-up", "亮度 ＋5%", true, None),
        &MenuItem::with_id("bri-down", "亮度 －5%", true, None),
        &PredefinedMenuItem::separator(),
        &MenuItem::with_id("traffic-d", "各軟體的網路流量…", true, None),
        &MenuItem::with_id("view-d", "看圖…", true, None),
        &MenuItem::with_id("show-d", "設定…", true, None),
        &net_speed_items[1],
        &startup_items[1],
        &PredefinedMenuItem::separator(),
        &MenuItem::with_id("about-d", "關於…", true, None),
        &MenuItem::with_id("quit-d", "離開", true, None),
    ]);

    let _ = speed_menu.append_items(&[
        &MenuItem::with_id("traffic-n", "各軟體的網路流量…", true, None),
        &PredefinedMenuItem::separator(),
        &MenuItem::with_id("view-n", "看圖…", true, None),
        &MenuItem::with_id("show-n", "設定…", true, None),
        &net_speed_items[2],
        &PredefinedMenuItem::separator(),
        &MenuItem::with_id("about-n", "關於…", true, None),
        &MenuItem::with_id("quit-n", "離開", true, None),
    ]);

    // ---------- 兩個匣圖示 ----------
    // 選單內容是共用的（`Menu` 的 clone 指向同一份），工作列上的按鈕也用它。
    // 左鍵不開選單（tray-icon 預設左右鍵都開選單），左鍵留給彈出面板。
    let mut light_taskbar = theme::system_uses_light_theme();
    let (mut volume_glyph, mut volume_tooltip) = volume_state();
    let mut volume_builder = TrayIconBuilder::new()
        .with_id(VOLUME_ICON_ID)
        .with_menu(Box::new(volume_menu.clone()))
        .with_menu_on_left_click(false)
        .with_tooltip(&volume_tooltip);
    if let Some(icon) = make_icon(volume_glyph, light_taskbar) {
        volume_builder = volume_builder.with_icon(icon);
    }
    let volume_tray = match volume_builder.build() {
        Ok(tray) => tray,
        Err(e) => {
            // 沒有匣圖示就沒有入口：改開主視窗，免得程式在背景跑卻看不到。
            let _ = cmd_tx.send(TrayCommand::ShowWindow);
            let _ = cmd_tx.send(TrayCommand::Status(format!(
                "建立系統匣圖示失敗：{e}，系統匣功能無法使用"
            )));
            return;
        }
    };
    let mut display_builder = TrayIconBuilder::new()
        .with_id(DISPLAY_ICON_ID)
        .with_menu(Box::new(display_menu.clone()))
        .with_menu_on_left_click(false)
        .with_tooltip(DISPLAY_TOOLTIP);
    if let Some(icon) = make_icon(Glyph::Sun, light_taskbar) {
        display_builder = display_builder.with_icon(icon);
    }
    let display_tray = match display_builder.build() {
        Ok(tray) => Some(tray),
        Err(e) => {
            let _ = cmd_tx.send(TrayCommand::Status(format!(
                "建立亮度匣圖示失敗：{e}，請從主視窗調整亮度"
            )));
            None
        }
    };

    // 工作列網速旁邊的按鈕：點擊送到這條執行緒，功能跟匣圖示一樣。
    let taskbar_clicks = taskbar_speed::listen();
    taskbar_speed::set_volume(volume_glyph, &volume_tooltip);
    let (mut taskbar_glyph, mut taskbar_tooltip) = (volume_glyph, volume_tooltip.clone());
    let mut placement = IconPlacement::new();

    // 第一次執行：程式只住在工作列、不開視窗，跳一次提示告訴使用者在哪裡。
    {
        if !settings::load().tray_hint_shown {
            notify::show_balloon(
                "WinRestSetting 在工作列執行中",
                "工作列右下角：點網速看各軟體流量，點旁邊的喇叭調整音量、太陽調整亮度；右鍵選單可開啟設定。",
            );
            if settings::update(|s| s.tray_hint_shown = true).is_ok() {
                let _ = cmd_tx.send(TrayCommand::SettingsChanged);
            }
        }
    }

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
    // 各項背景工作的下次執行時間（以前用「迴圈第幾圈」計時；現在迴圈會被訊息提早叫醒，改用時間）。
    let start = Instant::now();
    let mut next_icon_update = start + ICON_UPDATE_INTERVAL;
    let mut next_theme_check = start + THEME_CHECK_INTERVAL;
    let mut next_normalize = start + NORMALIZE_INTERVAL;
    let mut next_schedule = start + SCHEDULE_INTERVAL;

    let set_startup_checks = |enabled: bool| {
        for item in &startup_items {
            item.set_checked(enabled);
        }
    };
    let set_net_speed_checks = |enabled: bool| {
        for item in &net_speed_items {
            item.set_checked(enabled);
        }
    };
    // 太陽圖示的游標提示：工作列放不下網速時，改把網速寫在這裡。
    let mut display_tooltip = DISPLAY_TOOLTIP.to_string();
    // 放不下時只提醒一次（每次執行）。
    let mut net_speed_problem_shown = false;
    // 使用者從選單按了「結束」：先移除匣圖示，離開迴圈後才通知主執行緒。
    let mut quit_requested = false;

    loop {
        // Win32 訊息迴圈：tray-icon 的匣圖示點擊／右鍵選單、global-hotkey 的快捷鍵，
        // 都是送到這條執行緒的隱藏視窗，沒有人取出訊息就永遠不會觸發。
        // 以前這裡只 sleep 輪詢 channel，點圖示、按快捷鍵其實都收不到。
        if !pump_messages() {
            break;
        }
        while let Ok(event) = TrayIconEvent::receiver().try_recv() {
            if let TrayIconEvent::Click {
                id,
                position,
                button,
                button_state: MouseButtonState::Up,
                ..
            } = event
            {
                let kind = if id == VOLUME_ICON_ID {
                    FlyoutKind::Volume
                } else if id == DISPLAY_ICON_ID {
                    FlyoutKind::Display
                } else {
                    continue;
                };
                match button {
                    MouseButton::Left => {
                        let _ = cmd_tx.send(TrayCommand::ToggleFlyout {
                            kind,
                            anchor: Some((position.x.round() as i32, position.y.round() as i32)),
                        });
                    }
                    // 中鍵點喇叭＝靜音切換（EarTrumpet 也是這樣）。
                    MouseButton::Middle if kind == FlyoutKind::Volume => {
                        apply_hotkey(HotkeyAction::Mute, &cmd_tx);
                    }
                    _ => {}
                }
            }
        }
        while let Ok(click) = taskbar_clicks.try_recv() {
            let kind = match click.button {
                Button::Speed => FlyoutKind::Traffic,
                Button::Volume => FlyoutKind::Volume,
                Button::Display => FlyoutKind::Display,
            };
            match click.key {
                MouseKey::Left => {
                    let _ = cmd_tx.send(TrayCommand::ToggleFlyout {
                        kind,
                        anchor: Some(click.position),
                    });
                }
                MouseKey::Middle if kind == FlyoutKind::Volume => {
                    apply_hotkey(HotkeyAction::Mute, &cmd_tx);
                }
                MouseKey::Middle => {}
                MouseKey::Right => {
                    let menu = match click.button {
                        Button::Speed => &speed_menu,
                        Button::Volume => &volume_menu,
                        Button::Display => &display_menu,
                    };
                    // 選單要掛在這條執行緒的視窗上：借用匣圖示的隱藏視窗。
                    // 選了之後跟匣圖示的選單一樣從 `MenuEvent` 送出來。
                    let owner = volume_tray.window_handle() as isize;
                    // SAFETY: `volume_tray` 活到迴圈結束，視窗一直有效。
                    unsafe {
                        let _ = menu.show_context_menu_for_hwnd(owner, None);
                    }
                }
            }
        }
        while let Ok(event) = MenuEvent::receiver().try_recv() {
            match event.id.0.as_str() {
                "traffic-v" | "traffic-d" | "traffic-n" => {
                    let _ = cmd_tx.send(TrayCommand::OpenFlyout {
                        kind: FlyoutKind::Traffic,
                        anchor: None,
                    });
                }
                "show-v" | "show-d" | "show-n" => {
                    let _ = cmd_tx.send(TrayCommand::ShowWindow);
                }
                "about-v" | "about-d" | "about-n" => {
                    let _ = cmd_tx.send(TrayCommand::ShowAbout);
                }
                "view-v" | "view-d" | "view-n" => {
                    if let Err(e) = crate::viewer::launch() {
                        let _ = cmd_tx.send(TrayCommand::Status(e));
                    }
                }
                "sound-mixer" => open_uri("ms-settings:apps-volume"),
                "sound-settings" => open_uri("ms-settings:sound"),
                "display-settings" => open_uri("ms-settings:display"),
                "mute" => apply_hotkey(HotkeyAction::Mute, &cmd_tx),
                "bri-up" => apply_hotkey(HotkeyAction::BrightnessUp, &cmd_tx),
                "bri-down" => apply_hotkey(HotkeyAction::BrightnessDown, &cmd_tx),
                "startup-v" | "startup-d" => {
                    let enabled = !startup::is_enabled();
                    match startup::set_enabled(enabled) {
                        Ok(()) => {
                            set_startup_checks(enabled);
                            let _ = cmd_tx.send(TrayCommand::StartupChanged(enabled));
                        }
                        Err(e) => {
                            let actual = startup::is_enabled();
                            set_startup_checks(actual);
                            let _ = cmd_tx.send(TrayCommand::Status(e));
                            let _ = cmd_tx.send(TrayCommand::StartupChanged(actual));
                        }
                    }
                }
                "netspeed-v" | "netspeed-d" | "netspeed-n" => {
                    let enabled = !settings::load().net_speed_taskbar;
                    match settings::update(|s| s.net_speed_taskbar = enabled) {
                        Ok(()) => {
                            taskbar_speed::set_enabled(enabled);
                            set_net_speed_checks(enabled);
                            let _ = cmd_tx.send(TrayCommand::SettingsChanged);
                        }
                        Err(e) => {
                            set_net_speed_checks(!enabled);
                            let _ = cmd_tx.send(TrayCommand::Status(format!("儲存設定失敗：{e}")));
                        }
                    }
                }
                "quit-v" | "quit-d" | "quit-n" => {
                    // 先跳出迴圈把兩個匣圖示拿掉，再通知主執行緒結束；以前先通知，
                    // 主執行緒馬上 quit，這條執行緒還在睡、圖示來不及移除，
                    // 系統匣會留下兩個死掉的圖示，要滑鼠移過去才會消失。
                    quit_requested = true;
                }
                _ => {}
            }
        }
        while let Ok(event) = GlobalHotKeyEvent::receiver().try_recv() {
            if event.state() == HotKeyState::Pressed
                && let Some((_, action)) = hotkeys.iter().find(|(id, _)| *id == event.id())
            {
                apply_hotkey(*action, &cmd_tx);
            }
        }
        let mut shutdown = false;
        while let Ok(req) = req_rx.try_recv() {
            match req {
                TrayRequest::SyncStartupCheckbox(enabled) => set_startup_checks(enabled),
                TrayRequest::SyncNetSpeedCheckbox(enabled) => set_net_speed_checks(enabled),
                TrayRequest::Quit => quit_requested = true,
                TrayRequest::Shutdown => {
                    shutdown = true;
                    break;
                }
            }
        }
        if shutdown || quit_requested {
            break;
        }
        let now = Instant::now();
        // 每 0.5 秒：喇叭圖示跟著音量／靜音變化，游標提示顯示目前音量。
        if now >= next_icon_update {
            next_icon_update = now + ICON_UPDATE_INTERVAL;
            let theme_changed = if now >= next_theme_check {
                next_theme_check = now + THEME_CHECK_INTERVAL;
                let light = theme::system_uses_light_theme();
                let changed = light != light_taskbar;
                light_taskbar = light;
                changed
            } else {
                false
            };
            let (glyph, tooltip) = volume_state();
            if tooltip != taskbar_tooltip || !glyph.same_look(&taskbar_glyph) {
                taskbar_speed::set_volume(glyph, &tooltip);
                (taskbar_glyph, taskbar_tooltip) = (glyph, tooltip.clone());
            }
            // 只有真的換成功才記下來：Explorer 重新啟動中時 set_icon 會失敗，
            // 記下來的話之後就不會再換，圖示會一直停在舊的樣子。
            if (theme_changed || !glyph.same_look(&volume_glyph))
                && volume_tray
                    .set_icon(make_icon(glyph, light_taskbar))
                    .is_ok()
            {
                volume_glyph = glyph;
            }
            if tooltip != volume_tooltip && volume_tray.set_tooltip(Some(&tooltip)).is_ok() {
                volume_tooltip = tooltip;
            }
            if theme_changed && let Some(tray) = &display_tray {
                let _ = tray.set_icon(make_icon(Glyph::Sun, light_taskbar));
            }
            // 圖示在工作列網速旁邊時，通知區域裡的就藏起來；那邊沒有時再換回來。
            let net = taskbar_speed::status();
            if let Some(visible) = placement.update(&net, now) {
                let _ = volume_tray.set_visible(visible);
                if let Some(tray) = &display_tray {
                    let _ = tray.set_visible(visible);
                }
            }
            // 工作列網速放不下（空間不足等）時：網速改寫在太陽圖示的游標提示裡，並提醒一次。
            let tooltip = match &net.text {
                Some((up, down)) if net.enabled && !net.embedded => {
                    format!("{DISPLAY_TOOLTIP}\n網速 ↑ {up}　↓ {down}")
                }
                _ => DISPLAY_TOOLTIP.to_string(),
            };
            if tooltip != display_tooltip {
                if let Some(tray) = &display_tray {
                    let _ = tray.set_tooltip(Some(&tooltip));
                }
                display_tooltip = tooltip;
            }
            if net.enabled
                && let Some(problem) = &net.problem
                && !net_speed_problem_shown
            {
                net_speed_problem_shown = true;
                notify::show_balloon(
                    "工作列網速",
                    &format!(
                        "{problem}。喇叭與太陽圖示移回通知區域（可能收在「^」裡），網速顯示在太陽圖示的游標提示裡。"
                    ),
                );
                let _ = cmd_tx.send(TrayCommand::Status(format!("工作列網速：{problem}")));
            }
        }
        if now >= next_normalize {
            next_normalize = now + NORMALIZE_INTERVAL;
            if normalize::tick() {
                let _ = cmd_tx.send(TrayCommand::AudioChanged);
            }
        }
        if now >= next_schedule {
            next_schedule = now + SCHEDULE_INTERVAL;
            if scheduler.tick() {
                let _ = cmd_tx.send(TrayCommand::Refresh);
            }
        }
        // 裝置電量：間隔到就檢查（到期時才重讀設定，改間隔不用重啟）。
        if now >= next_battery_check {
            let poll_secs = settings::load().battery_poll_secs.max(10) as u64;
            next_battery_check = Instant::now() + Duration::from_secs(poll_secs);
            battery_tick(&mut battery_notified);
        }
        // 等到有訊息進來，或下一件背景工作到期（最多 100 毫秒，順便檢查主執行緒的要求）。
        let next_due = [
            next_icon_update,
            next_normalize,
            next_schedule,
            next_battery_check,
        ]
        .into_iter()
        .min()
        .unwrap_or(now);
        let wait = next_due
            .saturating_duration_since(Instant::now())
            .min(Duration::from_millis(100));
        wait_for_messages(wait);
    }
    // 離開迴圈時兩個匣圖示被 drop，系統匣圖示隨之移除。
    drop(display_tray);
    drop(volume_tray);
    if quit_requested {
        let _ = cmd_tx.send(TrayCommand::Quit);
    }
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::taskbar_speed::Status;
    use std::time::{Duration, Instant};

    fn status(enabled: bool, embedded: bool, problem: Option<&str>) -> Status {
        Status {
            enabled,
            embedded,
            text: None,
            problem: problem.map(str::to_string),
        }
    }

    #[test]
    fn icons_live_in_exactly_one_place() {
        let start = Instant::now();
        let at = |ms| start + Duration::from_millis(ms);
        let mut icons = IconPlacement::new();
        // 還沒掛上工作列：匣圖示先留著。
        assert_eq!(icons.update(&status(true, false, None), at(0)), None);
        // 掛上了：匣圖示藏起來，之後不再重複動作。
        assert_eq!(
            icons.update(&status(true, true, None), at(500)),
            Some(false)
        );
        assert_eq!(icons.update(&status(true, true, None), at(1000)), None);
        // 使用者關掉網速：馬上換回來。
        assert_eq!(
            icons.update(&status(false, false, None), at(1500)),
            Some(true)
        );
        assert_eq!(
            icons.update(&status(true, true, None), at(2000)),
            Some(false)
        );
        // 放不下：馬上換回來。
        let full = status(true, false, Some("空間不足"));
        assert_eq!(icons.update(&full, at(2500)), Some(true));
    }

    #[test]
    fn short_explorer_restart_does_not_flicker() {
        let start = Instant::now();
        let at = |ms| start + Duration::from_millis(ms);
        let mut icons = IconPlacement::new();
        icons.update(&status(true, true, None), at(0));
        assert_eq!(icons.update(&status(true, false, None), at(500)), None);
        assert_eq!(icons.update(&status(true, true, None), at(2000)), None);
        // 這次一直沒回來：3 秒後換回系統匣。
        assert_eq!(icons.update(&status(true, false, None), at(3000)), None);
        assert_eq!(icons.update(&status(true, false, None), at(5900)), None);
        assert_eq!(
            icons.update(&status(true, false, None), at(6000)),
            Some(true)
        );
    }
}
