//! 工作列彈出視窗（v0.10）：EarTrumpet 風格的音量面板、Twinkle Tray 風格的亮度面板，
//! 以及各軟體的網路流量面板（v0.15，`flyout/traffic.rs`）。
//!
//! 行為跟 Windows 內建的音量／網路彈出視窗一樣：
//! - 左鍵點喇叭圖示 → 音量面板；點太陽圖示 → 亮度面板；點網速 → 網路面板。
//! - 面板貼在工作列旁（工作列在下就出現在右下角、在左就出現在左下角…），
//!   出現在被點的匣圖示所在的那台螢幕上。
//! - 點面板以外的地方（面板失去焦點）或按 Esc 就收起來；再點一次同一個圖示也會收起。
//!   剛打開時被 Windows 自己的跳窗把焦點搶回去，不算點了別的地方（`FocusWatch`）。
//! - 面板沒有標題列、不佔工作列按鈕（GPUI 的 `WindowKind::PopUp`＝
//!   `WS_EX_TOOLWINDOW | WS_EX_TOPMOST`），背景是壓克力模糊，Win11 圓角。
//!
//! 音量面板：最上面兩行是目前的輸出／輸入裝置，點一下展開清單、點裝置就切換預設；
//! 接著是預設輸出裝置的主音量，下面每個發聲中的程式一列；
//! 點左邊的圖示切換靜音，拖曳滑桿或在滑桿上滾滑鼠滾輪調整（滾輪一格 2%）。
//! 亮度面板：每台螢幕一列（顯示 EDID 名稱，多台時標出主螢幕），拖曳或滾輪調整；
//! 讀 DDC/CI 很慢，所以先顯示上次的快取，再在背景重讀；寫入亮度也丟到背景執行緒，
//! 拖曳時只送最新的值，不會卡畫面。接了兩台以上螢幕時，清單上面有 Win+P 的四種
//! 顯示方式（僅電腦螢幕／同步顯示／延伸／僅第二螢幕），點一下就切換；
//! 最下面的「更多顯示設定」開 Windows 的「顯示器」設定頁。
//!
//! 面板改的值會寫進 `settings.json`（跟主視窗同一份），再通知主視窗重讀設定。

mod traffic;

use std::cell::RefCell;
use std::collections::HashMap;
use std::hash::{Hash, Hasher};
use std::rc::Rc;
use std::sync::{Mutex, OnceLock, mpsc};
use std::time::{Duration, Instant};

use gpui::{
    App, Bounds, Context, Div, FocusHandle, KeyDownEvent, MouseButton, MouseDownEvent,
    MouseMoveEvent, MouseUpEvent, Pixels, Rgba, ScrollDelta, ScrollEvent, Size, Stateful,
    Subscription, Window, WindowBackgroundAppearance, WindowBounds, WindowHandle, WindowKind,
    WindowOptions, div, point, prelude::*, px, relative, rgb, rgba, size,
};

use crate::audio::{self, AudioDevice, AudioSession, DeviceKind, MasterVolume};
use crate::display::{self, Monitor, Projection, ProjectionMode};
use crate::settings::{self, Settings};
use crate::theme;
use crate::tray::TrayCommand;
use traffic::TrafficFlyout;

// ---------- 版面常數（邏輯像素） ----------

/// 面板寬度（跟 EarTrumpet／Windows 11 音量面板差不多）。
const PANEL_WIDTH: f32 = 360.0;
/// 面板四周內距。
const PAD: f32 = 12.0;
/// 標題列高度。
const HEADER_H: f32 = 36.0;
/// 每一列（主音量／程式／螢幕）高度。
const ROW_H: f32 = 48.0;
/// 輸出／輸入裝置那兩行的高度。
const PICKER_H: f32 = 36.0;
/// 裝置清單展開後每個裝置一行的高度。
const MENU_ITEM_H: f32 = 32.0;
/// 亮度面板「顯示方式」小標題那行的高度。
const MODE_LABEL_H: f32 = 24.0;
/// 顯示方式按鈕（四個並排）的高度。
const MODE_TILE_H: f32 = 36.0;
/// 顯示方式按鈕之間的間距。
const MODE_GAP: f32 = 6.0;
/// 面板最下面「更多顯示設定」那行的高度。
const FOOTER_H: f32 = 36.0;
/// 主音量與程式清單之間的分隔線（含上下留白）。
const DIVIDER_H: f32 = 17.0;
/// 清單是空的（或讀取中）時那行提示的高度。
const EMPTY_H: f32 = 40.0;
/// 列左邊的圖示按鈕寬度、右邊數字寬度、兩者與滑桿的間距。
const ICON_W: f32 = 32.0;
const VALUE_W: f32 = 36.0;
const GAP: f32 = 12.0;
/// 滑桿軌道在視窗座標中的左右邊距：拖曳時用滑鼠 x 換算比例。
const TRACK_LEFT: f32 = PAD + ICON_W + GAP;
const TRACK_RIGHT: f32 = PAD + VALUE_W + GAP;
/// 面板跟工作列、螢幕邊緣的距離（Windows 11 的彈出視窗也是 12px）。
const SCREEN_MARGIN: f32 = 12.0;
/// 面板開著時多久重讀一次狀態（別的程式改了音量、有新程式開始發聲）。
const REFRESH_INTERVAL: Duration = Duration::from_millis(1000);
/// 面板因失去焦點收起後，這段時間內的同一個圖示點擊視為「收起」而不是「再打開」：
/// 點匣圖示時面板會先失去焦點（滑鼠按下）才收到點擊（滑鼠放開）。
const REOPEN_GUARD: Duration = Duration::from_millis(400);
/// 面板剛打開的這段時間內，使用者沒有點別處焦點卻不見了，就是被 Windows 自己的跳窗
/// 搶回去的，見 `FocusWatch`。
#[cfg(any(windows, test))]
const SETTLE_TIME: Duration = Duration::from_millis(1000);
/// 上面那段時間內最多搶回幾次焦點，免得跟別的視窗一直互搶。
#[cfg(any(windows, test))]
const MAX_RETAKES: u32 = 5;
/// 多久確認一次面板是不是還在前景（只在面板開著時）。
#[cfg(windows)]
const FOCUS_CHECK_INTERVAL: Duration = Duration::from_millis(100);
/// 滑鼠滾輪一格調多少（%），跟 EarTrumpet 一樣是 2。
const WHEEL_STEP: f32 = 0.02;

fn fraction_from_x(x: Pixels, window_width: Pixels) -> f32 {
    let width = window_width - px(TRACK_LEFT + TRACK_RIGHT);
    if width <= px(0.) {
        return 0.0;
    }
    ((x - px(TRACK_LEFT)) / width).clamp(0.0, 1.0)
}

/// 滾輪事件換成方向：往上（遠離自己）＝ +1，往下＝ −1，沒有垂直移動＝ 0。
pub(crate) fn wheel_direction(delta: &ScrollDelta) -> i32 {
    let y = match delta {
        ScrollDelta::Lines(p) => p.y,
        ScrollDelta::Pixels(p) => f32::from(p.y),
    };
    if y > 0.0 {
        1
    } else if y < 0.0 {
        -1
    } else {
        0
    }
}

// ---------- 配色 ----------

#[derive(Clone, Copy)]
struct Palette {
    panel: Rgba,
    border: Rgba,
    text: Rgba,
    subtext: Rgba,
    track: Rgba,
    accent: Rgba,
    thumb: Rgba,
    disabled: Rgba,
    hover: Rgba,
}

impl Palette {
    /// 跟著系統（工作列）淺色／深色模式走，跟 Windows 內建彈出視窗一致。
    fn current() -> Self {
        if theme::system_uses_light_theme() {
            Self {
                panel: rgba(0xf3f3f3eb),
                border: rgba(0x0000001f),
                text: rgb(0x1b1b1b),
                subtext: rgb(0x5d5d5d),
                track: rgba(0x00000066),
                accent: rgb(0x005fb8),
                thumb: rgb(0xffffff),
                disabled: rgba(0x00000040),
                hover: rgba(0x0000000f),
            }
        } else {
            Self {
                panel: rgba(0x202020eb),
                border: rgba(0xffffff1a),
                text: rgb(0xffffff),
                subtext: rgb(0xc5c5c5),
                track: rgba(0xffffff66),
                accent: rgb(0x4cc2ff),
                thumb: rgb(0x454545),
                disabled: rgba(0xffffff40),
                hover: rgba(0xffffff14),
            }
        }
    }
}

impl Palette {
    /// 強調色底上的字：深色模式的強調色很亮，要用深色字才看得清楚。
    fn on_accent(&self) -> Rgba {
        if self.text == rgb(0xffffff) {
            rgb(0x000000)
        } else {
            rgb(0xffffff)
        }
    }
}

// ---------- 圖示字形 ----------

/// Windows 內建的圖示字型（Win10／Win11 都有），EarTrumpet 也是用它。
const ICON_FONT: &str = "Segoe MDL2 Assets";

#[derive(Clone, Copy)]
enum Icon {
    Volume(f32),
    Mute,
    Brightness,
    Settings,
    Speaker,
    Microphone,
    ChevronDown,
    ChevronUp,
    ChevronRight,
    Back,
    Check,
    OpenInNew,
    Stop,
    Undo,
}

impl Icon {
    /// Windows 用 Segoe MDL2 Assets 的字碼；其他平台（開發預覽）用一般字元代替。
    fn text(self) -> &'static str {
        if cfg!(windows) {
            match self {
                Icon::Volume(level) => match crate::icons::Glyph::wave_count(level) {
                    0 => "\u{E992}",
                    1 => "\u{E993}",
                    2 => "\u{E994}",
                    _ => "\u{E995}",
                },
                Icon::Mute => "\u{E74F}",
                Icon::Brightness => "\u{E706}",
                Icon::Settings => "\u{E713}",
                Icon::Speaker => "\u{E7F5}",
                Icon::Microphone => "\u{E720}",
                Icon::ChevronDown => "\u{E70D}",
                Icon::ChevronUp => "\u{E70E}",
                Icon::ChevronRight => "\u{E76C}",
                Icon::Back => "\u{E72B}",
                Icon::Stop => "\u{E71A}",
                Icon::Undo => "\u{E7A7}",
                Icon::Check => "\u{E73E}",
                Icon::OpenInNew => "\u{E8A7}",
            }
        } else {
            match self {
                Icon::Volume(_) => "♪",
                Icon::Mute => "×",
                Icon::Brightness => "☀",
                Icon::Settings => "⚙",
                Icon::Speaker => "♪",
                Icon::Microphone => "◎",
                Icon::ChevronDown => "▾",
                Icon::ChevronUp => "▴",
                Icon::ChevronRight => "›",
                Icon::Back => "←",
                Icon::Stop => "■",
                Icon::Undo => "↺",
                Icon::Check => "✓",
                Icon::OpenInNew => "↗",
            }
        }
    }

    fn render(self, color: Rgba) -> Div {
        let glyph = div().text_color(color).child(self.text());
        if cfg!(windows) {
            glyph.font_family(ICON_FONT)
        } else {
            glyph
        }
    }
}

/// 程式圖示的底色（依程式名稱雜湊挑一個，同一個程式每次都同色）。
pub(crate) fn badge_color(name: &str) -> Rgba {
    const COLORS: [u32; 8] = [
        0x0078d4, 0x8764b8, 0x038387, 0xca5010, 0x498205, 0xc239b3, 0x4f6bed, 0xb146c2,
    ];
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    name.to_lowercase().hash(&mut hasher);
    rgb(COLORS[(hasher.finish() % COLORS.len() as u64) as usize])
}

/// 程式名稱的第一個字（大寫），當成圖示上的字。
pub(crate) fn initial(name: &str) -> String {
    name.trim()
        .chars()
        .find(|c| c.is_alphanumeric())
        .map(|c| c.to_uppercase().collect())
        .unwrap_or_else(|| "?".to_string())
}

// ---------- 共用元件 ----------

/// Windows 11 風格的滑桿：4px 軌道、填滿部分是強調色，右端一顆圓形把手。
/// `on_down` 是滑鼠按下時的處理（開始拖曳），`on_wheel` 是滾輪。
fn slider(
    id: String,
    fraction: f32,
    enabled: bool,
    palette: Palette,
    on_down: impl Fn(&MouseDownEvent, &mut Window, &mut App) + 'static,
    on_wheel: impl Fn(&ScrollEvent, &mut Window, &mut App) + 'static,
) -> Stateful<Div> {
    let fraction = fraction.clamp(0.0, 1.0);
    let fill = if enabled {
        palette.accent
    } else {
        palette.disabled
    };
    div()
        .id(id)
        .flex()
        .flex_row()
        .items_center()
        .h(px(24.))
        .w_full()
        .on_mouse_down(MouseButton::Left, on_down)
        .on_scroll(on_wheel)
        .child(
            div()
                .h(px(4.))
                .w_full()
                .rounded_full()
                .bg(palette.track)
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .justify_end()
                        .items_center()
                        .h_full()
                        .w(relative(fraction))
                        .rounded_full()
                        .bg(fill)
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .justify_center()
                                .flex_none()
                                .size(px(18.))
                                .mr(px(-9.))
                                .rounded_full()
                                .bg(palette.thumb)
                                .child(div().size(px(10.)).rounded_full().bg(fill)),
                        ),
                ),
        )
}

/// 一列：左邊圖示按鈕、中間名稱＋滑桿、右邊數字。
fn row(
    icon: Stateful<Div>,
    name: String,
    control: Stateful<Div>,
    value: Div,
    palette: Palette,
) -> Div {
    div()
        .flex()
        .flex_row()
        .items_center()
        .gap(px(GAP))
        .h(px(ROW_H))
        .w_full()
        .child(icon)
        .child(
            div()
                .flex()
                .flex_col()
                .flex_1()
                .min_w_0()
                .child(
                    div()
                        .h(px(18.))
                        .text_xs()
                        .text_color(palette.subtext)
                        .truncate()
                        .child(name),
                )
                .child(control),
        )
        .child(
            value
                .flex_none()
                .w(px(VALUE_W))
                .flex()
                .justify_end()
                .text_sm(),
        )
}

/// 列左邊 32×32 的圖示位置（只顯示，不能點）。
fn icon_slot(id: String, content: Div) -> Stateful<Div> {
    div()
        .id(id)
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .size(px(ICON_W))
        .rounded_md()
        .child(content)
}

/// 可以點的圖示按鈕（例如切換靜音、開設定），滑鼠移上去會反白。
fn icon_button(id: String, content: Div, palette: Palette) -> Stateful<Div> {
    icon_slot(id, content)
        .cursor_pointer()
        .hover(move |style| style.bg(palette.hover))
}

fn header(title: &str, settings_button: Stateful<Div>, palette: Palette) -> Div {
    div()
        .flex()
        .flex_row()
        .items_center()
        .h(px(HEADER_H))
        .child(
            div()
                .flex_1()
                .text_sm()
                .text_color(palette.text)
                .child(title.to_string()),
        )
        .child(settings_button)
}

/// 一條細分隔線（含上下留白，高度 `DIVIDER_H`）。
fn divider(palette: Palette) -> Div {
    div()
        .flex_none()
        .h(px(DIVIDER_H))
        .flex()
        .items_center()
        .child(div().h(px(1.)).w_full().bg(palette.border))
}

fn panel(palette: Palette) -> Div {
    div()
        .flex()
        .flex_col()
        .size_full()
        .px(px(PAD))
        .pb(px(PAD))
        .pt(px(PAD / 2.0))
        .bg(palette.panel)
        .border_1()
        .border_color(palette.border)
        .text_color(palette.text)
}

/// 寫入設定並通知主視窗重讀；寫入失敗時把錯誤丟到主視窗狀態列。
fn persist(cmd_tx: &Option<mpsc::Sender<TrayCommand>>, update: impl FnOnce(&mut Settings)) {
    let message = match settings::update(update) {
        Ok(()) => TrayCommand::SettingsChanged,
        Err(e) => TrayCommand::Status(format!("儲存設定失敗：{e}")),
    };
    if let Some(tx) = cmd_tx {
        let _ = tx.send(message);
    }
}

// ---------- 面板管理（開／關／切換） ----------

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FlyoutKind {
    Volume,
    Display,
    /// 各軟體的網路流量。
    Traffic,
}

enum OpenFlyout {
    Volume(WindowHandle<VolumeFlyout>),
    Display(WindowHandle<DisplayFlyout>),
    Traffic(WindowHandle<TrafficFlyout>),
}

impl OpenFlyout {
    fn kind(&self) -> FlyoutKind {
        match self {
            OpenFlyout::Volume(_) => FlyoutKind::Volume,
            OpenFlyout::Display(_) => FlyoutKind::Display,
            OpenFlyout::Traffic(_) => FlyoutKind::Traffic,
        }
    }

    fn window_id(&self) -> gpui::WindowId {
        match self {
            OpenFlyout::Volume(h) => h.window_id(),
            OpenFlyout::Display(h) => h.window_id(),
            OpenFlyout::Traffic(h) => h.window_id(),
        }
    }

    /// 視窗是否還在（已被系統或自己關掉時 update 會失敗）。
    fn is_alive(&self, cx: &mut App) -> bool {
        match self {
            OpenFlyout::Volume(h) => h.update(cx, |_, _, _| ()).is_ok(),
            OpenFlyout::Display(h) => h.update(cx, |_, _, _| ()).is_ok(),
            OpenFlyout::Traffic(h) => h.update(cx, |_, _, _| ()).is_ok(),
        }
    }

    fn close(&self, cx: &mut App) {
        match self {
            OpenFlyout::Volume(h) => {
                let _ = h.update(cx, |_, window, _| window.remove_window());
            }
            OpenFlyout::Display(h) => {
                let _ = h.update(cx, |_, window, _| window.remove_window());
            }
            OpenFlyout::Traffic(h) => {
                let _ = h.update(cx, |_, window, _| window.remove_window());
            }
        }
    }

    fn refresh(&self, cx: &mut App) {
        match self {
            OpenFlyout::Volume(h) => {
                let _ = h.update(cx, |view, window, cx| view.refresh(window, cx));
            }
            OpenFlyout::Display(h) => {
                let _ = h.update(cx, |view, window, cx| view.reload(window, cx));
            }
            // 流量自己每秒更新，跟音量、亮度的變化無關。
            OpenFlyout::Traffic(_) => {}
        }
    }
}

/// 目前開著的面板，以及上次因失去焦點收起的時間（見 `REOPEN_GUARD`）。
#[derive(Default)]
pub struct Flyouts {
    open: Option<OpenFlyout>,
    /// 正在開窗（`open_window` 是非同步的）。
    opening: bool,
    last_dismissed: Option<(FlyoutKind, Instant)>,
}

pub type SharedFlyouts = Rc<RefCell<Flyouts>>;

pub fn new_shared() -> SharedFlyouts {
    Rc::new(RefCell::new(Flyouts::default()))
}

/// 匣圖示左鍵點擊：開著同一個就收起，開著另一個就換過去，沒開就打開。
/// `anchor` 是點擊位置（實體像素），用來決定面板出現在哪台螢幕。
pub fn toggle(
    cx: &mut App,
    flyouts: &SharedFlyouts,
    kind: FlyoutKind,
    anchor: Option<(i32, i32)>,
    cmd_tx: mpsc::Sender<TrayCommand>,
) {
    if flyouts.borrow().opening {
        return;
    }
    let open = flyouts.borrow_mut().open.take();
    if let Some(open) = open
        && open.is_alive(cx)
    {
        open.close(cx);
        if open.kind() == kind {
            return;
        }
    }
    {
        let mut state = flyouts.borrow_mut();
        if let Some((dismissed, at)) = state.last_dismissed.take()
            && dismissed == kind
            && at.elapsed() < REOPEN_GUARD
        {
            // 這次點擊就是讓面板失去焦點的那一下：收起就好，不要再打開。
            return;
        }
    }
    let task = match kind {
        FlyoutKind::Volume => {
            let task = open_window(cx, flyouts, move |window, cx, shared| {
                VolumeFlyout::new(window, cx, shared, anchor, Some(cmd_tx))
            });
            cx.spawn(async move |_| task.await.map(OpenFlyout::Volume))
        }
        FlyoutKind::Display => {
            let task = open_window(cx, flyouts, move |window, cx, shared| {
                DisplayFlyout::new(window, cx, shared, anchor, Some(cmd_tx))
            });
            cx.spawn(async move |_| task.await.map(OpenFlyout::Display))
        }
        FlyoutKind::Traffic => {
            let task = open_window(cx, flyouts, move |window, cx, shared| {
                TrafficFlyout::new(window, cx, shared, anchor, Some(cmd_tx))
            });
            cx.spawn(async move |_| task.await.map(OpenFlyout::Traffic))
        }
    };
    // GPUI 開窗是非同步的：開好之前再點圖示就略過，免得開出兩個。
    flyouts.borrow_mut().opening = true;
    let shared = flyouts.clone();
    cx.spawn(async move |_| {
        let opened = task.await;
        let mut state = shared.borrow_mut();
        state.opening = false;
        state.open = opened;
    })
    .detach();
}

/// 打開面板；同一個已經開著就不動（`toggle` 會把它收起來）。
pub fn show(
    cx: &mut App,
    flyouts: &SharedFlyouts,
    kind: FlyoutKind,
    anchor: Option<(i32, i32)>,
    cmd_tx: mpsc::Sender<TrayCommand>,
) {
    let current = {
        let mut state = flyouts.borrow_mut();
        // 不是「再點一次收起來」：剛剛才失去焦點也要打開。
        state.last_dismissed = None;
        state.open.take()
    };
    if let Some(open) = current {
        let keep = open.kind() == kind && open.is_alive(cx);
        flyouts.borrow_mut().open = Some(open);
        if keep {
            return;
        }
    }
    toggle(cx, flyouts, kind, anchor, cmd_tx);
}

/// 收起目前的面板（例如要開主視窗時）。
pub fn close(cx: &mut App, flyouts: &SharedFlyouts) {
    let open = flyouts.borrow_mut().open.take();
    if let Some(open) = open {
        open.close(cx);
    }
}

/// 系統狀態被別處改了（快捷鍵、匣選單、主視窗）：開著的面板重讀。
pub fn refresh(cx: &mut App, flyouts: &SharedFlyouts) {
    let state = flyouts.borrow();
    if let Some(open) = &state.open {
        // 先放掉 borrow 再更新：update 內不會碰 flyouts，但保險起見不要巢狀。
        let handle = match open {
            OpenFlyout::Volume(h) => OpenFlyout::Volume(*h),
            OpenFlyout::Display(h) => OpenFlyout::Display(*h),
            OpenFlyout::Traffic(h) => OpenFlyout::Traffic(*h),
        };
        drop(state);
        handle.refresh(cx);
    }
}

fn open_window<V: Render + 'static>(
    cx: &mut App,
    flyouts: &SharedFlyouts,
    build: impl FnOnce(&mut Window, &mut Context<V>, SharedFlyouts) -> V + 'static,
) -> gpui::Task<Option<WindowHandle<V>>> {
    // 先用預估的高度開窗（之後各面板會依內容再調一次），位置先放主螢幕工作區角落，
    // Windows 上建好後立刻依匣圖示所在螢幕重新定位。
    let initial = size(px(PANEL_WIDTH), px(HEADER_H + ROW_H + 2.0 * PAD));
    let bounds = fallback_bounds(cx, initial);
    let shared = flyouts.clone();
    let task = cx.open_window(
        WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(bounds)),
            titlebar: None,
            focus: true,
            show: true,
            kind: WindowKind::PopUp,
            is_movable: false,
            is_resizable: false,
            is_minimizable: false,
            window_background: WindowBackgroundAppearance::Blurred,
            ..Default::default()
        },
        move |window, cx| cx.new(|cx| build(window, cx, shared)),
    );
    cx.spawn(async move |_| task.await.ok())
}

/// 非 Windows（或原生定位失敗）時的位置：主螢幕工作區靠工作列的那個角落。
fn fallback_bounds(cx: &App, size: Size<Pixels>) -> Bounds<Pixels> {
    let margin = px(SCREEN_MARGIN);
    let Some(display) = cx.primary_display() else {
        return Bounds::new(point(px(100.), px(100.)), size);
    };
    let full = display.bounds();
    let work = display.visible_bounds();
    let x = if work.origin.x > full.origin.x {
        // 工作列在左邊。
        work.origin.x + margin
    } else {
        work.origin.x + work.size.width - size.width - margin
    };
    let y = if work.origin.y > full.origin.y {
        // 工作列在上面。
        work.origin.y + margin
    } else {
        work.origin.y + work.size.height - size.height - margin
    };
    Bounds::new(point(x, y), size)
}

/// 面板內容能用的最大高度（工作區高度扣掉上下邊距）。
fn max_panel_height(cx: &App) -> f32 {
    cx.primary_display()
        .map(|d| f32::from(d.visible_bounds().size.height) - 2.0 * SCREEN_MARGIN)
        .unwrap_or(600.0)
        .max(HEADER_H + ROW_H + 2.0 * PAD)
}

/// 把面板放到匣圖示所在螢幕、貼著工作列的角落，並設定高度。
fn place(window: &mut Window, cx: &mut App, anchor: Option<(i32, i32)>, height: f32) {
    let height = height.min(max_panel_height(cx));
    #[cfg(windows)]
    {
        if native::place(window, anchor, PANEL_WIDTH, height) {
            // 這裡一定在 GPUI 的 update 裡面，`SetWindowPos` 當場送出的 WM_SIZE 會因為
            // 視窗正在被使用而通知不到 GPUI：視窗變高了，內容卻照舊的大小排版，
            // 下半部整片空白。所以放好之後要自己通知一次。
            window.bounds_changed(cx);
            return;
        }
    }
    let _ = anchor;
    window.resize(size(px(PANEL_WIDTH), px(height)));
}

/// 面板失去焦點時收起；只在開著的就是自己時才清掉紀錄（避免切換時誤清新面板）。
fn dismiss(flyouts: &SharedFlyouts, kind: FlyoutKind, window: &mut Window) {
    let own_id = window.window_handle().window_id();
    if let Ok(mut state) = flyouts.try_borrow_mut() {
        if state.open.as_ref().map(OpenFlyout::window_id) == Some(own_id) {
            state.open = None;
        }
        state.last_dismissed = Some((kind, Instant::now()));
    }
    window.remove_window();
}

/// 面板不在前景時該怎麼辦。
#[cfg(any(windows, test))]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum FocusLoss {
    /// 使用者點了別的地方：收起來。
    Dismiss,
    /// 被 Windows 的跳窗搶走：把焦點拿回來。
    Retake,
    /// 從頭到尾沒拿到過焦點：留著，等使用者點它。
    Ignore,
}

/// 分辨「使用者點了別的地方」與「焦點被 Windows 自己的跳窗搶回去」。
///
/// Windows 的跳窗（例如「^」）還開著時點我們的按鈕，面板先拿到前景，那個跳窗十幾毫秒後
/// 可能又把前景搶回去。以前這樣也當成「點了別的地方」，面板閃一下就收掉。
/// `native::bring_to_front` 已經避開最常見的原因，這裡是保險。
#[cfg(any(windows, test))]
#[derive(Default)]
struct FocusWatch {
    /// 面板放好的時間；還在建立時是 None。
    opened: Option<Instant>,
    was_active: bool,
    retakes: u32,
}

#[cfg(any(windows, test))]
impl FocusWatch {
    /// `user_left`：使用者自己點了別處或切換了視窗。
    fn lost(&mut self, now: Instant, user_left: bool) -> FocusLoss {
        let settling = self
            .opened
            .is_none_or(|opened| now.saturating_duration_since(opened) < SETTLE_TIME);
        if settling && !user_left && self.retakes < MAX_RETAKES {
            self.retakes += 1;
            FocusLoss::Retake
        } else if self.was_active {
            FocusLoss::Dismiss
        } else {
            FocusLoss::Ignore
        }
    }
}

/// 失去焦點就收起面板（Windows）。
///
/// 除了 GPUI 的通知，還定時看前景是不是自己：從「^」裡的匣圖示打開時，Windows 有時
/// 不會送失去焦點的通知，面板就一直開著，點哪裡都不收。
#[cfg(windows)]
fn watch_focus<V: 'static>(
    window: &mut Window,
    cx: &mut Context<V>,
    flyouts: SharedFlyouts,
    kind: FlyoutKind,
) -> Subscription {
    let watch = Rc::new(RefCell::new(FocusWatch::default()));
    let origin = native::PressTracker::start();
    let opened = watch.clone();
    let check = Rc::new(move |window: &mut Window| {
        let mut watch = watch.borrow_mut();
        if native::is_foreground(window) {
            watch.was_active = true;
            return;
        }
        let action = watch.lost(Instant::now(), origin.user_left(window));
        drop(watch);
        match action {
            FocusLoss::Dismiss => dismiss(&flyouts, kind, window),
            FocusLoss::Retake => native::retake_focus(window),
            FocusLoss::Ignore => {}
        }
    });
    let on_change = check.clone();
    cx.spawn_in(window, async move |this, cx| {
        // 第一次跑到這裡時面板已經建好、放好了。
        opened.borrow_mut().opened = Some(Instant::now());
        loop {
            // 換視窗的途中會有一小段時間沒有前景視窗，不算失去焦點。
            let checked = this.update_in(cx, |_, window, _| {
                if native::has_foreground() {
                    check(window);
                }
            });
            if checked.is_err() {
                break;
            }
            cx.background_executor().timer(FOCUS_CHECK_INTERVAL).await;
        }
    })
    .detach();
    cx.observe_window_activation(window, move |_, window, _| on_change(window))
}

/// 面板共用的生命週期設定：失去焦點收起、鍵盤焦點（Esc）、定時重讀。
fn setup_common<V: 'static>(
    window: &mut Window,
    cx: &mut Context<V>,
    flyouts: SharedFlyouts,
    kind: FlyoutKind,
    on_tick: fn(&mut V, &mut Window, &mut Context<V>),
) -> (FocusHandle, Subscription) {
    let focus = cx.focus_handle();
    window.focus(&focus, cx);
    #[cfg(windows)]
    let activation = watch_focus(window, cx, flyouts, kind);
    #[cfg(not(windows))]
    let activation = cx.observe_window_activation(window, move |_, window, _| {
        if !window.is_window_active() {
            dismiss(&flyouts, kind, window);
        }
    });
    cx.spawn_in(window, async move |this, cx| {
        loop {
            cx.background_executor().timer(REFRESH_INTERVAL).await;
            if this.update_in(cx, on_tick).is_err() {
                break;
            }
        }
    })
    .detach();
    (focus, activation)
}

/// 面板右上角的齒輪：收起面板，打開設定視窗（`page` 決定停在哪一頁）。
fn settings_button<V: 'static>(
    id: &str,
    palette: Palette,
    cmd_tx: Option<mpsc::Sender<TrayCommand>>,
    page: TrayCommand,
    cx: &mut Context<V>,
) -> Stateful<Div> {
    icon_button(
        id.to_string(),
        Icon::Settings.render(palette.subtext).text_sm(),
        palette,
    )
    .on_click(cx.listener(move |_, _, window, _| {
        if let Some(tx) = &cmd_tx {
            let _ = tx.send(page.clone());
        }
        window.remove_window();
    }))
}

// ---------- 音量面板（EarTrumpet 風格） ----------

#[derive(Debug, Clone, PartialEq)]
enum VolumeTarget {
    Master,
    /// 工作階段 id（不用 index：拖曳中清單可能重排）。
    Session(String),
}

pub struct VolumeFlyout {
    master: Option<MasterVolume>,
    sessions: Vec<AudioSession>,
    error: Option<String>,
    /// 目前的預設輸出／輸入裝置（沒有裝置時是 `None`）。
    output: Option<AudioDevice>,
    input: Option<AudioDevice>,
    /// 展開中的裝置清單（一次只開一個）與清單內容。
    menu: Option<DeviceKind>,
    menu_devices: Vec<AudioDevice>,
    /// 切換裝置失敗的訊息，顯示在展開的清單下面。
    device_error: Option<String>,
    drag: Option<VolumeTarget>,
    /// 這次打開面板有沒有改過東西（收起時通知主視窗重讀）。
    changed: bool,
    palette: Palette,
    anchor: Option<(i32, i32)>,
    height: f32,
    cmd_tx: Option<mpsc::Sender<TrayCommand>>,
    focus: FocusHandle,
    _activation: Subscription,
}

impl VolumeFlyout {
    fn new(
        window: &mut Window,
        cx: &mut Context<Self>,
        flyouts: SharedFlyouts,
        anchor: Option<(i32, i32)>,
        cmd_tx: Option<mpsc::Sender<TrayCommand>>,
    ) -> Self {
        let (focus, activation) = setup_common(
            window,
            cx,
            flyouts,
            FlyoutKind::Volume,
            |view, window, cx| {
                if view.drag.is_none() {
                    view.refresh(window, cx);
                }
            },
        );
        let mut view = Self {
            master: None,
            sessions: Vec::new(),
            error: None,
            output: None,
            input: None,
            menu: None,
            menu_devices: Vec::new(),
            device_error: None,
            drag: None,
            changed: false,
            palette: Palette::current(),
            anchor,
            height: 0.0,
            cmd_tx,
            focus,
            _activation: activation,
        };
        view.load();
        view.height = view.desired_height();
        place(window, cx, anchor, view.height);
        view
    }

    fn load(&mut self) {
        let audio = audio::controller();
        self.error = None;
        match audio.master() {
            Ok(master) => self.master = Some(master),
            Err(e) => self.error = Some(e.to_string()),
        }
        match audio.sessions() {
            Ok(sessions) => self.sessions = sessions,
            Err(e) => self.error = Some(e.to_string()),
        }
        // 讀不到預設裝置（例如沒接麥克風）就顯示「沒有…裝置」，不當成錯誤。
        self.output = audio.default_device(DeviceKind::Output).ok().flatten();
        self.input = audio.default_device(DeviceKind::Input).ok().flatten();
        // 清單開著時一起重讀：插拔裝置、別處換了預設，打勾的位置會跟著變。
        if let Some(kind) = self.menu {
            self.load_menu(kind);
        }
    }

    fn load_menu(&mut self, kind: DeviceKind) {
        match audio::controller().devices(kind) {
            Ok(devices) => self.menu_devices = devices,
            Err(e) => {
                self.menu_devices.clear();
                self.device_error = Some(e.to_string());
            }
        }
    }

    fn desired_height(&self) -> f32 {
        let list = if self.sessions.is_empty() {
            EMPTY_H
        } else {
            self.sessions.len() as f32 * ROW_H
        };
        let menu = if self.menu.is_some() {
            let items = self.menu_devices.len().max(1) as f32;
            let error = if self.device_error.is_some() {
                1.0
            } else {
                0.0
            };
            (items + error) * MENU_ITEM_H
        } else {
            0.0
        };
        PAD / 2.0 + HEADER_H + 2.0 * PICKER_H + menu + ROW_H + DIVIDER_H + list + PAD + 2.0
    }

    fn refresh(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.load();
        self.relayout(window, cx);
    }

    /// 內容高度變了（清單展開／收合、程式數量變了）就重新調整面板大小。
    fn relayout(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let height = self.desired_height();
        if (height - self.height).abs() > 0.5 {
            self.height = height;
            place(window, cx, self.anchor, height);
        }
        cx.notify();
    }

    /// 點裝置那一行：展開清單，再點一次（或點另一行）就收起／換過去。
    fn toggle_menu(&mut self, kind: DeviceKind) {
        self.device_error = None;
        if self.menu == Some(kind) {
            self.menu = None;
            self.menu_devices.clear();
        } else {
            self.menu = Some(kind);
            self.load_menu(kind);
        }
    }

    fn close_menu(&mut self) -> bool {
        let was_open = self.menu.take().is_some();
        self.menu_devices.clear();
        self.device_error = None;
        was_open
    }

    /// 在清單點了某個裝置：設成預設，成功就收起清單，主音量與程式清單改讀新裝置。
    fn choose_device(&mut self, kind: DeviceKind, id: &str) {
        let already_default = self.menu_devices.iter().any(|d| d.id == id && d.is_default);
        if already_default {
            self.close_menu();
            return;
        }
        match audio::controller().set_default_device(kind, id) {
            Ok(()) => {
                self.close_menu();
                self.changed = true;
                self.load();
                if let Some(tx) = &self.cmd_tx {
                    let _ = tx.send(TrayCommand::AudioChanged);
                }
            }
            Err(e) => {
                self.device_error = Some(e.to_string());
                self.load_menu(kind);
            }
        }
    }

    fn set_value(&mut self, target: &VolumeTarget, value: f32) {
        let value = value.clamp(0.0, 1.0);
        self.changed = true;
        let result = match target {
            VolumeTarget::Master => audio::controller().set_master_volume(value).map(|()| {
                if let Some(master) = &mut self.master {
                    master.volume = value;
                }
            }),
            VolumeTarget::Session(id) => {
                audio::controller().set_session_volume(id, value).map(|()| {
                    if let Some(session) = self.sessions.iter_mut().find(|s| &s.id == id) {
                        session.volume = value;
                    }
                })
            }
        };
        if let Err(e) = result {
            self.error = Some(e.to_string());
        }
    }

    fn current_value(&self, target: &VolumeTarget) -> Option<f32> {
        match target {
            VolumeTarget::Master => self.master.as_ref().map(|m| m.volume),
            VolumeTarget::Session(id) => {
                self.sessions.iter().find(|s| &s.id == id).map(|s| s.volume)
            }
        }
    }

    /// 把目前值寫進設定（主音量／該程式的預設音量）。
    fn persist_value(&self, target: &VolumeTarget) {
        match target {
            VolumeTarget::Master => {
                if let Some(volume) = self.master.as_ref().map(|m| m.volume) {
                    persist(&self.cmd_tx, |s| s.master_volume = Some(volume));
                }
            }
            VolumeTarget::Session(id) => {
                if let Some(session) = self.sessions.iter().find(|s| &s.id == id) {
                    let (name, volume) = (session.process_name.clone(), session.volume);
                    persist(&self.cmd_tx, |s| {
                        s.session_volumes.insert(name, volume);
                    });
                }
            }
        }
    }

    fn wheel(&mut self, target: VolumeTarget, direction: i32) {
        if direction == 0 {
            return;
        }
        if let Some(current) = self.current_value(&target) {
            self.set_value(&target, current + WHEEL_STEP * direction as f32);
            self.persist_value(&target);
        }
    }

    fn toggle_mute(&mut self, target: &VolumeTarget) {
        let result = match target {
            VolumeTarget::Master => match &self.master {
                Some(master) => audio::controller().set_master_mute(!master.muted),
                None => return,
            },
            VolumeTarget::Session(id) => {
                let Some(session) = self.sessions.iter().find(|s| &s.id == id) else {
                    return;
                };
                let (name, next) = (session.process_name.clone(), !session.muted);
                let result = audio::controller().set_session_mute(id, next);
                if result.is_ok() {
                    // 跟主視窗一樣記住該程式的靜音狀態，新出現的工作階段會自動套用。
                    persist(&self.cmd_tx, |s| {
                        s.process_muted.insert(name, next);
                    });
                }
                result
            }
        };
        match result {
            Ok(()) => self.load(),
            Err(e) => self.error = Some(e.to_string()),
        }
        if let Some(tx) = &self.cmd_tx {
            let _ = tx.send(TrayCommand::AudioChanged);
        }
    }

    fn end_drag(&mut self) {
        if let Some(target) = self.drag.take() {
            self.persist_value(&target);
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn render_row(
        &self,
        target: VolumeTarget,
        key: String,
        name: String,
        badge: Div,
        volume: f32,
        muted: bool,
        cx: &mut Context<Self>,
    ) -> Div {
        let palette = self.palette;
        let mute_target = target.clone();
        let down_target = target.clone();
        let wheel_target = target;
        let icon = icon_button(format!("{key}-icon"), badge, palette).on_click(cx.listener(
            move |this, _, _, cx| {
                this.toggle_mute(&mute_target);
                cx.notify();
            },
        ));
        let control = slider(
            format!("{key}-slider"),
            volume,
            !muted,
            palette,
            cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                let fraction = fraction_from_x(event.position.x, window.bounds().size.width);
                this.set_value(&down_target, fraction);
                this.drag = Some(down_target.clone());
                cx.notify();
            }),
            cx.listener(move |this, event: &ScrollEvent, _, cx| {
                this.wheel(wheel_target.clone(), wheel_direction(&event.delta));
                cx.stop_propagation();
                cx.notify();
            }),
        );
        let value = div()
            .text_color(if muted { palette.subtext } else { palette.text })
            .child(format!("{}", (volume * 100.0).round() as u32));
        row(icon, name, control, value, palette)
    }
}

impl VolumeFlyout {
    /// 「輸出／輸入」那一行：圖示、目前裝置名稱、展開箭頭；整行都可以點。
    fn render_picker(&self, kind: DeviceKind, cx: &mut Context<Self>) -> Stateful<Div> {
        let palette = self.palette;
        let open = self.menu == Some(kind);
        let (icon, label, current, key) = match kind {
            DeviceKind::Output => (Icon::Speaker, "輸出", &self.output, "output"),
            DeviceKind::Input => (Icon::Microphone, "輸入", &self.input, "input"),
        };
        let (name, name_color) = match current {
            Some(device) => (device.name.clone(), palette.text),
            None => (format!("沒有{label}裝置"), palette.subtext),
        };
        let chevron = if open {
            Icon::ChevronUp
        } else {
            Icon::ChevronDown
        };
        div()
            .id(format!("picker-{key}"))
            .flex()
            .flex_row()
            .flex_none()
            .items_center()
            .gap(px(GAP))
            .h(px(PICKER_H))
            .w_full()
            .rounded_md()
            .cursor_pointer()
            .when(open, |line| line.bg(palette.hover))
            .hover(move |style| style.bg(palette.hover))
            .child(
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .justify_center()
                    .w(px(ICON_W))
                    .child(icon.render(palette.text).text_base()),
            )
            .child(
                div()
                    .flex_none()
                    .text_xs()
                    .text_color(palette.subtext)
                    .child(label),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .text_sm()
                    .text_color(name_color)
                    .truncate()
                    .child(name),
            )
            .child(
                div()
                    .flex()
                    .flex_none()
                    .justify_center()
                    .w(px(VALUE_W))
                    .child(chevron.render(palette.subtext).text_xs()),
            )
            .on_click(cx.listener(move |this, _, window, cx| {
                this.toggle_menu(kind);
                this.relayout(window, cx);
            }))
    }

    /// 展開的裝置清單：每個啟用中的裝置一行，目前的預設打勾，點了就切換。
    fn render_menu(&self, kind: DeviceKind, cx: &mut Context<Self>) -> Div {
        let palette = self.palette;
        let label = match kind {
            DeviceKind::Output => "輸出",
            DeviceKind::Input => "輸入",
        };
        let mut menu = div().flex().flex_col().flex_none().w_full();
        let message_line = |text: String| {
            div()
                .flex()
                .items_center()
                .h(px(MENU_ITEM_H))
                .pl(px(ICON_W + GAP))
                .text_xs()
                .text_color(palette.subtext)
                .truncate()
                .child(text)
        };
        if self.menu_devices.is_empty() {
            menu = menu.child(message_line(format!("找不到啟用中的{label}裝置")));
        }
        for (index, device) in self.menu_devices.iter().enumerate() {
            let id = device.id.clone();
            let check = if device.is_default {
                Icon::Check.render(palette.accent).text_sm()
            } else {
                div()
            };
            menu = menu.child(
                div()
                    .id(format!("device-{label}-{index}"))
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(GAP))
                    .h(px(MENU_ITEM_H))
                    .w_full()
                    .rounded_md()
                    .cursor_pointer()
                    .hover(move |style| style.bg(palette.hover))
                    .child(
                        div()
                            .flex()
                            .flex_none()
                            .justify_center()
                            .w(px(ICON_W))
                            .child(check),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_sm()
                            .text_color(if device.is_default {
                                palette.accent
                            } else {
                                palette.text
                            })
                            .truncate()
                            .child(device.name.clone()),
                    )
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.choose_device(kind, &id);
                        this.relayout(window, cx);
                    })),
            );
        }
        if let Some(error) = self.device_error.clone() {
            menu = menu.child(message_line(error));
        }
        menu
    }
}

impl Drop for VolumeFlyout {
    fn drop(&mut self) {
        // 面板收起：有改過音量就讓主視窗（若開著）重讀一次，畫面才不會停在舊值。
        if self.changed
            && let Some(tx) = &self.cmd_tx
        {
            let _ = tx.send(TrayCommand::AudioChanged);
        }
    }
}

impl Render for VolumeFlyout {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = self.palette;
        let mut root = panel(palette)
            .id("volume-flyout")
            .track_focus(&self.focus)
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                if event.keystroke.key == "escape" {
                    // 清單開著時先收清單，再按一次才收面板。
                    if this.close_menu() {
                        this.relayout(window, cx);
                    } else {
                        window.remove_window();
                    }
                }
            }))
            .on_mouse_move(cx.listener(|this, event: &MouseMoveEvent, window, cx| {
                if let Some(target) = this.drag.clone() {
                    let fraction = fraction_from_x(event.position.x, window.bounds().size.width);
                    this.set_value(&target, fraction);
                    cx.notify();
                }
            }))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, _: &MouseUpEvent, _, cx| {
                    this.end_drag();
                    cx.notify();
                }),
            )
            .on_mouse_up_out(
                MouseButton::Left,
                cx.listener(|this, _: &MouseUpEvent, _, cx| {
                    this.end_drag();
                    cx.notify();
                }),
            )
            .child(header(
                "音量",
                settings_button(
                    "volume-settings",
                    palette,
                    self.cmd_tx.clone(),
                    TrayCommand::ShowWindow,
                    cx,
                ),
                palette,
            ));

        for kind in [DeviceKind::Output, DeviceKind::Input] {
            root = root.child(self.render_picker(kind, cx));
            if self.menu == Some(kind) {
                root = root.child(self.render_menu(kind, cx));
            }
        }

        if let Some(master) = self.master.clone() {
            let icon = if master.muted {
                Icon::Mute
            } else {
                Icon::Volume(master.volume)
            };
            root = root.child(self.render_row(
                VolumeTarget::Master,
                "master".to_string(),
                // 裝置名稱已經顯示在上面的「輸出」那一行。
                "主音量".to_string(),
                icon.render(palette.text).text_lg(),
                master.volume,
                master.muted,
                cx,
            ));
        }
        root = root.child(divider(palette));

        let mut list = div()
            .id("sessions")
            .flex()
            .flex_col()
            .flex_1()
            .overflow_y_scroll();
        if self.sessions.is_empty() {
            let message = self
                .error
                .clone()
                .unwrap_or_else(|| "目前沒有程式在播放聲音".to_string());
            list = list.child(
                div()
                    .h(px(EMPTY_H))
                    .flex()
                    .items_center()
                    .text_sm()
                    .text_color(palette.subtext)
                    .child(message),
            );
        }
        for session in self.sessions.clone() {
            let name = if session.is_system_sounds {
                "系統音效".to_string()
            } else {
                session.name.clone()
            };
            let badge = if session.is_system_sounds {
                Icon::Volume(1.0)
                    .render(if session.muted {
                        palette.subtext
                    } else {
                        palette.text
                    })
                    .text_base()
            } else {
                let color = if session.muted {
                    palette.disabled
                } else {
                    badge_color(&session.process_name)
                };
                div()
                    .flex()
                    .items_center()
                    .justify_center()
                    .size(px(24.))
                    .rounded_md()
                    .bg(color)
                    .text_xs()
                    .text_color(rgb(0xffffff))
                    .child(initial(&session.name))
            };
            let badge = if session.muted && !session.is_system_sounds {
                // 靜音時在字母旁疊一個靜音符號，跟 EarTrumpet 一樣一眼看得出來。
                div().relative().child(badge).child(
                    div()
                        .absolute()
                        .right(px(-6.))
                        .bottom(px(-6.))
                        .child(Icon::Mute.render(palette.text).text_xs()),
                )
            } else {
                badge
            };
            list = list.child(self.render_row(
                VolumeTarget::Session(session.id.clone()),
                format!("session-{}", session.id),
                name,
                badge,
                session.volume,
                session.muted,
                cx,
            ));
        }
        root.child(list)
    }
}

// ---------- 亮度面板（Twinkle Tray 風格） ----------

/// 上次讀到的螢幕清單：DDC/CI 讀取慢（每台數十～上百毫秒），
/// 面板打開時先顯示快取，背景重讀完再更新。
fn monitor_cache() -> &'static Mutex<Vec<Monitor>> {
    static CACHE: OnceLock<Mutex<Vec<Monitor>>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(Vec::new()))
}

/// 上次讀到的顯示方式（面板打開時先顯示，背景重讀完再更新）。
fn projection_cache() -> &'static Mutex<Option<Projection>> {
    static CACHE: OnceLock<Mutex<Option<Projection>>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(None))
}

/// 背景寫亮度：拖曳時每次滑鼠移動都會送值，這裡只套用每台螢幕最新的值，
/// DDC/CI 寫入慢也不會卡住畫面。
fn brightness_writer() -> &'static Mutex<mpsc::Sender<(String, u32)>> {
    static WRITER: OnceLock<Mutex<mpsc::Sender<(String, u32)>>> = OnceLock::new();
    WRITER.get_or_init(|| {
        let (tx, rx) = mpsc::channel::<(String, u32)>();
        std::thread::spawn(move || {
            // WMI（內建螢幕）要 COM。
            crate::com::ensure();
            while let Ok(first) = rx.recv() {
                let mut pending: HashMap<String, u32> = HashMap::new();
                pending.insert(first.0, first.1);
                while let Ok((id, value)) = rx.try_recv() {
                    pending.insert(id, value);
                }
                let controller = display::controller();
                for (id, value) in pending {
                    let _ = controller.set_brightness(&id, value);
                }
            }
        });
        Mutex::new(tx)
    })
}

pub struct DisplayFlyout {
    monitors: Vec<Monitor>,
    /// 接了幾台螢幕、目前的顯示方式（還沒讀到是 `None`）。
    projection: Option<Projection>,
    /// 正在切換成哪一種顯示方式（切換要一兩秒，期間按鈕不能再點）。
    switching: Option<ProjectionMode>,
    /// 切換顯示方式失敗的訊息，顯示在按鈕下面。
    mode_error: Option<String>,
    loading: bool,
    error: Option<String>,
    drag: Option<String>,
    /// 這次打開面板有沒有改過亮度（收起時通知主視窗重讀）。
    changed: bool,
    settings: Settings,
    palette: Palette,
    anchor: Option<(i32, i32)>,
    height: f32,
    cmd_tx: Option<mpsc::Sender<TrayCommand>>,
    focus: FocusHandle,
    _activation: Subscription,
}

impl DisplayFlyout {
    fn new(
        window: &mut Window,
        cx: &mut Context<Self>,
        flyouts: SharedFlyouts,
        anchor: Option<(i32, i32)>,
        cmd_tx: Option<mpsc::Sender<TrayCommand>>,
    ) -> Self {
        // 亮度不會被別的程式頻繁改動，不用每秒重讀（DDC/CI 也慢）。
        let (focus, activation) =
            setup_common(window, cx, flyouts, FlyoutKind::Display, |_, _, _| {});
        let monitors = monitor_cache()
            .lock()
            .map(|m| m.clone())
            .unwrap_or_default();
        let projection = projection_cache().lock().ok().and_then(|p| *p);
        let mut view = Self {
            loading: monitors.is_empty(),
            monitors,
            projection,
            switching: None,
            mode_error: None,
            error: None,
            drag: None,
            changed: false,
            settings: settings::load(),
            palette: Palette::current(),
            anchor,
            height: 0.0,
            cmd_tx,
            focus,
            _activation: activation,
        };
        view.height = view.desired_height();
        place(window, cx, anchor, view.height);
        view.reload(window, cx);
        view
    }

    /// 接了兩台以上螢幕才顯示「顯示方式」那一區。
    fn show_modes(&self) -> bool {
        self.projection.is_some_and(|p| p.is_multi())
    }

    fn desired_height(&self) -> f32 {
        let list = if self.monitors.is_empty() {
            EMPTY_H
        } else {
            self.monitors.len() as f32 * ROW_H
        };
        let modes = if self.show_modes() {
            let message = if self.mode_error.is_some() {
                MENU_ITEM_H
            } else {
                0.0
            };
            MODE_LABEL_H + MODE_TILE_H + message + DIVIDER_H
        } else {
            0.0
        };
        PAD / 2.0 + HEADER_H + modes + list + DIVIDER_H + FOOTER_H + PAD + 2.0
    }

    /// 內容高度變了就重新調整面板大小。
    fn relayout(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let height = self.desired_height();
        if (height - self.height).abs() > 0.5 {
            self.height = height;
            place(window, cx, self.anchor, height);
        }
        cx.notify();
    }

    /// 背景重讀螢幕清單、亮度與顯示方式，讀完更新畫面與快取。
    fn reload(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let task = cx.background_executor().spawn(async move {
            let controller = display::controller();
            (controller.monitors(), controller.projection())
        });
        cx.spawn_in(window, async move |this, cx| {
            let (result, projection) = task.await;
            let _ = this.update_in(cx, |view, window, cx| {
                view.loading = false;
                // 讀不到顯示方式就不顯示那一區（不當成錯誤，亮度照常可以調）。
                let projection = projection.ok();
                if let Ok(mut cache) = projection_cache().lock() {
                    *cache = projection;
                }
                if view.switching.is_none() {
                    view.projection = projection;
                }
                match result {
                    Ok(monitors) => {
                        if let Ok(mut cache) = monitor_cache().lock() {
                            *cache = monitors.clone();
                        }
                        // 拖曳中不要蓋掉正在調的值。
                        if view.drag.is_none() {
                            view.monitors = monitors;
                        }
                        view.error = None;
                    }
                    Err(e) => view.error = Some(e.to_string()),
                }
                view.relayout(window, cx);
            });
        })
        .detach();
    }

    /// 點了某個顯示方式：在背景呼叫 `SetDisplayConfig`（螢幕會黑一下、要一兩秒），
    /// 切完重讀螢幕清單（螢幕組合變了，名稱與編號都可能變）。
    fn choose_mode(&mut self, mode: ProjectionMode, window: &mut Window, cx: &mut Context<Self>) {
        if self.switching.is_some() || self.projection.and_then(|p| p.mode) == Some(mode) {
            return;
        }
        self.switching = Some(mode);
        self.mode_error = None;
        self.changed = true;
        let task = cx
            .background_executor()
            .spawn(async move { display::controller().set_projection(mode) });
        cx.spawn_in(window, async move |this, cx| {
            let result = task.await;
            let _ = this.update_in(cx, |view, window, cx| {
                view.switching = None;
                match result {
                    Ok(()) => {
                        if let Some(projection) = &mut view.projection {
                            projection.mode = Some(mode);
                        }
                    }
                    Err(e) => view.mode_error = Some(e.to_string()),
                }
                // 螢幕組合變了，面板原本貼的那台螢幕可能不在了：強制重新定位一次。
                view.height = 0.0;
                view.relayout(window, cx);
                view.reload(window, cx);
            });
        })
        .detach();
        self.relayout(window, cx);
    }

    fn set_percent(&mut self, id: &str, percent: u32) {
        let percent = settings::clamp_monitor(&self.settings, id, percent);
        if let Some(monitor) = self.monitors.iter_mut().find(|m| m.id == id) {
            if !monitor.adjustable() {
                return;
            }
            monitor.brightness = percent * monitor.max_brightness / 100;
        }
        self.changed = true;
        if let Ok(tx) = brightness_writer().lock() {
            let _ = tx.send((id.to_string(), percent));
        }
        if let Ok(mut cache) = monitor_cache().lock()
            && let Some(cached) = cache.iter_mut().find(|m| m.id == id)
        {
            cached.brightness = percent * cached.max_brightness / 100;
        }
    }

    fn persist_value(&mut self, id: &str) {
        let Some(percent) = self
            .monitors
            .iter()
            .find(|m| m.id == id)
            .map(Monitor::brightness_percent)
        else {
            return;
        };
        let id = id.to_string();
        persist(&self.cmd_tx, |s| {
            s.monitor_brightness.insert(id, percent);
        });
        self.settings = settings::load();
    }

    fn wheel(&mut self, id: &str, direction: i32) {
        if direction == 0 {
            return;
        }
        let Some(current) = self
            .monitors
            .iter()
            .find(|m| m.id == id)
            .map(Monitor::brightness_percent)
        else {
            return;
        };
        let step = (WHEEL_STEP * 100.0) as i32;
        let next = (current as i32 + step * direction).clamp(0, 100) as u32;
        self.set_percent(id, next);
        self.persist_value(id);
    }

    fn end_drag(&mut self) {
        if let Some(id) = self.drag.take() {
            self.persist_value(&id);
        }
    }
}

impl DisplayFlyout {
    /// 「顯示方式」小標題＋四個並排的按鈕（跟 Win+P 一樣的順序與字），目前的反白。
    fn render_modes(&self, projection: Projection, cx: &mut Context<Self>) -> Div {
        let palette = self.palette;
        let busy = self.switching.is_some();
        let mut tiles = div()
            .flex()
            .flex_row()
            .flex_none()
            .gap(px(MODE_GAP))
            .h(px(MODE_TILE_H))
            .w_full();
        for (index, mode) in ProjectionMode::ALL.into_iter().enumerate() {
            let current = projection.mode == Some(mode);
            let pending = self.switching == Some(mode);
            let (bg, fg) = if current || pending {
                (palette.accent, rgb(0xffffff))
            } else {
                (palette.hover, palette.text)
            };
            let tile = div()
                .id(format!("mode-{index}"))
                .flex()
                .flex_1()
                .min_w_0()
                .items_center()
                .justify_center()
                .h_full()
                .rounded_md()
                .bg(bg)
                .text_xs()
                .text_color(fg)
                .truncate()
                .child(if pending {
                    "切換中…"
                } else {
                    mode.label()
                });
            let tile = if busy || current {
                tile
            } else {
                tile.cursor_pointer()
                    .hover(move |style| style.bg(palette.border))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.choose_mode(mode, window, cx);
                    }))
            };
            tiles = tiles.child(tile);
        }
        let mut section = div()
            .flex()
            .flex_col()
            .flex_none()
            .w_full()
            .child(
                div()
                    .flex()
                    .items_center()
                    .h(px(MODE_LABEL_H))
                    .text_xs()
                    .text_color(palette.subtext)
                    .child("顯示方式"),
            )
            .child(tiles);
        if let Some(error) = self.mode_error.clone() {
            section = section.child(
                div()
                    .flex()
                    .items_center()
                    .h(px(MENU_ITEM_H))
                    .text_xs()
                    .text_color(palette.subtext)
                    .truncate()
                    .child(error),
            );
        }
        section.child(divider(palette))
    }

    /// 最下面一行「更多顯示設定」：開 Windows 的「顯示器」設定頁並收起面板。
    fn render_more(&self, cx: &mut Context<Self>) -> Stateful<Div> {
        let palette = self.palette;
        div()
            .id("display-more")
            .flex()
            .flex_row()
            .flex_none()
            .items_center()
            .gap(px(GAP))
            .h(px(FOOTER_H))
            .w_full()
            .rounded_md()
            .cursor_pointer()
            .hover(move |style| style.bg(palette.hover))
            .child(
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .justify_center()
                    .w(px(ICON_W))
                    .child(Icon::OpenInNew.render(palette.subtext).text_sm()),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .text_sm()
                    .text_color(palette.text)
                    .child("更多顯示設定"),
            )
            .on_click(cx.listener(|_, _, window, _| {
                crate::tray::open_uri("ms-settings:display");
                window.remove_window();
            }))
    }
}

impl Drop for DisplayFlyout {
    fn drop(&mut self) {
        if self.changed
            && let Some(tx) = &self.cmd_tx
        {
            let _ = tx.send(TrayCommand::Refresh);
        }
    }
}

impl Render for DisplayFlyout {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = self.palette;
        let mut root = panel(palette)
            .id("display-flyout")
            .track_focus(&self.focus)
            .on_key_down(cx.listener(|_, event: &KeyDownEvent, window, _| {
                if event.keystroke.key == "escape" {
                    window.remove_window();
                }
            }))
            .on_mouse_move(cx.listener(|this, event: &MouseMoveEvent, window, cx| {
                if let Some(id) = this.drag.clone() {
                    let fraction = fraction_from_x(event.position.x, window.bounds().size.width);
                    this.set_percent(&id, (fraction * 100.0).round() as u32);
                    cx.notify();
                }
            }))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, _: &MouseUpEvent, _, cx| {
                    this.end_drag();
                    cx.notify();
                }),
            )
            .on_mouse_up_out(
                MouseButton::Left,
                cx.listener(|this, _: &MouseUpEvent, _, cx| {
                    this.end_drag();
                    cx.notify();
                }),
            )
            .child(header(
                "螢幕",
                settings_button(
                    "display-settings",
                    palette,
                    self.cmd_tx.clone(),
                    TrayCommand::ShowWindow,
                    cx,
                ),
                palette,
            ));
        if let Some(projection) = self.projection.filter(|p| p.is_multi()) {
            root = root.child(self.render_modes(projection, cx));
        }

        let mut list = div()
            .id("monitors")
            .flex()
            .flex_col()
            .flex_1()
            .overflow_y_scroll();
        if self.monitors.is_empty() {
            let message = if self.loading {
                "正在讀取螢幕…".to_string()
            } else {
                self.error
                    .clone()
                    .unwrap_or_else(|| "找不到螢幕".to_string())
            };
            list = list.child(
                div()
                    .h(px(EMPTY_H))
                    .flex()
                    .items_center()
                    .text_sm()
                    .text_color(palette.subtext)
                    .child(message),
            );
        }
        // 多台螢幕、而且只有一台是主螢幕時才標（同步顯示時好幾台都算主螢幕，標了沒意義）。
        let show_primary =
            self.monitors.len() > 1 && self.monitors.iter().filter(|m| m.primary).count() == 1;
        for monitor in self.monitors.clone() {
            let adjustable = monitor.adjustable();
            let percent = monitor.brightness_percent();
            let key = format!("monitor-{}", monitor.id);
            let icon = icon_slot(
                format!("{key}-icon"),
                Icon::Brightness.render(palette.text).text_lg(),
            );
            let down_id = monitor.id.clone();
            let wheel_id = monitor.id.clone();
            let control = if adjustable {
                slider(
                    format!("{key}-slider"),
                    percent as f32 / 100.0,
                    true,
                    palette,
                    cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                        let fraction =
                            fraction_from_x(event.position.x, window.bounds().size.width);
                        this.set_percent(&down_id, (fraction * 100.0).round() as u32);
                        this.drag = Some(down_id.clone());
                        cx.notify();
                    }),
                    cx.listener(move |this, event: &ScrollEvent, _, cx| {
                        this.wheel(&wheel_id, wheel_direction(&event.delta));
                        cx.stop_propagation();
                        cx.notify();
                    }),
                )
            } else {
                div()
                    .id(format!("{key}-unsupported"))
                    .h(px(24.))
                    .flex()
                    .items_center()
                    .text_xs()
                    .text_color(palette.subtext)
                    .child("這台螢幕不支援調整亮度（DDC/CI、WMI 都不行）".to_string())
            };
            let value = div().text_color(palette.text).child(if adjustable {
                format!("{percent}")
            } else {
                "—".to_string()
            });
            let name = if show_primary && monitor.primary {
                format!("{} · 主螢幕", monitor.name)
            } else {
                monitor.name.clone()
            };
            list = list.child(row(icon, name, control, value, palette));
        }
        root.child(list)
            .child(divider(palette))
            .child(self.render_more(cx))
    }
}

// ---------- Windows 原生定位 ----------

#[cfg(windows)]
mod native {
    use gpui::Window;
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    use windows::Win32::Foundation::{HWND, POINT, RECT};
    use windows::Win32::Graphics::Dwm::{
        DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_ROUND, DwmSetWindowAttribute,
    };
    use windows::Win32::Graphics::Gdi::{
        ClientToScreen, GetMonitorInfoW, MONITOR_DEFAULTTOPRIMARY, MONITORINFO, MonitorFromPoint,
    };
    use windows::Win32::System::Threading::{AttachThreadInput, GetCurrentThreadId};
    use windows::Win32::UI::HiDpi::{GetDpiForMonitor, GetDpiForWindow, MDT_EFFECTIVE_DPI};
    use windows::Win32::UI::Input::KeyboardAndMouse::{
        GetAsyncKeyState, INPUT, INPUT_MOUSE, SendInput, VK_LBUTTON, VK_LWIN, VK_MBUTTON, VK_MENU,
        VK_RBUTTON, VK_RWIN, VK_XBUTTON1, VK_XBUTTON2,
    };
    use windows::Win32::UI::Shell::{
        ABE_BOTTOM, ABE_LEFT, ABE_RIGHT, ABE_TOP, ABM_GETTASKBARPOS, APPBARDATA, SHAppBarMessage,
    };
    use windows::Win32::UI::WindowsAndMessaging::{
        GA_ROOT, GetAncestor, GetClientRect, GetCursorPos, GetForegroundWindow, GetWindowRect,
        GetWindowThreadProcessId, HWND_TOPMOST, SWP_SHOWWINDOW, SetForegroundWindow, SetWindowPos,
        WindowFromPoint,
    };

    use super::SCREEN_MARGIN;

    fn hwnd(window: &Window) -> Option<HWND> {
        let handle = HasWindowHandle::window_handle(window).ok()?;
        match handle.as_raw() {
            RawWindowHandle::Win32(h) => Some(HWND(h.hwnd.get() as *mut std::ffi::c_void)),
            _ => None,
        }
    }

    /// 視窗四邊看不見的框（左、上、右、下，實體像素）：Windows 的彈出視窗外圍有一圈
    /// 透明的框，內容區比 `SetWindowPos` 給的大小小一圈，不補回來面板最下面會被切掉幾像素。
    unsafe fn frame(hwnd: HWND) -> [i32; 4] {
        let (mut outer, mut inner) = (RECT::default(), RECT::default());
        let mut origin = POINT::default();
        unsafe {
            if GetWindowRect(hwnd, &mut outer).is_err()
                || GetClientRect(hwnd, &mut inner).is_err()
                || !ClientToScreen(hwnd, &mut origin).as_bool()
            {
                return [0; 4];
            }
        }
        [
            origin.x - outer.left,
            origin.y - outer.top,
            outer.right - origin.x - inner.right,
            outer.bottom - origin.y - inner.bottom,
        ]
        .map(|edge| edge.max(0))
    }

    /// 移動視窗，讓內容區（不含看不見的框）剛好是這個位置與大小。
    unsafe fn move_to(hwnd: HWND, x: i32, y: i32, w: i32, h: i32) -> windows::core::Result<()> {
        unsafe {
            let [left, top, right, bottom] = frame(hwnd);
            SetWindowPos(
                hwnd,
                Some(HWND_TOPMOST),
                x - left,
                y - top,
                w + left + right,
                h + top + bottom,
                SWP_SHOWWINDOW,
            )
        }
    }

    /// 依點擊位置所在螢幕的工作區（扣掉工作列）把面板放到靠工作列的角落，
    /// 設成最上層並拿到前景（才收得到「失去焦點」來自動收起）。
    pub fn place(window: &Window, anchor: Option<(i32, i32)>, width: f32, height: f32) -> bool {
        let Some(hwnd) = hwnd(window) else {
            return false;
        };
        unsafe {
            let point = match anchor {
                Some((x, y)) => POINT { x, y },
                None => {
                    let mut p = POINT::default();
                    let _ = GetCursorPos(&mut p);
                    p
                }
            };
            let monitor = MonitorFromPoint(point, MONITOR_DEFAULTTOPRIMARY);
            let mut info = MONITORINFO {
                cbSize: std::mem::size_of::<MONITORINFO>() as u32,
                ..Default::default()
            };
            if !GetMonitorInfoW(monitor, &mut info).as_bool() {
                return false;
            }
            let (mut dpi_x, mut dpi_y) = (96u32, 96u32);
            if GetDpiForMonitor(monitor, MDT_EFFECTIVE_DPI, &mut dpi_x, &mut dpi_y).is_err() {
                dpi_x = 96;
            }
            let scale = dpi_x as f32 / 96.0;
            let full = info.rcMonitor;
            let work = info.rcWork;
            let margin = (SCREEN_MARGIN * scale).round() as i32;
            let w = (width * scale).round() as i32;
            let max_h = (work.bottom - work.top) - 2 * margin;
            let h = ((height * scale).round() as i32).min(max_h.max(1));
            // 工作列在哪一邊：工作區比整個螢幕少掉的那一邊。
            // 自動隱藏時工作區等於整個螢幕，看不出來；以前一律當成在下面，
            // 工作列放上面或左邊的人，面板會跑到離圖示最遠的右下角。
            let (left_edge, top_edge) = if work == full {
                match auto_hide_edge(&full) {
                    Some(edge) => (edge == ABE_LEFT, edge == ABE_TOP),
                    None => (false, false),
                }
            } else {
                (work.left > full.left, work.top > full.top)
            };
            let x = if left_edge {
                work.left + margin
            } else {
                work.right - w - margin
            };
            let y = if top_edge {
                work.top + margin
            } else {
                work.bottom - h - margin
            };
            let dpi_changes = GetDpiForWindow(hwnd) != dpi_x;
            if move_to(hwnd, x, y, w, h).is_err() {
                return false;
            }
            // 面板上次開在另一個 DPI 的螢幕時，搬過來會觸發 WM_DPICHANGED，
            // 視窗框架照系統建議的矩形再移一次，面板就偏離角落或大小不對。
            // 原本的 DPI 跟目標螢幕不一樣時，換完 DPI 後再放一次（框的粗細也跟著 DPI 變）。
            if dpi_changes {
                let _ = move_to(hwnd, x, y, w, h);
            }
            // Win11 圓角（Win10 不支援，失敗就算了）。
            let corner = DWMWCP_ROUND;
            let _ = DwmSetWindowAttribute(
                hwnd,
                DWMWA_WINDOW_CORNER_PREFERENCE,
                &corner as *const _ as *const std::ffi::c_void,
                std::mem::size_of_val(&corner) as u32,
            );
            bring_to_front(hwnd);
        }
        true
    }

    /// 自動隱藏的工作列在這個螢幕的哪一邊（不在這個螢幕上就回傳 None）。
    fn auto_hide_edge(monitor: &windows::Win32::Foundation::RECT) -> Option<u32> {
        let mut data = APPBARDATA {
            cbSize: std::mem::size_of::<APPBARDATA>() as u32,
            ..Default::default()
        };
        if unsafe { SHAppBarMessage(ABM_GETTASKBARPOS, &mut data) } == 0 {
            return None;
        }
        let bar = data.rc;
        let inside = bar.left < monitor.right
            && bar.right > monitor.left
            && bar.top < monitor.bottom
            && bar.bottom > monitor.top;
        let edge = data.uEdge;
        (inside && [ABE_LEFT, ABE_TOP, ABE_RIGHT, ABE_BOTTOM].contains(&edge)).then_some(edge)
    }

    /// 記住打開面板時游標的位置，用來判斷之後使用者有沒有自己點到別的地方。
    pub struct PressTracker {
        cursor: Option<POINT>,
    }

    impl PressTracker {
        pub fn start() -> Self {
            // 清掉「按過」的紀錄（打開面板的那一下），之後查到的才是面板打開後按的。
            let _ = pressed();
            Self { cursor: cursor() }
        }

        /// 前景換成別的視窗，是不是使用者自己做的：正按著（或剛按過）滑鼠、Alt、Win，
        /// 或游標已經移到現在的前景視窗上。只看按鍵不夠：「剛按過」的紀錄是全系統共用的，
        /// 別的程式先查過就沒了。
        pub fn user_left(&self, window: &Window) -> bool {
            if pressed() {
                return true;
            }
            let (Some(start), Some(now)) = (self.cursor, cursor()) else {
                return false;
            };
            let moved = (now.x - start.x).abs().max((now.y - start.y).abs()) > MOVED_PX;
            let under = unsafe { GetAncestor(WindowFromPoint(now), GA_ROOT) };
            moved
                && !under.is_invalid()
                && hwnd(window) != Some(under)
                && under == unsafe { GetForegroundWindow() }
        }
    }

    /// 點按鈕時手抖一下不算移開（實體像素）。
    const MOVED_PX: i32 = 12;

    fn cursor() -> Option<POINT> {
        let mut point = POINT::default();
        unsafe { GetCursorPos(&mut point) }.is_ok().then_some(point)
    }

    /// 正按著、或上次呼叫之後按過會換視窗的鍵（滑鼠鍵、Alt、Win）。
    fn pressed() -> bool {
        let mut pressed = false;
        for key in [
            VK_LBUTTON,
            VK_RBUTTON,
            VK_MBUTTON,
            VK_XBUTTON1,
            VK_XBUTTON2,
            VK_MENU,
            VK_LWIN,
            VK_RWIN,
        ] {
            // 每個鍵都要問過，「按過」的紀錄才會全部清掉；不能一找到就停。
            pressed |= unsafe { GetAsyncKeyState(i32::from(key.0)) } != 0;
        }
        pressed
    }

    pub fn has_foreground() -> bool {
        !unsafe { GetForegroundWindow() }.is_invalid()
    }

    pub fn is_foreground(window: &Window) -> bool {
        hwnd(window).is_some_and(|hwnd| unsafe { GetForegroundWindow() } == hwnd)
    }

    /// 把前景拿回來。
    pub fn retake_focus(window: &Window) {
        if let Some(hwnd) = hwnd(window) {
            unsafe { bring_to_front(hwnd) };
        }
    }

    /// 把面板帶到前景，它才會在點別處時失去焦點而收起。使用者剛點了我們的按鈕或匣圖示，
    /// Windows 通常直接允許；別的視窗後來又搶到前景時就不允許了，這時送一個不會移動游標的
    /// 滑鼠輸入（PowerToys 也這樣做），讓 Windows 把我們當成剛收到輸入的程式，再試一次。
    ///
    /// 都不行才暫時把輸入佇列接到前景執行緒。能不接就不接：接上去之後兩邊共用焦點狀態，
    /// 還開著的 Windows 跳窗會馬上把前景搶回去（面板閃一下就收掉），有時面板還會收不到
    /// 失去焦點的通知（點外面收不起來）。
    unsafe fn bring_to_front(hwnd: HWND) {
        unsafe {
            let in_front = || GetForegroundWindow() == hwnd;
            if in_front() {
                return;
            }
            let _ = SetForegroundWindow(hwnd);
            if in_front() {
                return;
            }
            let nudge = INPUT {
                r#type: INPUT_MOUSE,
                ..Default::default()
            };
            SendInput(&[nudge], std::mem::size_of::<INPUT>() as i32);
            let _ = SetForegroundWindow(hwnd);
            if in_front() {
                return;
            }
            let foreground_thread = GetWindowThreadProcessId(GetForegroundWindow(), None);
            let current_thread = GetCurrentThreadId();
            if foreground_thread != 0 && foreground_thread != current_thread {
                let _ = AttachThreadInput(current_thread, foreground_thread, true);
                let _ = SetForegroundWindow(hwnd);
                let _ = AttachThreadInput(current_thread, foreground_thread, false);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fraction_maps_track_edges() {
        let width = px(PANEL_WIDTH);
        assert_eq!(fraction_from_x(px(TRACK_LEFT), width), 0.0);
        assert_eq!(fraction_from_x(px(PANEL_WIDTH - TRACK_RIGHT), width), 1.0);
        assert_eq!(fraction_from_x(px(0.), width), 0.0);
        assert_eq!(fraction_from_x(px(PANEL_WIDTH), width), 1.0);
        let middle = (TRACK_LEFT + PANEL_WIDTH - TRACK_RIGHT) / 2.0;
        assert!((fraction_from_x(px(middle), width) - 0.5).abs() < 1e-4);
    }

    #[test]
    fn focus_loss_right_after_opening_is_not_a_click_outside() {
        let opened = Instant::now();
        let soon = opened + Duration::from_millis(15);
        let later = opened + SETTLE_TIME;
        let watch = |was_active| FocusWatch {
            opened: Some(opened),
            was_active,
            retakes: 0,
        };
        // Windows 的跳窗把前景搶回去：拿回來。
        assert_eq!(watch(true).lost(soon, false), FocusLoss::Retake);
        // 使用者點了別的地方：馬上收起來，就算面板才剛打開。
        assert_eq!(watch(true).lost(soon, true), FocusLoss::Dismiss);
        // 開了一陣子之後失去焦點：收起來。
        assert_eq!(watch(true).lost(later, false), FocusLoss::Dismiss);
        // 還在建立中就被搶走，也要拿回來。
        assert_eq!(FocusWatch::default().lost(soon, false), FocusLoss::Retake);
        // 從來沒拿到過焦點：不要自己關掉。
        assert_eq!(watch(false).lost(later, false), FocusLoss::Ignore);
    }

    #[test]
    fn focus_is_not_fought_over_forever() {
        let now = Instant::now();
        let mut watch = FocusWatch {
            opened: Some(now),
            was_active: true,
            retakes: 0,
        };
        for _ in 0..MAX_RETAKES {
            assert_eq!(watch.lost(now, false), FocusLoss::Retake);
        }
        assert_eq!(watch.lost(now, false), FocusLoss::Dismiss);
    }

    #[test]
    fn initials_and_badge_colors_are_stable() {
        assert_eq!(initial("spotify.exe"), "S");
        assert_eq!(initial("  (x) chrome"), "X");
        assert_eq!(initial(""), "?");
        assert_eq!(badge_color("Chrome.exe"), badge_color("chrome.exe"));
    }

    #[test]
    fn wheel_direction_follows_sign() {
        assert_eq!(wheel_direction(&ScrollDelta::Lines(point(0.0, 1.0))), 1);
        assert_eq!(wheel_direction(&ScrollDelta::Lines(point(0.0, -3.0))), -1);
        assert_eq!(wheel_direction(&ScrollDelta::Lines(point(2.0, 0.0))), 0);
    }
}
