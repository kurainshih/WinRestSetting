//! Windows 11「設定」App 風格的介面元件（主視窗用）。
//!
//! 參考 Windows 11 設定頁的設計語言（WinUI 3 / Fluent）：
//! - 左側導覽清單：圖示＋文字，選取項目有淡底色與左邊強調色指示條。
//! - 右側頁面標題（28px 半粗體），子頁面用麵包屑「最佳化 › 桌面」。
//! - 每個設定是一張圓角卡片列：左邊圖示、標題、說明副標，右邊放開關／按鈕／箭頭。
//! - 相關卡片用群組標題分組，卡片之間留 4px。
//! - 可展開的卡片（像音效頁的「選擇播放音效的位置」），展開後子項目用細線分隔。
//! - 亮色／暗色跟著 Windows「應用程式模式」走（設定 → 個人化 → 色彩）。
//!
//! 這裡只放「長什麼樣子」的元件，點擊行為由 `ui.rs` 接上。

use gpui::{Div, FontWeight, Rgba, div, prelude::*, px, relative, rgb, rgba};

use crate::theme;

// ---------- 尺寸（邏輯像素，對照 WinUI 3 的預設值） ----------

/// 左側導覽清單寬度。
pub const NAV_WIDTH: f32 = 280.0;
/// 卡片圓角（WinUI ControlCornerRadius 是 4、OverlayCornerRadius 是 8；設定頁卡片看起來是 6 左右）。
pub const CARD_RADIUS: f32 = 6.0;
/// 卡片之間的間距。
pub const CARD_GAP: f32 = 4.0;
/// 卡片列的最小高度（單行標題時跟 Windows 11 一樣是 68 左右；有副標時自然撐高）。
pub const CARD_MIN_H: f32 = 64.0;
/// 卡片左右內距。
pub const CARD_PAD_X: f32 = 16.0;
/// 卡片左邊圖示寬度。
pub const CARD_ICON_W: f32 = 20.0;
/// 展開卡片裡子項目的左邊距（對齊上面標題文字：內距＋圖示＋間距）。
pub const CARD_INDENT: f32 = CARD_PAD_X + CARD_ICON_W + 16.0;
/// 卡片右邊滑桿寬度（音量、亮度）。
pub const SLIDER_W: f32 = 200.0;

// ---------- 配色 ----------

/// 一組 Windows 11 設定頁配色（亮色或暗色）。
#[derive(Clone, Copy)]
pub struct Theme {
    /// 視窗底色（設定頁是 Mica，這裡用不透明的近似色）。
    pub window: Rgba,
    /// 導覽項目選取時的底色、滑鼠移上去的底色。
    pub nav_selected: Rgba,
    pub nav_hover: Rgba,
    /// 卡片底色、滑鼠移上去的底色、邊框。
    pub card: Rgba,
    pub card_hover: Rgba,
    pub card_border: Rgba,
    /// 卡片內（展開後）子項目之間的分隔線。
    pub divider: Rgba,
    /// 主要文字、次要文字（副標）、第三層文字（提示）。
    pub text: Rgba,
    pub text_secondary: Rgba,
    pub text_tertiary: Rgba,
    /// 強調色（選取指示條、開關、滑桿、主要按鈕），以及強調色上面的文字。
    pub accent: Rgba,
    pub on_accent: Rgba,
    /// 一般按鈕底色、滑鼠移上去、邊框。
    pub control: Rgba,
    pub control_hover: Rgba,
    pub control_border: Rgba,
    /// 開關「關」的外框與圓點、滑桿軌道、滑桿把手外圈。
    pub strong_stroke: Rgba,
    pub slider_track: Rgba,
    pub slider_thumb: Rgba,
    /// 停用狀態（不能調的螢幕、靜音中的滑桿）。
    pub disabled: Rgba,
    /// 危險操作（刪除、確認執行）按鈕底色與文字。
    pub danger: Rgba,
    pub on_danger: Rgba,
    /// 警告文字（例如工作列網速放不下）。
    pub warning: Rgba,
    /// 錯誤／低電量文字。
    pub critical: Rgba,
}

impl Theme {
    /// 主視窗配色：跟著 Windows「應用程式模式」（不是工作列的系統模式）。
    pub fn app() -> Self {
        if theme::apps_use_light_theme() {
            Self::light()
        } else {
            Self::dark()
        }
    }

    pub fn light() -> Self {
        Self {
            window: rgb(0xf3f3f3),
            nav_selected: rgba(0x0000000f),
            nav_hover: rgba(0x00000009),
            card: rgb(0xfbfbfb),
            card_hover: rgb(0xf6f6f6),
            card_border: rgb(0xe5e5e5),
            divider: rgb(0xeaeaea),
            text: rgb(0x1b1b1b),
            text_secondary: rgb(0x5d5d5d),
            text_tertiary: rgb(0x8a8a8a),
            accent: rgb(0x005fb8),
            on_accent: rgb(0xffffff),
            control: rgb(0xffffff),
            control_hover: rgb(0xf9f9f9),
            control_border: rgb(0xd9d9d9),
            strong_stroke: rgb(0x8a8a8a),
            slider_track: rgb(0x8a8a8a),
            slider_thumb: rgb(0xffffff),
            disabled: rgb(0xc5c5c5),
            danger: rgb(0xc42b1c),
            on_danger: rgb(0xffffff),
            warning: rgb(0x9d5d00),
            critical: rgb(0xc42b1c),
        }
    }

    pub fn dark() -> Self {
        Self {
            window: rgb(0x202020),
            nav_selected: rgba(0xffffff0f),
            nav_hover: rgba(0xffffff0a),
            card: rgb(0x2b2b2b),
            card_hover: rgb(0x323232),
            card_border: rgb(0x1c1c1c),
            divider: rgb(0x1f1f1f),
            text: rgb(0xffffff),
            text_secondary: rgb(0xcfcfcf),
            text_tertiary: rgb(0x9d9d9d),
            accent: rgb(0x4cc2ff),
            on_accent: rgb(0x000000),
            control: rgb(0x373737),
            control_hover: rgb(0x3d3d3d),
            control_border: rgb(0x424242),
            strong_stroke: rgb(0x9a9a9a),
            slider_track: rgb(0x9a9a9a),
            slider_thumb: rgb(0x454545),
            disabled: rgb(0x5c5c5c),
            danger: rgb(0xc42b1c),
            on_danger: rgb(0xffffff),
            warning: rgb(0xfce100),
            critical: rgb(0xff99a4),
        }
    }
}

// ---------- 圖示字形 ----------

/// Windows 內建圖示字型（Win10／Win11 都有；Win11 設定頁用的 Segoe Fluent Icons 字碼相同）。
const ICON_FONT: &str = "Segoe MDL2 Assets";

/// 主視窗用到的圖示。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Glyph {
    Volume,
    Mute,
    Speaker,
    Brightness,
    Monitor,
    Settings,
    Speed,
    Battery,
    Repair,
    Minimize,
    Power,
    Globe,
    Clock,
    Apps,
    History,
    Cloud,
    Add,
    ChevronRight,
    ChevronDown,
    ChevronUp,
    Info,
    Warning,
    Shield,
    Personalize,
    Game,
    System,
    Mouse,
    Keyboard,
    Headphone,
    Controller,
    Device,
    Equalizer,
    Picture,
    Folder,
    ChevronLeft,
    ZoomIn,
    ZoomOut,
    Rotate,
    Fit,
    Thumbnails,
    FullScreen,
    ExitFullScreen,
}

impl Glyph {
    /// Windows 用 Segoe MDL2 Assets 的字碼；其他平台（開發預覽）用一般字元代替。
    pub fn text(self) -> &'static str {
        if cfg!(windows) {
            match self {
                Glyph::Volume => "\u{E767}",
                Glyph::Mute => "\u{E74F}",
                Glyph::Speaker => "\u{E7F5}",
                Glyph::Brightness => "\u{E706}",
                Glyph::Monitor => "\u{E7F4}",
                Glyph::Settings => "\u{E713}",
                Glyph::Speed => "\u{EC4A}",
                Glyph::Battery => "\u{E83F}",
                Glyph::Repair => "\u{E90F}",
                Glyph::Minimize => "\u{E921}",
                Glyph::Power => "\u{E7E8}",
                Glyph::Globe => "\u{E774}",
                Glyph::Clock => "\u{E823}",
                Glyph::Apps => "\u{E71D}",
                Glyph::History => "\u{E81C}",
                Glyph::Cloud => "\u{E753}",
                Glyph::Add => "\u{E710}",
                Glyph::ChevronRight => "\u{E76C}",
                Glyph::ChevronDown => "\u{E70D}",
                Glyph::ChevronUp => "\u{E70E}",
                Glyph::Info => "\u{E946}",
                Glyph::Warning => "\u{E7BA}",
                Glyph::Shield => "\u{EA18}",
                Glyph::Personalize => "\u{E771}",
                Glyph::Game => "\u{E7FC}",
                Glyph::System => "\u{E770}",
                Glyph::Mouse => "\u{E962}",
                Glyph::Keyboard => "\u{E765}",
                Glyph::Headphone => "\u{E7F6}",
                Glyph::Controller => "\u{E7FC}",
                Glyph::Device => "\u{E772}",
                Glyph::Equalizer => "\u{E9E9}",
                Glyph::Picture => "\u{E8B9}",
                Glyph::Folder => "\u{E8B7}",
                Glyph::ChevronLeft => "\u{E76B}",
                Glyph::ZoomIn => "\u{E8A3}",
                Glyph::ZoomOut => "\u{E71F}",
                Glyph::Rotate => "\u{E7AD}",
                Glyph::Fit => "\u{E9A6}",
                Glyph::Thumbnails => "\u{E8A9}",
                Glyph::FullScreen => "\u{E740}",
                Glyph::ExitFullScreen => "\u{E73F}",
            }
        } else {
            match self {
                Glyph::Volume | Glyph::Speaker => "♪",
                Glyph::Mute => "×",
                Glyph::Brightness => "☀",
                Glyph::Monitor => "▭",
                Glyph::Settings => "⚙",
                Glyph::Speed => "»",
                Glyph::Battery => "▮",
                Glyph::Repair => "✎",
                Glyph::Minimize => "–",
                Glyph::Power => "⏻",
                Glyph::Globe => "◍",
                Glyph::Clock => "◷",
                Glyph::Apps => "▦",
                Glyph::History => "↺",
                Glyph::Cloud => "☁",
                Glyph::Add => "+",
                Glyph::ChevronRight => "›",
                Glyph::ChevronDown => "⌄",
                Glyph::ChevronUp => "⌃",
                Glyph::Info => "ⓘ",
                Glyph::Warning => "⚠",
                Glyph::Shield => "◈",
                Glyph::Personalize => "✿",
                Glyph::Game | Glyph::Controller => "◎",
                Glyph::System => "▣",
                Glyph::Mouse => "◖",
                Glyph::Keyboard => "⌨",
                Glyph::Headphone => "∩",
                Glyph::Device => "◻",
                Glyph::Equalizer => "≋",
                Glyph::Picture => "▨",
                Glyph::Folder => "🗀",
                Glyph::ChevronLeft => "‹",
                Glyph::ZoomIn => "+",
                Glyph::ZoomOut => "−",
                Glyph::Rotate => "↻",
                Glyph::Fit => "⛶",
                Glyph::Thumbnails => "▦",
                Glyph::FullScreen => "⤢",
                Glyph::ExitFullScreen => "⤡",
            }
        }
    }
}

/// 一個圖示字（16px）。
pub fn icon(glyph: Glyph, color: Rgba) -> Div {
    let el = div()
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .text_color(color)
        .text_size(px(16.))
        .line_height(px(16.))
        .child(glyph.text());
    if cfg!(windows) {
        el.font_family(ICON_FONT)
    } else {
        el
    }
}

/// 小一號的圖示（12px，箭頭、按鈕裡用）。
pub fn small_icon(glyph: Glyph, color: Rgba) -> Div {
    icon(glyph, color).text_size(px(12.)).line_height(px(12.))
}

// ---------- 版面 ----------

/// 左側導覽清單的一項：圖示＋文字，選取時有淡底色與左邊 3×16 的強調色指示條。
/// 回傳的 Div 由呼叫端加 `id` 與 `on_click`。
pub fn nav_item(t: Theme, glyph: Glyph, label: &str, selected: bool) -> Div {
    let indicator = div()
        .flex_none()
        .w(px(3.))
        .h(px(16.))
        .rounded_full()
        .bg(if selected { t.accent } else { rgba(0x00000000) });
    let mut item = div()
        .flex()
        .flex_row()
        .items_center()
        .gap(px(12.))
        .h(px(36.))
        .pr(px(12.))
        .rounded(px(4.))
        .cursor_pointer()
        .text_sm()
        .text_color(t.text)
        .child(indicator)
        .child(icon(glyph, t.text))
        .child(div().flex_1().truncate().child(label.to_string()));
    if selected {
        item = item.bg(t.nav_selected).font_weight(FontWeight::SEMIBOLD);
    } else {
        item = item.hover(move |s| s.bg(t.nav_hover));
    }
    item
}

/// 頁面標題（28px 半粗體）。子頁面的麵包屑由 `ui.rs` 用兩個標題拼起來。
pub fn page_title(t: Theme, title: &str) -> Div {
    div()
        .text_size(px(28.))
        .line_height(px(36.))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(t.text)
        .child(title.to_string())
}

/// 群組標題（例如音效頁的「輸出」「輸入」）。
pub fn group_header(t: Theme, title: impl Into<String>) -> Div {
    div()
        .pt(px(20.))
        .pb(px(8.))
        .text_sm()
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(t.text)
        .child(title.into())
}

/// 一個群組：卡片垂直排列、間距 4px。
pub fn group() -> Div {
    div().flex().flex_col().gap(px(CARD_GAP))
}

/// 空白卡片容器（圓角、底色、邊框）。
pub fn card_shell(t: Theme) -> Div {
    div()
        .flex()
        .flex_col()
        .w_full()
        .bg(t.card)
        .border_1()
        .border_color(t.card_border)
        .rounded(px(CARD_RADIUS))
        .overflow_hidden()
}

/// 卡片列的左半邊：圖示（可省略）＋標題＋副標。
pub fn row_header(
    t: Theme,
    leading: Option<Div>,
    title: impl IntoElement,
    desc: Option<String>,
) -> Div {
    let mut text = div()
        .flex()
        .flex_col()
        .flex_1()
        .min_w_0()
        .gap(px(2.))
        .child(div().text_sm().text_color(t.text).child(title));
    if let Some(desc) = desc.filter(|d| !d.is_empty()) {
        text = text.child(div().text_xs().text_color(t.text_secondary).child(desc));
    }
    let mut row = div()
        .flex()
        .flex_row()
        .items_center()
        .gap(px(16.))
        .flex_1()
        .min_w_0();
    if let Some(leading) = leading {
        row = row.child(
            div()
                .flex_none()
                .w(px(CARD_ICON_W))
                .flex()
                .justify_center()
                .child(leading),
        );
    }
    row.child(text)
}

/// 卡片列（單獨一張卡）：左邊圖示＋標題＋副標，右邊放控制項。
pub fn card_row(
    t: Theme,
    glyph: Option<Glyph>,
    title: impl IntoElement,
    desc: Option<String>,
    control: impl IntoElement,
) -> Div {
    card_shell(t).child(row_inner(
        t,
        glyph.map(|g| icon(g, t.text)),
        title,
        desc,
        control,
    ))
}

/// 卡片列的內容（不含卡片外框），展開卡片裡的子項目也用這個。
pub fn row_inner(
    t: Theme,
    leading: Option<Div>,
    title: impl IntoElement,
    desc: Option<String>,
    control: impl IntoElement,
) -> Div {
    div()
        .flex()
        .flex_row()
        .items_center()
        .gap(px(16.))
        .min_h(px(CARD_MIN_H))
        .px(px(CARD_PAD_X))
        .py(px(10.))
        .child(row_header(t, leading, title, desc))
        .child(
            div()
                .flex()
                .flex_none()
                .flex_row()
                .items_center()
                .gap(px(12.))
                .child(control),
        )
}

/// 展開卡片裡的子項目：上面一條分隔線，左邊縮排對齊標題文字。
pub fn sub_row(
    t: Theme,
    title: impl IntoElement,
    desc: Option<String>,
    control: impl IntoElement,
) -> Div {
    div().border_t_1().border_color(t.divider).child(
        row_inner(t, None, title, desc, control)
            .pl(px(CARD_INDENT))
            .min_h(px(52.)),
    )
}

/// 可點的卡片列（點整列進入子頁面），右邊一個 › 箭頭。
pub fn nav_card(
    t: Theme,
    glyph: Glyph,
    title: impl IntoElement,
    desc: Option<String>,
    trailing: impl IntoElement,
) -> Div {
    card_shell(t)
        .cursor_pointer()
        .hover(move |s| s.bg(t.card_hover))
        .child(row_inner(
            t,
            Some(icon(glyph, t.text)),
            title,
            desc,
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap(px(12.))
                .child(trailing)
                .child(small_icon(Glyph::ChevronRight, t.text_secondary)),
        ))
}

/// 展開卡片的標題列右邊：摘要文字＋上／下箭頭。
pub fn expander_trailing(t: Theme, summary: Option<String>, expanded: bool) -> Div {
    let mut row = div().flex().flex_row().items_center().gap(px(12.));
    if let Some(summary) = summary {
        row = row.child(div().text_sm().text_color(t.text_secondary).child(summary));
    }
    row.child(
        div()
            .flex()
            .items_center()
            .justify_center()
            .size(px(28.))
            .rounded(px(4.))
            .hover(move |s| s.bg(t.nav_hover))
            .child(small_icon(
                if expanded {
                    Glyph::ChevronUp
                } else {
                    Glyph::ChevronDown
                },
                t.text,
            )),
    )
}

/// 頁面最下面的灰色說明文字。
pub fn caption(t: Theme, text: impl Into<String>) -> Div {
    div()
        .pt(px(16.))
        .text_xs()
        .text_color(t.text_tertiary)
        .child(text.into())
}

/// 資訊列（InfoBar）：左邊圖示、文字，右邊可放按鈕。
pub fn info_bar(t: Theme, glyph: Glyph, title: &str, message: impl Into<String>) -> Div {
    let tint = if glyph == Glyph::Warning {
        t.warning
    } else {
        t.accent
    };
    card_shell(t).child(
        div()
            .flex()
            .flex_row()
            .items_start()
            .gap(px(12.))
            .px(px(CARD_PAD_X))
            .py(px(12.))
            .child(div().pt(px(2.)).child(icon(glyph, tint)))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_w_0()
                    .gap(px(2.))
                    .child(
                        div()
                            .text_sm()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(t.text)
                            .child(title.to_string()),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(t.text_secondary)
                            .child(message.into()),
                    ),
            ),
    )
}

// ---------- 控制項 ----------

/// 按鈕外觀。
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum ButtonKind {
    /// 一般按鈕（白底／灰底＋細邊框）。
    Standard,
    /// 頁面上最主要的動作（強調色），例如「立即更新」。
    Primary,
    /// 危險操作（紅色），例如「確認執行？」「刪除」。
    Danger,
}

/// 按鈕（高 32、圓角 4）。由呼叫端加 `id` 與 `on_click`。
pub fn button(t: Theme, label: impl Into<String>, kind: ButtonKind) -> Div {
    let base = div()
        .flex()
        .flex_none()
        .flex_row()
        .items_center()
        .justify_center()
        .gap(px(8.))
        .h(px(32.))
        .min_w(px(96.))
        .px(px(12.))
        .rounded(px(4.))
        .cursor_pointer()
        .text_sm()
        .child(label.into());
    match kind {
        ButtonKind::Standard => base
            .bg(t.control)
            .border_1()
            .border_color(t.control_border)
            .text_color(t.text)
            .hover(move |s| s.bg(t.control_hover)),
        ButtonKind::Primary => base
            .bg(t.accent)
            .text_color(t.on_accent)
            .hover(|s| s.opacity(0.9)),
        ButtonKind::Danger => base
            .bg(t.danger)
            .text_color(t.on_danger)
            .hover(|s| s.opacity(0.9)),
    }
}

/// 只有圖示的小按鈕（32×32，例如靜音切換）。
pub fn icon_button(t: Theme, glyph: Glyph, color: Rgba) -> Div {
    div()
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .size(px(32.))
        .rounded(px(4.))
        .cursor_pointer()
        .hover(move |s| s.bg(t.nav_hover))
        .child(icon(glyph, color))
}

/// 開關：左邊「開啟／關閉」文字、右邊 40×20 的膠囊。`None` 代表狀態不明。
/// 由呼叫端加 `id` 與 `on_click`。
pub fn toggle_switch(t: Theme, state: Option<bool>) -> Div {
    let on = state == Some(true);
    let label = match state {
        Some(true) => "開啟",
        Some(false) => "關閉",
        None => "未知",
    };
    let knob = div().flex_none().size(px(12.)).rounded_full().bg(if on {
        t.on_accent
    } else {
        t.strong_stroke
    });
    let mut pill = div()
        .flex()
        .flex_row()
        .flex_none()
        .items_center()
        .w(px(40.))
        .h(px(20.))
        .px(px(3.))
        .rounded_full();
    pill = if on {
        pill.justify_end().bg(t.accent)
    } else if state.is_none() {
        // 狀態不明：圓點放中間。
        pill.justify_center()
            .border_1()
            .border_color(t.strong_stroke)
    } else {
        pill.justify_start()
            .border_1()
            .border_color(t.strong_stroke)
    };
    div()
        .flex()
        .flex_row()
        .items_center()
        .gap(px(12.))
        .cursor_pointer()
        .child(
            div()
                .text_sm()
                .text_color(t.text)
                .min_w(px(28.))
                .flex()
                .justify_end()
                .child(label),
        )
        .child(pill.child(knob))
}

/// 單選圓圈（展開卡片的選項清單用）。
pub fn radio(t: Theme, selected: bool) -> Div {
    let ring = div()
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .size(px(20.))
        .rounded_full();
    if selected {
        ring.bg(t.accent)
            .child(div().size(px(8.)).rounded_full().bg(t.on_accent))
    } else {
        ring.border_1().border_color(t.strong_stroke)
    }
}

/// 數字微調：[−] 數值 [＋]。按鈕由呼叫端加 `id` 與 `on_click`。
pub fn step_box(t: Theme) -> Div {
    div()
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .size(px(32.))
        .rounded(px(4.))
        .bg(t.control)
        .border_1()
        .border_color(t.control_border)
        .cursor_pointer()
        .text_color(t.text)
        .hover(move |s| s.bg(t.control_hover))
}

/// 數值文字（微調中間、滑桿左邊），固定寬度、靠右，數字變動時不會跳。
pub fn value_text(t: Theme, text: impl Into<String>, width: f32) -> Div {
    div()
        .flex()
        .flex_none()
        .justify_end()
        .w(px(width))
        .text_sm()
        .text_color(t.text)
        .child(text.into())
}

/// Windows 11 滑桿的軌道與把手（4px 軌道、填滿部分是強調色、20px 圓形把手）。
/// 外層的點擊區與拖曳由 `ui.rs` 處理。
pub fn slider_track(t: Theme, fraction: f32, enabled: bool) -> Div {
    let fraction = fraction.clamp(0.0, 1.0);
    let fill = if enabled { t.accent } else { t.disabled };
    div()
        .h(px(4.))
        .w_full()
        .rounded_full()
        .bg(t.slider_track)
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
                        .flex_none()
                        .items_center()
                        .justify_center()
                        .size(px(20.))
                        .mr(px(-10.))
                        .rounded_full()
                        .bg(t.slider_thumb)
                        .border_1()
                        .border_color(t.control_border)
                        .child(div().size(px(12.)).rounded_full().bg(fill)),
                ),
        )
}

/// 進度條（4px，填滿部分是強調色）。
pub fn progress_bar(t: Theme, fraction: f32) -> Div {
    div().h(px(4.)).w_full().rounded_full().bg(t.divider).child(
        div()
            .h_full()
            .w(relative(fraction.clamp(0.0, 1.0)))
            .rounded_full()
            .bg(t.accent),
    )
}

/// 程式圖示：彩色圓角方塊＋程式名稱第一個字（跟音量面板一樣的顏色）。
pub fn app_badge(name: &str) -> Div {
    div()
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .size(px(24.))
        .rounded(px(4.))
        .bg(crate::flyout::badge_color(name))
        .text_xs()
        .text_color(rgb(0xffffff))
        .child(crate::flyout::initial(name))
}
