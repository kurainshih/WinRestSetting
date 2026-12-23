//! 工作列網速：在工作列右下角（通知區域左邊）即時顯示上傳／下載速度，每秒更新，
//! 旁邊接著喇叭（音量）與太陽（螢幕）兩個按鈕。
//!
//! 做法參考 Tramoing（MIT，<https://github.com/kkltgood/tramoing>）與
//! LiteMonitor（MIT，<https://github.com/Diorser/LiteMonitor>）：兩者都把一個小視窗
//! 掛成 `Shell_TrayWnd`（工作列）的子視窗，放在 `TrayNotifyWnd`（通知區域）左邊。
//! 這裡的程式碼是照這個構想自己寫的，沒有複製對方的原始碼。
//!
//! - **畫法**：子視窗是 `WS_EX_LAYERED`，用 GDI 把白字（灰階反鋸齒）畫進 32 位元 DIB，
//!   再把字形覆蓋率換成逐像素 alpha，交給 `UpdateLayeredWindow`。背景完全透明，
//!   透出工作列本身的顏色（Win11 的工作列是 DirectComposition 畫的，一般 GDI 子視窗
//!   會被蓋掉，layered 子視窗才看得到）。排版、按鈕判斷與上色在 `taskbar_layout.rs`。
//! - **滑鼠**：三個區域（網速、喇叭、太陽）都可以點，滑鼠移上去會反白並顯示提示。
//!   這裡只把「點了哪個、哪一鍵、在哪裡」交給匣執行緒（`listen`），要做什麼由它決定，
//!   所以跟原本的匣圖示功能一樣。
//! - **Win10**：工作列按鈕區（`ReBarWindow32`）會一路延伸到通知區域，所以把它的右邊
//!   往左縮，讓出網速的位置；停用或結束時改回原本大小。Explorer 自己重新排版時
//!   （例如通知區域多了一個圖示）以它的新尺寸為準再縮一次。
//! - **Win11**：工作列按鈕由 XAML 畫，沒辦法讓位；預設置中對齊時右邊有空位，
//!   直接放在通知區域左邊。
//! - **直立工作列**（Win10 放在左右兩側）：放在通知區域上方，寬度太窄就不顯示。
//! - **Explorer 重新啟動**：每秒檢查一次工作列視窗，換了就重新掛上去。
//!
//! 這個視窗的父視窗在 explorer.exe 裡，兩邊的輸入佇列會連在一起；如果擁有這個視窗的
//! 執行緒卡住，工作列的滑鼠鍵盤也可能跟著卡。所以它跑在自己專用的執行緒上，
//! 那條執行緒只做「讀網路計數器＋畫字」，不碰音量、WMI、HID 這些可能很慢的事。
//!
//! 放不進工作列時（空間不足、找不到通知區域），`status()` 會回報，匣執行緒改用原本的
//! 兩個系統匣圖示，網速顯示在太陽圖示的游標提示裡。

#[cfg(windows)]
use std::sync::{Mutex, mpsc};

#[cfg(windows)]
use crate::icons::Glyph;
#[cfg(windows)]
use crate::taskbar_layout::Button;

/// 滑鼠哪一鍵。
#[cfg(windows)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MouseKey {
    Left,
    Middle,
    Right,
}

/// 在工作列那一塊上點了一下。
#[cfg(windows)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Click {
    pub button: Button,
    pub key: MouseKey,
    /// 螢幕座標（實體像素），用來決定面板出現在哪台螢幕。
    pub position: (i32, i32),
}

/// 接收點擊的執行緒（匣執行緒）。
#[cfg(windows)]
static LISTENER: Mutex<Option<(mpsc::Sender<Click>, u32)>> = Mutex::new(None);

/// 最近一次的喇叭樣子與提示文字。
#[cfg(windows)]
static VOLUME: Mutex<Option<(Glyph, String)>> = Mutex::new(None);

/// 由要處理點擊的執行緒呼叫（要有 Win32 訊息迴圈，有點擊時會被叫醒）。
#[cfg(windows)]
pub fn listen() -> mpsc::Receiver<Click> {
    let (sender, receiver) = mpsc::channel();
    let thread = unsafe { windows::Win32::System::Threading::GetCurrentThreadId() };
    if let Ok(mut listener) = LISTENER.lock() {
        *listener = Some((sender, thread));
    }
    receiver
}

/// 換喇叭的樣子與提示文字（音量由匣執行緒讀，這條執行緒不碰 Core Audio）。
///
/// 匣執行緒可能比網速執行緒早啟動：先記下來，網速執行緒開始時會自己來拿。
#[cfg(windows)]
pub fn set_volume(glyph: Glyph, tooltip: &str) {
    if let Ok(mut volume) = VOLUME.lock() {
        *volume = Some((glyph, tooltip.to_string()));
    }
    windows_impl::send(windows_impl::Request::SetVolume(glyph, tooltip.to_string()));
}

/// 給匣執行緒看的目前狀態。
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Status {
    /// 使用者有沒有開啟工作列網速。
    pub enabled: bool,
    /// 目前有沒有成功顯示在工作列上。
    pub embedded: bool,
    /// 最近一次的速度文字（上傳、下載），停用時為 None。
    pub text: Option<(String, String)>,
    /// 放不進工作列的原因（暫時性的「等待工作列」不算）。
    pub problem: Option<String>,
}

#[cfg(windows)]
static STATUS: Mutex<Option<Status>> = Mutex::new(None);

/// 目前狀態（還沒啟動過時是全部預設值）。
pub fn status() -> Status {
    #[cfg(windows)]
    {
        STATUS
            .lock()
            .ok()
            .and_then(|s| s.clone())
            .unwrap_or_default()
    }
    #[cfg(not(windows))]
    {
        Status::default()
    }
}

/// 啟動工作列網速執行緒（整個程式只呼叫一次；非 Windows 是 no-op）。
pub fn start(enabled: bool) {
    #[cfg(windows)]
    windows_impl::start(enabled);
    #[cfg(not(windows))]
    let _ = enabled;
}

/// 開／關工作列網速（立刻生效）。
pub fn set_enabled(enabled: bool) {
    #[cfg(windows)]
    windows_impl::send(windows_impl::Request::SetEnabled(enabled));
    #[cfg(not(windows))]
    let _ = enabled;
}

/// 程式結束前呼叫：移除工作列上的網速、把 Win10 工作列按鈕區改回原本大小，
/// 等執行緒收尾完才回傳（最多等 2 秒）。
pub fn shutdown() {
    #[cfg(windows)]
    windows_impl::shutdown();
}

#[cfg(windows)]
mod windows_impl {
    use super::{Click, LISTENER, MouseKey, STATUS, Status, VOLUME};
    use crate::icons::Glyph;
    use crate::netspeed::{self, Meter};
    use crate::taskbar_layout::{Button, Layout};
    use crate::theme;
    use std::cell::RefCell;
    use std::sync::Mutex;
    use std::sync::mpsc;
    use std::thread::JoinHandle;
    use std::time::{Duration, Instant};

    use windows::Win32::Foundation::{
        COLORREF, HINSTANCE, HWND, LPARAM, LRESULT, POINT, RECT, SIZE, WPARAM,
    };
    use windows::Win32::Graphics::Gdi::{
        AC_SRC_ALPHA, AC_SRC_OVER, ANTIALIASED_QUALITY, BI_RGB, BITMAPINFO, BITMAPINFOHEADER,
        BLENDFUNCTION, CLIP_DEFAULT_PRECIS, CreateCompatibleDC, CreateDIBSection, CreateFontW,
        DEFAULT_CHARSET, DEFAULT_PITCH, DIB_RGB_COLORS, DT_LEFT, DT_NOPREFIX, DT_RIGHT,
        DT_SINGLELINE, DT_VCENTER, DeleteDC, DeleteObject, DrawTextW, FF_DONTCARE, FW_NORMAL,
        GdiFlush, GetDC, GetTextExtentPoint32W, HFONT, HGDIOBJ, MapWindowPoints,
        OUT_DEFAULT_PRECIS, ReleaseDC, SelectObject, SetBkMode, SetTextColor, TRANSPARENT,
    };
    use windows::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows::Win32::System::Threading::GetCurrentThreadId;
    use windows::Win32::UI::Controls::{
        ICC_BAR_CLASSES, INITCOMMONCONTROLSEX, InitCommonControlsEx, TOOLTIPS_CLASSW, TTF_SUBCLASS,
        TTM_ADDTOOLW, TTM_NEWTOOLRECTW, TTM_SETMAXTIPWIDTH, TTM_UPDATETIPTEXTW, TTS_ALWAYSTIP,
        TTS_NOPREFIX, TTTOOLINFOW, WM_MOUSELEAVE,
    };
    use windows::Win32::UI::HiDpi::GetDpiForWindow;
    use windows::Win32::UI::Input::KeyboardAndMouse::{
        TME_LEAVE, TRACKMOUSEEVENT, TrackMouseEvent,
    };
    use windows::Win32::UI::WindowsAndMessaging::{
        CW_USEDEFAULT, CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW,
        FindWindowExW, FindWindowW, GetClassNameW, GetClientRect, GetWindowRect, HWND_TOP,
        IDC_ARROW, IsWindow, IsWindowVisible, LoadCursorW, MA_NOACTIVATE, MSG, MWMO_INPUTAVAILABLE,
        MsgWaitForMultipleObjectsEx, PM_NOREMOVE, PM_REMOVE, PeekMessageW, PostThreadMessageW,
        QS_ALLINPUT, RegisterClassW, SWP_NOACTIVATE, SWP_NOZORDER, SWP_SHOWWINDOW, SendMessageW,
        SetWindowPos, TranslateMessage, ULW_ALPHA, UpdateLayeredWindow, WM_APP, WM_LBUTTONDOWN,
        WM_LBUTTONUP, WM_MBUTTONDOWN, WM_MBUTTONUP, WM_MOUSEACTIVATE, WM_MOUSEMOVE, WM_QUIT,
        WM_RBUTTONDOWN, WM_RBUTTONUP, WNDCLASSW, WS_CHILD, WS_CLIPSIBLINGS, WS_EX_LAYERED,
        WS_EX_NOACTIVATE, WS_EX_TOPMOST, WS_POPUP,
    };
    use windows::core::{PCWSTR, PWSTR, w};

    const TICK: Duration = Duration::from_secs(1);
    const THEME_CHECK: Duration = Duration::from_secs(2);

    pub enum Request {
        SetEnabled(bool),
        /// 喇叭的樣子與提示文字。
        SetVolume(Glyph, String),
        Shutdown,
    }

    /// 滑鼠狀態。視窗程序（`window_proc`）只能靠 thread-local 跟主迴圈溝通；
    /// 兩者在同一條執行緒，不會同時用到。
    #[derive(Default)]
    struct Pointer {
        layout: Layout,
        hover: Option<Button>,
        pressed: Option<(Button, MouseKey)>,
        /// 已經要求系統在滑鼠離開時通知。
        tracking: bool,
        /// 反白變了，要重畫。
        dirty: bool,
    }

    thread_local! {
        static POINTER: RefCell<Pointer> = RefCell::default();
    }

    struct Control {
        tx: mpsc::Sender<Request>,
        thread_id: u32,
        join: JoinHandle<()>,
    }

    static CONTROL: Mutex<Option<Control>> = Mutex::new(None);

    pub fn start(enabled: bool) {
        let Ok(mut control) = CONTROL.lock() else {
            return;
        };
        if control.is_some() {
            return;
        }
        let (tx, rx) = mpsc::channel();
        let (id_tx, id_rx) = mpsc::channel();
        let Ok(join) = std::thread::Builder::new()
            .name("taskbar-speed".into())
            .spawn(move || {
                // 先建立訊息佇列，PostThreadMessageW 才叫得醒這條執行緒。
                unsafe {
                    let mut msg = MSG::default();
                    let _ = PeekMessageW(&mut msg, None, 0, 0, PM_NOREMOVE);
                    let _ = id_tx.send(GetCurrentThreadId());
                }
                run(enabled, rx);
            })
        else {
            return;
        };
        let thread_id = id_rx.recv_timeout(Duration::from_secs(2)).unwrap_or(0);
        *control = Some(Control {
            tx,
            thread_id,
            join,
        });
    }

    pub fn send(request: Request) {
        if let Ok(control) = CONTROL.lock()
            && let Some(control) = control.as_ref()
            && control.tx.send(request).is_ok()
        {
            wake(control.thread_id);
        }
    }

    pub fn shutdown() {
        let control = CONTROL.lock().ok().and_then(|mut c| c.take());
        let Some(control) = control else {
            return;
        };
        if control.tx.send(Request::Shutdown).is_ok() {
            wake(control.thread_id);
        }
        // 收尾只是 DestroyWindow＋把工作列按鈕區改回原狀，很快；保險起見最多等 2 秒。
        let deadline = Instant::now() + Duration::from_secs(2);
        while !control.join.is_finished() && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(10));
        }
        if control.join.is_finished() {
            let _ = control.join.join();
        }
    }

    fn wake(thread_id: u32) {
        if thread_id != 0 {
            unsafe {
                let _ = PostThreadMessageW(thread_id, WM_APP, WPARAM(0), LPARAM(0));
            }
        }
    }

    fn publish(status: Status) {
        if let Ok(mut slot) = STATUS.lock() {
            *slot = Some(status);
        }
    }

    /// 取出並分派這條執行緒的訊息；收到 WM_QUIT 回傳 false。
    fn pump_messages() -> bool {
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

    fn run(mut enabled: bool, rx: mpsc::Receiver<Request>) {
        let mut widget = Widget::new();
        let mut meter = Meter::new();
        let mut light = theme::system_uses_light_theme();
        let mut next_tick = Instant::now();
        let mut next_theme = Instant::now() + THEME_CHECK;
        let (mut volume, mut volume_tip) = VOLUME
            .lock()
            .ok()
            .and_then(|volume| volume.clone())
            .unwrap_or_else(|| {
                let glyph = Glyph::Speaker {
                    level: 1.0,
                    muted: false,
                };
                (glyph, "音量".to_string())
            });
        let mut shown = (String::new(), String::new());
        publish(Status {
            enabled,
            ..Status::default()
        });
        'outer: loop {
            if !pump_messages() {
                break;
            }
            loop {
                match rx.try_recv() {
                    Ok(Request::SetEnabled(on)) => {
                        if on && !enabled {
                            next_tick = Instant::now();
                            meter.reset();
                        }
                        if !on {
                            widget.detach();
                            meter.reset();
                        }
                        enabled = on;
                        publish(Status {
                            enabled,
                            ..Status::default()
                        });
                    }
                    Ok(Request::SetVolume(glyph, tip)) => {
                        if !glyph.same_look(&volume) {
                            POINTER.with_borrow_mut(|p| p.dirty = true);
                        }
                        volume = glyph;
                        volume_tip = tip;
                        widget.tips.set_volume(&volume_tip);
                    }
                    Ok(Request::Shutdown) | Err(mpsc::TryRecvError::Disconnected) => break 'outer,
                    Err(mpsc::TryRecvError::Empty) => break,
                }
            }
            if !enabled {
                // 停用時什麼都不畫，睡到有人叫醒為止（不耗電）。
                match rx.recv() {
                    Ok(Request::SetEnabled(true)) => {
                        enabled = true;
                        next_tick = Instant::now();
                        meter.reset();
                        publish(Status {
                            enabled,
                            ..Status::default()
                        });
                    }
                    Ok(Request::SetEnabled(false)) => {}
                    Ok(Request::SetVolume(glyph, tip)) => {
                        volume = glyph;
                        volume_tip = tip;
                    }
                    Ok(Request::Shutdown) | Err(_) => break,
                }
                continue;
            }
            let now = Instant::now();
            if now >= next_tick {
                next_tick = now + TICK;
                if now >= next_theme {
                    next_theme = now + THEME_CHECK;
                    light = theme::system_uses_light_theme();
                }
                // 第一次取樣只有基準，先顯示 0，下一秒就有真正的數字。
                let speed = meter.sample().unwrap_or_default();
                let up = netspeed::format_rate(speed.up);
                let down = netspeed::format_rate(speed.down);
                shown = (up.clone(), down.clone());
                let look = Look {
                    up: &up,
                    down: &down,
                    volume,
                    light,
                };
                POINTER.with_borrow_mut(|p| p.dirty = false);
                let result = widget.show(&look);
                // 視窗可能剛（重新）建立：提示文字要補上。
                widget.tips.set_volume(&volume_tip);
                publish(Status {
                    enabled,
                    embedded: result.is_ok(),
                    text: Some((up, down)),
                    problem: match result {
                        Err(Problem::Lasting(message)) => Some(message.to_string()),
                        _ => None,
                    },
                });
            }
            // 滑鼠移進移出、靜音切換：不等下一秒，馬上重畫。
            if POINTER.with_borrow_mut(|p| std::mem::take(&mut p.dirty)) {
                widget.repaint(&Look {
                    up: &shown.0,
                    down: &shown.1,
                    volume,
                    light,
                });
            }
            let wait = next_tick
                .saturating_duration_since(Instant::now())
                .min(TICK);
            unsafe {
                let _ = MsgWaitForMultipleObjectsEx(
                    None,
                    wait.as_millis() as u32,
                    QS_ALLINPUT,
                    MWMO_INPUTAVAILABLE,
                );
            }
        }
        widget.detach();
        publish(Status::default());
    }

    /// 放不進工作列的原因。
    enum Problem {
        /// 暫時的（例如開機時 Explorer 還沒起來），下一秒再試，不提示使用者。
        Transient,
        /// 持續的（空間不足、找不到通知區域），匣執行緒會改用游標提示並提醒一次。
        Lasting(&'static str),
    }

    /// 我們縮過的 Win10 工作列按鈕區：原本大小、縮完的大小。
    struct Reservation {
        hwnd: HWND,
        original: RECT,
        applied: RECT,
    }

    /// 要畫的內容。
    struct Look<'a> {
        up: &'a str,
        down: &'a str,
        volume: Glyph,
        light: bool,
    }

    struct Widget {
        hwnd: Option<HWND>,
        shell: Option<HWND>,
        reservation: Option<Reservation>,
        font: Option<(i32, HFONT)>,
        /// 上次成功畫出來的排版；收起來時是 None。
        painted: Option<(Layout, Metrics)>,
        tips: Tips,
    }

    const CLASS: PCWSTR = w!("WinRestSetting.TaskbarSpeed");

    /// 工作列上不用閃開的系統子視窗（其他第三方掛在工作列上的視窗要閃開）。
    const SYSTEM_CLASSES: [&str; 10] = [
        "Windows.UI.Composition.DesktopWindowContentBridge",
        "Windows.UI.Core.CoreWindow",
        "TrayNotifyWnd",
        "TrayDummySearchControl",
        "ReBarWindow32",
        "MSTaskSwWClass",
        "MSTaskListWClass",
        "Start",
        "tooltips_class32",
        "TrayButton",
    ];

    impl Widget {
        fn new() -> Self {
            Self {
                hwnd: None,
                shell: None,
                reservation: None,
                font: None,
                painted: None,
                tips: Tips::default(),
            }
        }

        /// 顯示（必要時建立／重新掛上視窗）並畫上最新的速度。
        fn show(&mut self, look: &Look) -> Result<(), Problem> {
            let shell = unsafe { FindWindowW(w!("Shell_TrayWnd"), PCWSTR::null()) }
                .ok()
                .filter(|h| !h.is_invalid());
            let Some(shell) = shell else {
                self.detach();
                return Err(Problem::Transient);
            };
            let alive = self
                .hwnd
                .is_some_and(|h| unsafe { IsWindow(Some(h)) }.as_bool());
            if self.shell != Some(shell) || !alive {
                self.detach();
                let hwnd = create_window(shell).ok_or(Problem::Lasting("無法掛上工作列"))?;
                self.hwnd = Some(hwnd);
                self.shell = Some(shell);
                self.tips = Tips::create(hwnd);
            }
            let result = self.layout_and_paint(shell, look);
            if result.is_err() {
                // 放不下：先把視窗收起來、工作列按鈕區改回原狀，下一秒再試。
                self.hide_window();
                self.restore();
            }
            result
        }

        /// 內容沒動、只是反白或喇叭樣子變了：用同樣的排版再畫一次。
        fn repaint(&mut self, look: &Look) {
            if let (Some(hwnd), Some((_, font)), Some((layout, metrics))) =
                (self.hwnd, self.font, &self.painted)
            {
                let _ = paint(hwnd, font, metrics, layout, look);
            }
        }

        fn layout_and_paint(&mut self, shell: HWND, look: &Look) -> Result<(), Problem> {
            let hwnd = self.hwnd.ok_or(Problem::Transient)?;
            let dpi = unsafe { GetDpiForWindow(shell) }.max(96) as i32;
            let mut band = RECT::default();
            unsafe { GetClientRect(shell, &mut band) }.map_err(|_| Problem::Transient)?;
            let vertical = band.bottom > band.right;
            let gap = 4 * dpi / 96;

            // 字高：預設 12px（96 DPI），工作列很矮（小圖示）時跟著縮。
            let row_room = if vertical {
                40 * dpi / 96 / 2
            } else {
                band.bottom / 2
            };
            let font_px = (12 * dpi / 96).min(row_room * 3 / 4).max(8);
            let font = self.font(font_px);
            let metrics = measure(font, dpi).ok_or(Problem::Transient)?;
            let layout = if vertical {
                Layout::vertical(band.right, metrics.line * 2 + 2 * gap, dpi)
            } else {
                Layout::horizontal(metrics.width, band.bottom, dpi)
            };

            let tray = child_rect(shell, w!("TrayNotifyWnd"))
                .ok_or(Problem::Lasting("找不到工作列的通知區域"))?;
            let mut target = if vertical {
                RECT {
                    left: 0,
                    top: tray.top - layout.height - gap,
                    right: band.right,
                    bottom: tray.top - gap,
                }
            } else {
                RECT {
                    left: tray.left - layout.width - gap,
                    top: 0,
                    right: tray.left - gap,
                    bottom: band.bottom,
                }
            };
            if vertical && band.right < metrics.width {
                return Err(Problem::Lasting("工作列太窄，放不下網速"));
            }
            self.avoid_obstacles(shell, &mut target, vertical, gap);
            let fits = if vertical {
                target.top >= gap && target.bottom <= band.bottom
            } else {
                target.left >= gap && target.right <= band.right
            };
            if !fits {
                return Err(Problem::Lasting("工作列空間不足，放不下網速"));
            }

            let modern = unsafe {
                FindWindowExW(
                    Some(shell),
                    None,
                    w!("Windows.UI.Composition.DesktopWindowContentBridge"),
                    PCWSTR::null(),
                )
            }
            .is_ok_and(|h| !h.is_invalid());
            if modern {
                // Win11：按鈕由 XAML 畫，不能縮 ReBar 假裝有讓位，直接放在空位上。
                self.restore();
            } else {
                self.reserve(shell, &target, vertical, gap, dpi)?;
            }

            unsafe {
                // HWND_TOP 只是排在工作列其他子視窗的最上面，不是「最上層」視窗。
                SetWindowPos(
                    hwnd,
                    Some(HWND_TOP),
                    target.left,
                    target.top,
                    layout.width,
                    layout.height,
                    SWP_NOACTIVATE | SWP_SHOWWINDOW,
                )
            }
            .map_err(|_| Problem::Transient)?;
            POINTER.with_borrow_mut(|p| p.layout = layout);
            self.tips.place(&layout);
            paint(hwnd, font, &metrics, &layout, look).ok_or(Problem::Transient)?;
            self.painted = Some((layout, metrics));
            Ok(())
        }

        /// 閃開其他掛在工作列上的第三方視窗（例如其他監控小工具）：往左（直立時往上）推。
        fn avoid_obstacles(&self, shell: HWND, target: &mut RECT, vertical: bool, gap: i32) {
            let mut band = RECT::default();
            let _ = unsafe { GetClientRect(shell, &mut band) };
            let mut obstacles = Vec::new();
            let mut child =
                unsafe { FindWindowExW(Some(shell), None, PCWSTR::null(), PCWSTR::null()) }
                    .ok()
                    .filter(|h| !h.is_invalid());
            while let Some(current) = child {
                if Some(current) != self.hwnd
                    && unsafe { IsWindowVisible(current) }.as_bool()
                    && !SYSTEM_CLASSES.contains(&class_name(current).as_str())
                    && let Some(rect) = relative_rect(current, shell)
                    // 佔掉大半條工作列的是系統自己的畫面（不認得的新版類別），不是小工具，不用閃。
                    && !covers_most(&rect, &band, vertical)
                {
                    obstacles.push(rect);
                }
                child = unsafe {
                    FindWindowExW(Some(shell), Some(current), PCWSTR::null(), PCWSTR::null())
                }
                .ok()
                .filter(|h| !h.is_invalid());
            }
            for _ in 0..=obstacles.len() {
                let mut moved = false;
                for rect in &obstacles {
                    if intersects(target, rect) {
                        if vertical {
                            let h = target.bottom - target.top;
                            target.bottom = rect.top - gap;
                            target.top = target.bottom - h;
                        } else {
                            let w = target.right - target.left;
                            target.right = rect.left - gap;
                            target.left = target.right - w;
                        }
                        moved = true;
                    }
                }
                if !moved {
                    break;
                }
            }
        }

        /// Win10：把工作列按鈕區縮到網速左邊（直立時縮到上面）。
        fn reserve(
            &mut self,
            shell: HWND,
            target: &RECT,
            vertical: bool,
            gap: i32,
            dpi: i32,
        ) -> Result<(), Problem> {
            let rebar =
                unsafe { FindWindowExW(Some(shell), None, w!("ReBarWindow32"), PCWSTR::null()) }
                    .ok()
                    .filter(|h| !h.is_invalid())
                    .ok_or(Problem::Lasting("目前的工作列版面不支援"))?;
            let current =
                relative_rect(rebar, shell).ok_or(Problem::Lasting("目前的工作列版面不支援"))?;
            if let Some(reservation) = &self.reservation
                && (reservation.hwnd != rebar || !same_rect(&current, &reservation.applied))
            {
                // Explorer 自己重新排過版：以它的新尺寸當原本大小。
                self.reservation = None;
            }
            let original = self
                .reservation
                .as_ref()
                .map(|r| r.original)
                .unwrap_or(current);
            let mut applied = original;
            if vertical {
                applied.bottom = applied.bottom.min(target.top - gap);
            } else {
                applied.right = applied.right.min(target.left - gap);
            }
            let (main, cross) = if vertical {
                (applied.bottom - applied.top, applied.right - applied.left)
            } else {
                (applied.right - applied.left, applied.bottom - applied.top)
            };
            if main < 100 * dpi / 96 || cross < 20 {
                return Err(Problem::Lasting("工作列空間不足，放不下網速"));
            }
            if !same_rect(&current, &applied) && !move_child(rebar, &applied) {
                return Err(Problem::Lasting("無法替網速讓出工作列空間"));
            }
            self.reservation = Some(Reservation {
                hwnd: rebar,
                original,
                applied,
            });
            Ok(())
        }

        /// 把 Win10 工作列按鈕區改回原本大小（只在它還是我們縮過的大小時，
        /// 不蓋掉 Explorer 或其他程式之後排的新版面）。
        fn restore(&mut self) {
            if let Some(reservation) = self.reservation.take()
                && let Some(shell) = self.shell
                && relative_rect(reservation.hwnd, shell)
                    .is_some_and(|r| same_rect(&r, &reservation.applied))
            {
                move_child(reservation.hwnd, &reservation.original);
            }
        }

        fn hide_window(&mut self) {
            self.painted = None;
            if let Some(hwnd) = self.hwnd {
                unsafe {
                    let _ = SetWindowPos(hwnd, None, 0, 0, 0, 0, SWP_NOACTIVATE | SWP_NOZORDER);
                }
            }
        }

        /// 停用／結束：移除視窗、改回工作列按鈕區。
        fn detach(&mut self) {
            self.restore();
            self.painted = None;
            self.tips.destroy();
            POINTER.with_borrow_mut(|p| *p = Pointer::default());
            if let Some(hwnd) = self.hwnd.take() {
                unsafe {
                    if IsWindow(Some(hwnd)).as_bool() {
                        let _ = DestroyWindow(hwnd);
                    }
                }
            }
            self.shell = None;
        }

        fn font(&mut self, px: i32) -> HFONT {
            if let Some((size, font)) = self.font
                && size == px
            {
                return font;
            }
            if let Some((_, old)) = self.font.take() {
                unsafe {
                    let _ = DeleteObject(HGDIOBJ(old.0));
                }
            }
            let font = unsafe {
                CreateFontW(
                    -px,
                    0,
                    0,
                    0,
                    FW_NORMAL.0 as i32,
                    0,
                    0,
                    0,
                    DEFAULT_CHARSET,
                    OUT_DEFAULT_PRECIS,
                    CLIP_DEFAULT_PRECIS,
                    // 灰階反鋸齒（不要 ClearType 的彩色邊）：覆蓋率才能直接換成 alpha。
                    ANTIALIASED_QUALITY,
                    (DEFAULT_PITCH.0 | FF_DONTCARE.0) as u32,
                    w!("Segoe UI"),
                )
            };
            self.font = Some((px, font));
            font
        }
    }

    impl Drop for Widget {
        fn drop(&mut self) {
            self.detach();
            if let Some((_, font)) = self.font.take() {
                unsafe {
                    let _ = DeleteObject(HGDIOBJ(font.0));
                }
            }
        }
    }

    fn create_window(shell: HWND) -> Option<HWND> {
        unsafe {
            let instance: HINSTANCE = GetModuleHandleW(None).ok()?.into();
            register_class(instance);
            CreateWindowExW(
                WS_EX_LAYERED | WS_EX_NOACTIVATE,
                CLASS,
                w!("WinRestSetting 網速"),
                WS_CHILD | WS_CLIPSIBLINGS,
                0,
                0,
                0,
                0,
                Some(shell),
                None,
                Some(instance),
                None,
            )
            .ok()
            .filter(|h| !h.is_invalid())
        }
    }

    fn register_class(instance: HINSTANCE) {
        static REGISTER: std::sync::Once = std::sync::Once::new();
        REGISTER.call_once(|| unsafe {
            let class = WNDCLASSW {
                lpfnWndProc: Some(window_proc),
                hInstance: instance,
                hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(),
                lpszClassName: CLASS,
                ..Default::default()
            };
            RegisterClassW(&class);
        });
    }

    unsafe extern "system" fn window_proc(
        hwnd: HWND,
        msg: u32,
        wparam: WPARAM,
        lparam: LPARAM,
    ) -> LRESULT {
        let key = match msg {
            // 點了也不要搶走焦點。
            WM_MOUSEACTIVATE => return LRESULT(MA_NOACTIVATE as isize),
            WM_MOUSEMOVE => {
                let (x, y) = point_from(lparam);
                POINTER.with_borrow_mut(|p| {
                    p.hover_at(Some((x, y)));
                    if !p.tracking {
                        let mut track = TRACKMOUSEEVENT {
                            cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32,
                            dwFlags: TME_LEAVE,
                            hwndTrack: hwnd,
                            dwHoverTime: 0,
                        };
                        p.tracking = unsafe { TrackMouseEvent(&mut track) }.is_ok();
                    }
                });
                return LRESULT(0);
            }
            WM_MOUSELEAVE => {
                POINTER.with_borrow_mut(|p| {
                    p.tracking = false;
                    p.pressed = None;
                    p.hover_at(None);
                });
                return LRESULT(0);
            }
            WM_LBUTTONDOWN | WM_LBUTTONUP => MouseKey::Left,
            WM_MBUTTONDOWN | WM_MBUTTONUP => MouseKey::Middle,
            WM_RBUTTONDOWN | WM_RBUTTONUP => MouseKey::Right,
            _ => return unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
        };
        let (x, y) = point_from(lparam);
        let down = matches!(msg, WM_LBUTTONDOWN | WM_MBUTTONDOWN | WM_RBUTTONDOWN);
        let clicked = POINTER.with_borrow_mut(|p| {
            let at = p.layout.hit(x, y).map(|button| (button, key));
            if down {
                p.pressed = at;
                return None;
            }
            // 在同一個按鈕上按下又放開才算點一下（跟一般按鈕一樣，拖開就取消）。
            let pressed = p.pressed.take();
            at.filter(|_| at == pressed)
        });
        if let Some((button, key)) = clicked {
            let mut point = [POINT { x, y }];
            unsafe {
                MapWindowPoints(Some(hwnd), None, &mut point);
            }
            notify_listener(Click {
                button,
                key,
                position: (point[0].x, point[0].y),
            });
        }
        // 右鍵不能交給 DefWindowProc：它會往上冒成工作列自己的右鍵選單。
        LRESULT(0)
    }

    fn point_from(lparam: LPARAM) -> (i32, i32) {
        (
            i32::from(lparam.0 as u16 as i16),
            i32::from((lparam.0 >> 16) as u16 as i16),
        )
    }

    fn notify_listener(click: Click) {
        if let Ok(listener) = LISTENER.lock()
            && let Some((sender, thread)) = listener.as_ref()
            && sender.send(click).is_ok()
        {
            wake(*thread);
        }
    }

    impl Pointer {
        fn hover_at(&mut self, position: Option<(i32, i32)>) {
            let hover = position.and_then(|(x, y)| self.layout.hit(x, y));
            if hover != self.hover {
                self.hover = hover;
                self.dirty = true;
            }
        }
    }

    /// 三個按鈕的游標提示（系統內建的 tooltip 控制項，自己盯著視窗的滑鼠訊息）。
    #[derive(Default)]
    struct Tips {
        tooltip: Option<HWND>,
        owner: HWND,
        placed: Option<Layout>,
        volume: String,
    }

    impl Tips {
        fn create(owner: HWND) -> Self {
            let tooltip = unsafe {
                let classes = INITCOMMONCONTROLSEX {
                    dwSize: std::mem::size_of::<INITCOMMONCONTROLSEX>() as u32,
                    dwICC: ICC_BAR_CLASSES,
                };
                let _ = InitCommonControlsEx(&classes);
                let instance = GetModuleHandleW(None).map(HINSTANCE::from).ok();
                CreateWindowExW(
                    WS_EX_TOPMOST | WS_EX_NOACTIVATE,
                    TOOLTIPS_CLASSW,
                    PCWSTR::null(),
                    WS_POPUP
                        | windows::Win32::UI::WindowsAndMessaging::WINDOW_STYLE(
                            TTS_ALWAYSTIP | TTS_NOPREFIX,
                        ),
                    CW_USEDEFAULT,
                    CW_USEDEFAULT,
                    CW_USEDEFAULT,
                    CW_USEDEFAULT,
                    None,
                    None,
                    instance,
                    None,
                )
                .ok()
                .filter(|h| !h.is_invalid())
            };
            let tips = Self {
                tooltip,
                owner,
                placed: None,
                volume: String::new(),
            };
            for (button, text) in [
                (Button::Speed, "各軟體的網路流量"),
                (Button::Volume, "音量"),
                (Button::Display, "螢幕亮度"),
            ] {
                tips.message(TTM_ADDTOOLW, button, RECT::default(), text);
            }
            if let Some(tooltip) = tooltip {
                unsafe {
                    SendMessageW(tooltip, TTM_SETMAXTIPWIDTH, None, Some(LPARAM(600)));
                }
            }
            tips
        }

        fn message(&self, message: u32, button: Button, rect: RECT, text: &str) {
            let Some(tooltip) = self.tooltip else {
                return;
            };
            let mut text: Vec<u16> = text.encode_utf16().chain([0]).collect();
            let info = TTTOOLINFOW {
                // 不含最後的 lpReserved：舊版 comctl32（沒有 v6 資訊清單時）只認得這個大小。
                cbSize: std::mem::offset_of!(TTTOOLINFOW, lpReserved) as u32,
                uFlags: TTF_SUBCLASS,
                hwnd: self.owner,
                uId: button as usize,
                rect,
                lpszText: PWSTR(text.as_mut_ptr()),
                ..Default::default()
            };
            unsafe {
                SendMessageW(
                    tooltip,
                    message,
                    None,
                    Some(LPARAM(&info as *const _ as isize)),
                );
            }
        }

        /// 排版變了：更新三個提示的範圍。
        fn place(&mut self, layout: &Layout) {
            if self.placed == Some(*layout) {
                return;
            }
            self.placed = Some(*layout);
            for button in Button::ALL {
                let area = layout.area(button);
                let rect = RECT {
                    left: area.left,
                    top: area.top,
                    right: area.right,
                    bottom: area.bottom,
                };
                self.message(TTM_NEWTOOLRECTW, button, rect, "");
            }
        }

        fn set_volume(&mut self, text: &str) {
            if self.tooltip.is_some() && self.volume != text {
                self.volume = text.to_string();
                self.message(TTM_UPDATETIPTEXTW, Button::Volume, RECT::default(), text);
            }
        }

        fn destroy(&mut self) {
            if let Some(tooltip) = self.tooltip.take() {
                unsafe {
                    let _ = DestroyWindow(tooltip);
                }
            }
            self.placed = None;
            self.volume.clear();
        }
    }

    /// 版面量測：內容寬度（以最寬的可能字串為準，數字變動時寬度不跳）與行高。
    struct Metrics {
        width: i32,
        line: i32,
        padding: i32,
    }

    fn measure(font: HFONT, dpi: i32) -> Option<Metrics> {
        unsafe {
            let screen = GetDC(None);
            let dc = CreateCompatibleDC(Some(screen));
            let old = SelectObject(dc, HGDIOBJ(font.0));
            let sample: Vec<u16> = "↓ 888.8 KB/s".encode_utf16().collect();
            let mut size = SIZE::default();
            let ok = GetTextExtentPoint32W(dc, &sample, &mut size).as_bool();
            SelectObject(dc, old);
            let _ = DeleteDC(dc);
            ReleaseDC(None, screen);
            if !ok {
                return None;
            }
            let padding = 4 * dpi / 96;
            Some(Metrics {
                width: size.cx + 2 * padding,
                line: size.cy,
                padding,
            })
        }
    }

    /// 畫進 layered 視窗：兩行網速（上傳在上、下載在下；箭頭靠左，數字靠右對齊），
    /// 再由 `Layout::compose` 加上兩個圖示、反白與透明度。
    fn paint(
        hwnd: HWND,
        font: HFONT,
        metrics: &Metrics,
        layout: &Layout,
        look: &Look,
    ) -> Option<()> {
        let (width, height) = (layout.width, layout.height);
        if width <= 0 || height <= 0 {
            return None;
        }
        unsafe {
            let screen = GetDC(None);
            let dc = CreateCompatibleDC(Some(screen));
            let info = BITMAPINFO {
                bmiHeader: BITMAPINFOHEADER {
                    biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                    biWidth: width,
                    biHeight: -height, // 由上往下
                    biPlanes: 1,
                    biBitCount: 32,
                    biCompression: BI_RGB.0,
                    ..Default::default()
                },
                ..Default::default()
            };
            let mut bits: *mut core::ffi::c_void = std::ptr::null_mut();
            let Ok(bitmap) = CreateDIBSection(Some(dc), &info, DIB_RGB_COLORS, &mut bits, None, 0)
            else {
                let _ = DeleteDC(dc);
                ReleaseDC(None, screen);
                return None;
            };
            let old_bitmap = SelectObject(dc, HGDIOBJ(bitmap.0));
            let old_font = SelectObject(dc, HGDIOBJ(font.0));
            let pixels =
                std::slice::from_raw_parts_mut(bits as *mut u32, (width * height) as usize);
            pixels.fill(0);
            SetBkMode(dc, TRANSPARENT);
            SetTextColor(dc, COLORREF(0x00FF_FFFF));

            // 兩行字排在中間；直立工作列時整塊靠中間、左右各留邊。
            let speed = layout.area(Button::Speed);
            let block = metrics.line * 2;
            let top = speed.top + (speed.height() - block) / 2;
            let content_w = metrics.width.min(speed.width());
            let left = speed.left + (speed.width() - content_w) / 2 + metrics.padding;
            let right = left + content_w - 2 * metrics.padding;
            let rows = [("↑", look.up), ("↓", look.down)];
            for (index, (arrow, value)) in rows.iter().enumerate() {
                let row_top = top + metrics.line * index as i32;
                let mut rect = RECT {
                    left,
                    top: row_top,
                    right,
                    bottom: row_top + metrics.line,
                };
                let mut arrow_text: Vec<u16> = arrow.encode_utf16().collect();
                DrawTextW(
                    dc,
                    &mut arrow_text,
                    &mut rect,
                    DT_LEFT | DT_SINGLELINE | DT_VCENTER | DT_NOPREFIX,
                );
                let mut value_text: Vec<u16> = value.encode_utf16().collect();
                DrawTextW(
                    dc,
                    &mut value_text,
                    &mut rect,
                    DT_RIGHT | DT_SINGLELINE | DT_VCENTER | DT_NOPREFIX,
                );
            }

            // GDI 可能還沒真的畫完，直接讀像素前要先等它。
            let _ = GdiFlush();
            let hover = POINTER.with_borrow(|p| p.hover);
            layout.compose(pixels, look.volume, hover, look.light);

            let size = SIZE {
                cx: width,
                cy: height,
            };
            let source = POINT::default();
            let blend = BLENDFUNCTION {
                BlendOp: AC_SRC_OVER as u8,
                BlendFlags: 0,
                SourceConstantAlpha: 255,
                AlphaFormat: AC_SRC_ALPHA as u8,
            };
            let result = UpdateLayeredWindow(
                hwnd,
                Some(screen),
                None,
                Some(&size),
                Some(dc),
                Some(&source),
                COLORREF(0),
                Some(&blend),
                ULW_ALPHA,
            );
            SelectObject(dc, old_font);
            SelectObject(dc, old_bitmap);
            let _ = DeleteObject(HGDIOBJ(bitmap.0));
            let _ = DeleteDC(dc);
            ReleaseDC(None, screen);
            result.ok()
        }
    }

    fn class_name(hwnd: HWND) -> String {
        let mut buffer = [0u16; 128];
        let len = unsafe { GetClassNameW(hwnd, &mut buffer) }.max(0) as usize;
        String::from_utf16_lossy(&buffer[..len])
    }

    /// 子視窗相對於工作列（父視窗用戶區）的矩形。
    fn relative_rect(child: HWND, shell: HWND) -> Option<RECT> {
        let mut rect = RECT::default();
        unsafe { GetWindowRect(child, &mut rect) }.ok()?;
        let mut points = [
            POINT {
                x: rect.left,
                y: rect.top,
            },
            POINT {
                x: rect.right,
                y: rect.bottom,
            },
        ];
        unsafe {
            MapWindowPoints(None, Some(shell), &mut points);
        }
        Some(RECT {
            left: points[0].x,
            top: points[0].y,
            right: points[1].x,
            bottom: points[1].y,
        })
    }

    fn child_rect(shell: HWND, class: PCWSTR) -> Option<RECT> {
        let child = unsafe { FindWindowExW(Some(shell), None, class, PCWSTR::null()) }
            .ok()
            .filter(|h| !h.is_invalid())?;
        relative_rect(child, shell)
    }

    fn move_child(hwnd: HWND, rect: &RECT) -> bool {
        unsafe {
            SetWindowPos(
                hwnd,
                None,
                rect.left,
                rect.top,
                rect.right - rect.left,
                rect.bottom - rect.top,
                SWP_NOACTIVATE | SWP_NOZORDER,
            )
        }
        .is_ok()
    }

    fn covers_most(rect: &RECT, band: &RECT, vertical: bool) -> bool {
        if vertical {
            (rect.bottom - rect.top) * 2 > band.bottom - band.top
        } else {
            (rect.right - rect.left) * 2 > band.right - band.left
        }
    }

    fn intersects(a: &RECT, b: &RECT) -> bool {
        a.left < b.right && b.left < a.right && a.top < b.bottom && b.top < a.bottom
    }

    fn same_rect(a: &RECT, b: &RECT) -> bool {
        a.left == b.left && a.top == b.top && a.right == b.right && a.bottom == b.bottom
    }
}
