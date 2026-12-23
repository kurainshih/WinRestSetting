//! 網路面板：各軟體的流量，點進去可以設最大下載／上傳、斷網。
//!
//! 點工作列上的網速打開。資料與限制都在 `netcontrol.rs`，這裡只有畫面：
//! - **清單頁**：總速度、每個軟體一列（速度、累計、有沒有限制），依目前速度排序。
//! - **軟體頁**：允許連上網路的開關、最大下載與最大上傳兩條滑桿、移除限制。
//!
//! 看各軟體的速度與套用限制都需要系統管理員權限，所以要使用者按「開始」才啟動；
//! 還沒開始時只列出目前有連線的軟體。

use std::cmp::Reverse;
use std::sync::mpsc;

use gpui::{
    Context, Div, FocusHandle, KeyDownEvent, MouseButton, MouseDownEvent, MouseMoveEvent,
    MouseUpEvent, Pixels, Rgba, ScrollEvent, Stateful, Subscription, Window, div, prelude::*, px,
    rgb,
};

use super::{
    DIVIDER_H, EMPTY_H, FOOTER_H, FlyoutKind, GAP, HEADER_H, ICON_W, Icon, PAD, Palette,
    SharedFlyouts, badge_color, divider, header, icon_button, initial, panel, persist, place,
    settings_button, setup_common, slider, wheel_direction,
};
use crate::netcontrol::{self, Phase, Program, Rule, Rules, State};
use crate::netspeed::{Meter, Speed, format_rate};
use crate::settings;
use crate::tray::TrayCommand;

const TOTAL_H: f32 = 44.0;
const PROGRAM_H: f32 = 48.0;
/// 清單最多同時看得到幾列，更多就捲動。
const VISIBLE_ROWS: usize = 8;
const LINE_H: f32 = 18.0;
const BUTTON_H: f32 = 32.0;
const LIMIT_H: f32 = 56.0;
const SWITCH_H: f32 = 48.0;
/// 速度滑桿的左右邊界（視窗座標）；右邊留半個把手的寬度。
const LIMIT_LEFT: f32 = PAD + ICON_W + GAP;
const LIMIT_RIGHT: f32 = PAD + 10.0;
/// 還沒開始監看時，多久重讀一次連線清單（秒）。
const CONNECTED_INTERVAL: u32 = 3;

const KB: u64 = 1024;
const MB: u64 = 1024 * 1024;
/// 滑桿的刻度；最右邊再多一格是「不限」。
const LIMITS: [u64; 25] = [
    5 * KB,
    10 * KB,
    20 * KB,
    30 * KB,
    50 * KB,
    75 * KB,
    100 * KB,
    150 * KB,
    200 * KB,
    300 * KB,
    500 * KB,
    750 * KB,
    MB,
    3 * MB / 2,
    2 * MB,
    3 * MB,
    5 * MB,
    15 * MB / 2,
    10 * MB,
    15 * MB,
    20 * MB,
    30 * MB,
    50 * MB,
    75 * MB,
    100 * MB,
];

/// 限制值在滑桿上的第幾格（不在刻度上的取最接近的）。
fn limit_index(limit: Option<u64>) -> usize {
    match limit {
        None => LIMITS.len(),
        Some(limit) => (0..LIMITS.len())
            .min_by_key(|&i| LIMITS[i].abs_diff(limit))
            .unwrap_or(0),
    }
}

fn limit_at(index: usize) -> Option<u64> {
    LIMITS.get(index).copied()
}

fn limit_from_x(x: Pixels, window_width: Pixels) -> Option<u64> {
    let width = f32::from(window_width) - LIMIT_LEFT - LIMIT_RIGHT;
    let fraction = ((f32::from(x) - LIMIT_LEFT) / width.max(1.0)).clamp(0.0, 1.0);
    limit_at((fraction * LIMITS.len() as f32).round() as usize)
}

fn limit_text(limit: Option<u64>) -> String {
    let Some(limit) = limit else {
        return "不限".to_string();
    };
    let amount = |value: f64| {
        if value.fract() < 0.05 {
            format!("{value:.0}")
        } else {
            format!("{value:.1}")
        }
    };
    let speed = if limit >= MB {
        format!("{} MB/s", amount(limit as f64 / MB as f64))
    } else {
        format!("{} KB/s", amount(limit as f64 / KB as f64))
    };
    // 電信商講的速率是 Mbps，順便換算給使用者對照。
    let mbps = limit as f64 * 8.0 / 1_000_000.0;
    if mbps >= 1.0 {
        format!("{speed}（約 {} Mbps）", mbps.round())
    } else {
        speed
    }
}

/// 累計量，例如 `1.25 GB`。
fn total_text(bytes: u64) -> String {
    format_rate(bytes as f64).trim_end_matches("/s").to_string()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Limit {
    Down,
    Up,
}

impl Limit {
    fn of(self, rule: &Rule) -> Option<u64> {
        match self {
            Limit::Down => rule.down,
            Limit::Up => rule.up,
        }
    }
}

/// 有限制但目前沒在用網路的軟體也要列出來，不然沒辦法解除。
fn merge(programs: Vec<Program>, rules: &Rules) -> Vec<Program> {
    let mut merged = programs;
    for (key, rule) in rules {
        if rule.is_active() && !merged.iter().any(|p| &p.key == key) {
            merged.push(Program {
                key: key.clone(),
                path: if rule.path.is_empty() {
                    key.clone()
                } else {
                    rule.path.clone()
                },
                ..Program::default()
            });
        }
    }
    merged
}

/// 快的在前；速度差不多的（同一個 2 的次方）看累計量，免得順序每秒跳動。
fn sort_programs(programs: &mut [Program]) {
    programs.sort_by_cached_key(|p| {
        let rate = (p.down + p.up).max(0.0) as u64;
        (
            Reverse(rate.checked_ilog2().unwrap_or(0)),
            Reverse(p.down_total + p.up_total),
            Reverse(p.connections),
            p.key.clone(),
        )
    });
}

/// 換上新的數字，但維持目前的順序（滑鼠在清單上時用，免得要點的那一列跑掉）。
fn keep_order(old: &[Program], new: Vec<Program>) -> Vec<Program> {
    let position = |key: &str| old.iter().position(|p| p.key == key);
    let mut new = new;
    new.sort_by_key(|p| position(&p.key).unwrap_or(usize::MAX));
    new
}

pub struct TrafficFlyout {
    state: State,
    /// 目前清單（依狀態是有速度的，或只有連線數的）。
    programs: Vec<Program>,
    /// 還沒開始監看時讀到的連線清單；None 是還在讀。
    connected: Option<Vec<Program>>,
    reading: bool,
    ticks: u32,
    rules: Rules,
    /// 正在看哪個軟體（key）；None 是清單頁。
    selected: Option<String>,
    drag: Option<Limit>,
    /// 滑鼠在清單上：暫時不重新排序。
    hovering: bool,
    meter: Meter,
    total: Option<Speed>,
    palette: Palette,
    anchor: Option<(i32, i32)>,
    height: f32,
    cmd_tx: Option<mpsc::Sender<TrayCommand>>,
    focus: FocusHandle,
    _activation: Subscription,
}

impl TrafficFlyout {
    pub(super) fn new(
        window: &mut Window,
        cx: &mut Context<Self>,
        flyouts: SharedFlyouts,
        anchor: Option<(i32, i32)>,
        cmd_tx: Option<mpsc::Sender<TrayCommand>>,
    ) -> Self {
        let (focus, activation) =
            setup_common(window, cx, flyouts, FlyoutKind::Traffic, Self::refresh);
        let mut view = Self {
            state: State::default(),
            programs: Vec::new(),
            connected: None,
            reading: false,
            ticks: 0,
            rules: settings::load().net_rules,
            selected: None,
            drag: None,
            hovering: false,
            meter: Meter::new(),
            total: None,
            palette: Palette::current(),
            anchor,
            height: 0.0,
            cmd_tx,
            focus,
            _activation: activation,
        };
        view.refresh(window, cx);
        view
    }

    /// 每秒一次：讀最新的流量（都在記憶體裡）；還沒開始監看時在背景讀連線清單。
    pub(super) fn refresh(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(speed) = self.meter.sample() {
            self.total = Some(speed);
        }
        self.state = netcontrol::state();
        if self.state.phase != Phase::On {
            if self.ticks.is_multiple_of(CONNECTED_INTERVAL) && !self.reading {
                self.reading = true;
                let task = cx
                    .background_executor()
                    .spawn(async { netcontrol::connected_programs() });
                cx.spawn_in(window, async move |this, cx| {
                    let programs = task.await;
                    let _ = this.update_in(cx, |view, window, cx| {
                        view.reading = false;
                        view.connected = Some(programs);
                        view.update_list();
                        view.relayout(window, cx);
                    });
                })
                .detach();
            }
            self.ticks = self.ticks.wrapping_add(1);
        } else {
            self.ticks = 0;
        }
        self.update_list();
        self.relayout(window, cx);
    }

    fn update_list(&mut self) {
        let programs = if self.state.phase == Phase::On {
            self.state.programs.clone()
        } else {
            self.connected.clone().unwrap_or_default()
        };
        let mut programs = merge(programs, &self.rules);
        sort_programs(&mut programs);
        self.programs = if self.hovering && self.selected.is_none() {
            keep_order(&self.programs, programs)
        } else {
            programs
        };
    }

    fn relayout(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let height = self.desired_height();
        if (height - self.height).abs() > 0.5 {
            self.height = height;
            place(window, cx, self.anchor, height);
        }
        cx.notify();
    }

    fn active_rules(&self) -> usize {
        self.rules.values().filter(|rule| rule.is_active()).count()
    }

    fn rule(&self, key: &str) -> Rule {
        self.rules.get(key).cloned().unwrap_or_default()
    }

    // ---------- 動作 ----------

    fn start(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (cmd_tx, anchor) = (self.cmd_tx.clone(), self.anchor);
        netcontrol::start(self.rules.clone(), move || {
            // UAC 視窗會讓面板失去焦點收起來：有結果了再打開。
            if let Some(tx) = cmd_tx {
                let _ = tx.send(TrayCommand::OpenFlyout {
                    kind: FlyoutKind::Traffic,
                    anchor,
                });
            }
        });
        self.refresh(window, cx);
    }

    /// 改這個軟體的限制並立刻套用；`save` 為 false 時（拖曳中）先不寫設定檔。
    fn change(&mut self, save: bool, change: impl FnOnce(&mut Rule)) {
        let Some(key) = self.selected.clone() else {
            return;
        };
        let path = self
            .programs
            .iter()
            .find(|p| p.key == key)
            .map(|p| p.path.clone());
        let mut rule = self.rule(&key);
        change(&mut rule);
        if let Some(path) = path {
            rule.path = path;
        }
        if rule.is_active() {
            self.rules.insert(key, rule);
        } else {
            self.rules.remove(&key);
        }
        netcontrol::set_rules(self.rules.clone());
        if save {
            self.save();
        }
    }

    fn save(&self) {
        let rules = self.rules.clone();
        persist(&self.cmd_tx, |s| s.net_rules = rules);
    }

    fn set_limit(&mut self, which: Limit, limit: Option<u64>, save: bool) {
        self.change(save, |rule| match which {
            Limit::Down => rule.down = limit,
            Limit::Up => rule.up = limit,
        });
    }

    fn end_drag(&mut self) {
        if self.drag.take().is_some() {
            self.save();
        }
    }

    // ---------- 版面高度 ----------

    fn notice(&self) -> Option<Notice> {
        let pending = self.active_rules();
        match &self.state.phase {
            Phase::On => None,
            Phase::Starting(step) => Some(Notice {
                text: step.to_string(),
                lines: 1,
                button: None,
            }),
            Phase::Failed(reason) => Some(Notice {
                text: reason.clone(),
                lines: 3,
                button: Some("再試一次"),
            }),
            Phase::Off if pending > 0 => Some(Notice {
                text: format!("{pending} 個軟體的限制還沒生效。按「開始」並允許系統管理員權限後套用。"),
                lines: 2,
                button: Some("開始"),
            }),
            Phase::Off => Some(Notice {
                text: "看各軟體的速度、限速和斷網，需要系統管理員權限；第一次會下載 WinDivert 驅動（約 0.4 MB）。"
                    .to_string(),
                lines: 2,
                button: Some("開始"),
            }),
        }
    }

    fn desired_height(&self) -> f32 {
        let notice = self.notice().map_or(0.0, |n| n.height());
        let content = match self.selected.as_deref() {
            Some(key) => {
                let blockable = if netcontrol::can_block(key) {
                    SWITCH_H
                } else {
                    3.0 * LINE_H
                };
                let remove = if self.rule(key).is_active() {
                    DIVIDER_H + FOOTER_H
                } else {
                    0.0
                };
                3.0 * LINE_H + DIVIDER_H + blockable + 2.0 * LIMIT_H + remove
            }
            None => {
                let list = if self.programs.is_empty() {
                    EMPTY_H
                } else {
                    self.programs.len().min(VISIBLE_ROWS) as f32 * PROGRAM_H
                };
                let footer = if self.state.phase == Phase::On {
                    DIVIDER_H + FOOTER_H
                } else {
                    0.0
                };
                TOTAL_H + list + footer
            }
        };
        PAD / 2.0 + HEADER_H + notice + content + PAD + 2.0
    }

    // ---------- 畫面 ----------

    /// 還沒開始／啟動中／失敗的說明與按鈕。
    fn render_notice(&self, notice: Notice, cx: &mut Context<Self>) -> Div {
        let palette = self.palette;
        let mut card = div()
            .flex()
            .flex_col()
            .flex_none()
            .h(px(notice.height()))
            .pb(px(8.))
            .child(
                div()
                    .h(px(notice.lines as f32 * LINE_H))
                    .overflow_hidden()
                    .text_xs()
                    .line_height(px(LINE_H))
                    .text_color(palette.subtext)
                    .child(notice.text),
            );
        if let Some(label) = notice.button {
            card = card.child(
                div()
                    .id("traffic-start")
                    .mt(px(8.))
                    .h(px(BUTTON_H))
                    .flex()
                    .flex_none()
                    .items_center()
                    .justify_center()
                    .rounded_md()
                    .bg(palette.accent)
                    .text_sm()
                    .text_color(palette.on_accent())
                    .cursor_pointer()
                    .hover(|style| style.opacity(0.9))
                    .child(label)
                    .on_click(cx.listener(|this, _, window, cx| this.start(window, cx))),
            );
        }
        card
    }

    fn render_total(&self) -> Div {
        let palette = self.palette;
        let speed = |arrow: &'static str, label: &'static str, value: Option<f64>| {
            div()
                .flex()
                .flex_row()
                .flex_1()
                .items_center()
                .gap(px(8.))
                .child(div().text_lg().text_color(palette.accent).child(arrow))
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .child(div().text_xs().text_color(palette.subtext).child(label))
                        .child(
                            div()
                                .text_sm()
                                .child(value.map_or_else(|| "—".to_string(), format_rate)),
                        ),
                )
        };
        div()
            .flex()
            .flex_row()
            .flex_none()
            .h(px(TOTAL_H))
            .child(speed("↓", "全部下載", self.total.map(|t| t.down)))
            .child(speed("↑", "全部上傳", self.total.map(|t| t.up)))
    }

    /// 清單裡的一列。
    fn render_program(&self, program: &Program, cx: &mut Context<Self>) -> Stateful<Div> {
        let palette = self.palette;
        let name = netcontrol::display_name(&program.path);
        let rule = self.rule(&program.key);
        let detail = if self.state.phase != Phase::On {
            match program.connections {
                0 => "目前沒有連線".to_string(),
                n => format!("{n} 個連線"),
            }
        } else if rule.blocked {
            "已斷網".to_string()
        } else {
            format!(
                "↓ {}　↑ {}",
                format_rate(program.down),
                format_rate(program.up)
            )
        };
        let mut limits = Vec::new();
        let running = self.state.phase == Phase::On;
        if rule.blocked {
            // 生效中時第二行已經寫「已斷網」。
            if !running {
                limits.push("斷網".to_string());
            }
        } else {
            for (arrow, limit) in [("↓", rule.down), ("↑", rule.up)] {
                if limit.is_some() {
                    let text = limit_text(limit);
                    let short = text.split('（').next().unwrap_or(&text);
                    limits.push(format!("{arrow} 限 {short}"));
                }
            }
        }
        let side = if limits.is_empty() {
            let total = program.down_total + program.up_total;
            div()
                .text_color(palette.subtext)
                .when(total > 0, |d| d.child(total_text(total)))
        } else {
            div()
                .flex()
                .flex_col()
                .items_end()
                // 還沒按「開始」時限制沒有生效，用灰字。
                .text_color(if running {
                    palette.accent
                } else {
                    palette.subtext
                })
                .children(limits)
        };
        let line = div()
            .id(format!("program-{}", program.key))
            .flex()
            .flex_row()
            .flex_none()
            .items_center()
            .gap(px(GAP))
            .h(px(PROGRAM_H))
            .w_full()
            .rounded_md()
            .child(badge(&name, rule.blocked, palette))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_w_0()
                    .child(div().text_sm().truncate().child(name))
                    .child(
                        div()
                            .text_xs()
                            .text_color(palette.subtext)
                            .truncate()
                            .child(detail),
                    ),
            )
            .child(side.flex_none().text_xs());
        // 對應不到程式的流量只能看，不能限制。
        if !netcontrol::can_limit(&program.key) {
            return line.child(div().flex_none().w(px(20.)));
        }
        let key = program.key.clone();
        line.cursor_pointer()
            .hover(move |style| style.bg(palette.hover))
            .child(
                div()
                    .flex()
                    .flex_none()
                    .justify_center()
                    .w(px(20.))
                    .child(Icon::ChevronRight.render(palette.subtext).text_xs()),
            )
            .on_click(cx.listener(move |this, _, window, cx| {
                this.selected = Some(key.clone());
                this.hovering = false;
                this.relayout(window, cx);
            }))
    }

    fn render_list(&self, cx: &mut Context<Self>) -> Div {
        let palette = self.palette;
        let mut list = div()
            .id("programs")
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .on_hover(cx.listener(|this, hovering: &bool, _, _| this.hovering = *hovering));
        if self.programs.is_empty() {
            let text = if self.state.phase != Phase::On && self.connected.is_none() {
                "正在讀取連線…"
            } else {
                "目前沒有軟體在使用網路"
            };
            list = list.child(
                div()
                    .h(px(EMPTY_H))
                    .flex()
                    .items_center()
                    .text_sm()
                    .text_color(palette.subtext)
                    .child(text),
            );
        }
        for program in &self.programs {
            list = list.child(self.render_program(program, cx));
        }
        let mut page = div()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .child(self.render_total())
            .child(list);
        if self.state.phase == Phase::On {
            page = page.child(divider(palette)).child(
                footer(
                    "traffic-stop",
                    Icon::Stop,
                    "停止監看並解除所有限制",
                    palette,
                )
                .on_click(cx.listener(|_, _, _, cx| {
                    netcontrol::stop();
                    cx.notify();
                })),
            );
        }
        page
    }

    fn render_limit(
        &self,
        which: Limit,
        rule: &Rule,
        enabled: bool,
        cx: &mut Context<Self>,
    ) -> Div {
        let palette = self.palette;
        let (key, arrow, label) = match which {
            Limit::Down => ("limit-down", "↓", "最大下載"),
            Limit::Up => ("limit-up", "↑", "最大上傳"),
        };
        let limit = which.of(rule);
        let fraction = limit_index(limit) as f32 / LIMITS.len() as f32;
        let control = slider(
            key.to_string(),
            fraction,
            enabled,
            palette,
            cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                if enabled {
                    let limit = limit_from_x(event.position.x, window.bounds().size.width);
                    this.set_limit(which, limit, false);
                    this.drag = Some(which);
                    this.relayout(window, cx);
                }
            }),
            cx.listener(move |this, event: &ScrollEvent, window, cx| {
                cx.stop_propagation();
                let direction = wheel_direction(&event.delta);
                if enabled && direction != 0 {
                    let key = this.selected.clone().unwrap_or_default();
                    let index = limit_index(which.of(&this.rule(&key))) as i32 + direction;
                    let limit = limit_at(index.clamp(0, LIMITS.len() as i32) as usize);
                    this.set_limit(which, limit, true);
                    this.relayout(window, cx);
                }
            }),
        );
        div()
            .flex()
            .flex_row()
            .flex_none()
            .items_center()
            .gap(px(GAP))
            .h(px(LIMIT_H))
            .w_full()
            .child(
                div()
                    .flex()
                    .flex_none()
                    .justify_center()
                    .w(px(ICON_W))
                    .text_lg()
                    .text_color(palette.text)
                    .child(arrow),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_w_0()
                    .pr(px(LIMIT_RIGHT - PAD))
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .justify_between()
                            .text_xs()
                            .child(div().text_color(palette.subtext).child(label))
                            .child(
                                div()
                                    .text_color(if enabled {
                                        palette.text
                                    } else {
                                        palette.subtext
                                    })
                                    .child(limit_text(limit)),
                            ),
                    )
                    .child(control),
            )
    }

    fn render_program_page(&self, key: &str, cx: &mut Context<Self>) -> Div {
        let palette = self.palette;
        let rule = self.rule(key);
        let program = self
            .programs
            .iter()
            .find(|p| p.key == key)
            .cloned()
            .unwrap_or_else(|| Program {
                key: key.to_string(),
                path: rule.path.clone(),
                ..Program::default()
            });
        let line = |text: String| {
            div()
                .h(px(LINE_H))
                .flex_none()
                .text_xs()
                .text_color(palette.subtext)
                .truncate()
                .child(text)
        };
        let (speed, total) = if self.state.phase == Phase::On {
            (
                format!(
                    "目前　↓ {}　↑ {}",
                    format_rate(program.down),
                    format_rate(program.up)
                ),
                format!(
                    "累計　↓ {}　↑ {}　· {} 個連線",
                    total_text(program.down_total),
                    total_text(program.up_total),
                    program.connections
                ),
            )
        } else {
            (
                format!("{} 個連線", program.connections),
                "按「開始」後才看得到速度。".to_string(),
            )
        };
        let mut page = div()
            .flex()
            .flex_col()
            .flex_none()
            .child(line(program.path.clone()))
            .child(line(speed))
            .child(line(total))
            .child(divider(palette));
        page = if netcontrol::can_block(key) {
            let allowed = !rule.blocked;
            page.child(
                div()
                    .flex()
                    .flex_row()
                    .flex_none()
                    .items_center()
                    .h(px(SWITCH_H))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .flex_1()
                            .child(div().text_sm().child("允許連上網路"))
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(palette.subtext)
                                    .child(if allowed {
                                        "關掉後這個軟體完全不能上網"
                                    } else {
                                        "已斷網，打開後馬上恢復"
                                    }),
                            ),
                    )
                    .child(
                        toggle("traffic-allow", allowed, palette).on_click(cx.listener(
                            |this, _, window, cx| {
                                this.change(true, |rule| rule.blocked = !rule.blocked);
                                this.relayout(window, cx);
                            },
                        )),
                    ),
            )
        } else {
            page.child(
                div()
                    .h(px(3.0 * LINE_H))
                    .flex_none()
                    .text_xs()
                    .line_height(px(LINE_H))
                    .text_color(palette.subtext)
                    .child(
                        "這是 Windows 自己的服務（例如查網址、對時、更新），斷網會讓其他軟體也不能上網，所以只能限速。",
                    ),
            )
        };
        page = page
            .child(self.render_limit(Limit::Down, &rule, !rule.blocked, cx))
            .child(self.render_limit(Limit::Up, &rule, !rule.blocked, cx));
        if rule.is_active() {
            page = page.child(divider(palette)).child(
                footer("traffic-reset", Icon::Undo, "移除這個軟體的限制", palette).on_click(
                    cx.listener(|this, _, window, cx| {
                        this.change(true, |rule| *rule = Rule::default());
                        this.relayout(window, cx);
                    }),
                ),
            );
        }
        page
    }

    fn back(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        self.end_drag();
        let was_open = self.selected.take().is_some();
        if was_open {
            self.update_list();
            self.relayout(window, cx);
        }
        was_open
    }
}

struct Notice {
    text: String,
    lines: usize,
    button: Option<&'static str>,
}

impl Notice {
    fn height(&self) -> f32 {
        let button = if self.button.is_some() {
            BUTTON_H + 8.0
        } else {
            0.0
        };
        self.lines as f32 * LINE_H + button + 8.0
    }
}

/// 程式的字母徽章（跟音量面板一樣）；斷網時變灰。
fn badge(name: &str, blocked: bool, palette: Palette) -> Div {
    let color: Rgba = if blocked {
        palette.disabled
    } else {
        badge_color(name)
    };
    div()
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .w(px(ICON_W))
        .child(
            div()
                .flex()
                .items_center()
                .justify_center()
                .size(px(24.))
                .rounded_md()
                .bg(color)
                .text_xs()
                .text_color(rgb(0xffffff))
                .child(initial(name)),
        )
}

/// 面板最下面可以點的一行（圖示＋文字）。
fn footer(id: &'static str, icon: Icon, label: &'static str, palette: Palette) -> Stateful<Div> {
    div()
        .id(id)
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
                .justify_center()
                .w(px(ICON_W))
                .child(icon.render(palette.subtext).text_sm()),
        )
        .child(div().text_sm().child(label))
}

/// Windows 11 樣式的開關。
fn toggle(id: &'static str, on: bool, palette: Palette) -> Stateful<Div> {
    let knob = div().size(px(12.)).rounded_full();
    div()
        .id(id)
        .flex()
        .flex_none()
        .items_center()
        .w(px(40.))
        .h(px(20.))
        .px(px(3.))
        .rounded_full()
        .border_1()
        .cursor_pointer()
        .map(|track| {
            if on {
                track
                    .justify_end()
                    .bg(palette.accent)
                    .border_color(palette.accent)
                    .child(knob.bg(palette.on_accent()))
            } else {
                track
                    .border_color(palette.subtext)
                    .child(knob.bg(palette.subtext))
            }
        })
}

impl Drop for TrafficFlyout {
    fn drop(&mut self) {
        // 拖到一半面板就收起來：限制已經套用了，也要存起來。
        self.end_drag();
    }
}

impl Render for TrafficFlyout {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = self.palette;
        let settings = settings_button("traffic-settings", palette, self.cmd_tx.clone(), cx);
        let head = match self.selected.as_deref() {
            None => header("網路", settings, palette),
            Some(key) => {
                let path = self
                    .programs
                    .iter()
                    .find(|p| p.key == key)
                    .map_or(key, |p| p.path.as_str());
                let back = icon_button(
                    "traffic-back".to_string(),
                    Icon::Back.render(palette.text).text_sm(),
                    palette,
                )
                .on_click(cx.listener(|this, _, window, cx| {
                    this.back(window, cx);
                }));
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(4.))
                    .child(back)
                    .child(div().flex_1().min_w_0().child(header(
                        &netcontrol::display_name(path),
                        settings,
                        palette,
                    )))
            }
        };
        let mut root = panel(palette)
            .id("traffic-flyout")
            .track_focus(&self.focus)
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                // 在軟體頁先回清單，再按一次才收面板。
                if event.keystroke.key == "escape" && !this.back(window, cx) {
                    window.remove_window();
                }
            }))
            .on_mouse_move(cx.listener(|this, event: &MouseMoveEvent, window, cx| {
                if let Some(which) = this.drag {
                    let limit = limit_from_x(event.position.x, window.bounds().size.width);
                    let key = this.selected.clone().unwrap_or_default();
                    if which.of(&this.rule(&key)) != limit {
                        this.set_limit(which, limit, false);
                        cx.notify();
                    }
                }
            }))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, _: &MouseUpEvent, window, cx| {
                    this.end_drag();
                    this.relayout(window, cx);
                }),
            )
            .on_mouse_up_out(
                MouseButton::Left,
                cx.listener(|this, _: &MouseUpEvent, window, cx| {
                    this.end_drag();
                    this.relayout(window, cx);
                }),
            )
            .child(head);
        if let Some(notice) = self.notice() {
            root = root.child(self.render_notice(notice, cx));
        }
        match self.selected.clone() {
            Some(key) => root.child(self.render_program_page(&key, cx)),
            None => root.child(self.render_list(cx)),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn program(key: &str, down: f64, total: u64) -> Program {
        Program {
            key: key.into(),
            path: key.into(),
            down,
            down_total: total,
            ..Program::default()
        }
    }

    fn keys(list: &[Program]) -> Vec<&str> {
        list.iter().map(|p| p.key.as_str()).collect()
    }

    #[test]
    fn slider_covers_every_step_and_unlimited() {
        let width = px(360.);
        assert_eq!(limit_from_x(px(0.), width), Some(LIMITS[0]));
        assert_eq!(limit_from_x(px(360.), width), None);
        for index in 0..=LIMITS.len() {
            let limit = limit_at(index);
            assert_eq!(limit_index(limit), index);
            let fraction = index as f32 / LIMITS.len() as f32;
            let x = LIMIT_LEFT + fraction * (360.0 - LIMIT_LEFT - LIMIT_RIGHT);
            assert_eq!(limit_from_x(px(x), width), limit);
        }
        assert!(LIMITS.is_sorted());
        // 不在刻度上的值取最接近的。
        assert_eq!(limit_at(limit_index(Some(110 * KB))), Some(100 * KB));
    }

    #[test]
    fn limits_read_naturally() {
        assert_eq!(limit_text(None), "不限");
        assert_eq!(limit_text(Some(50 * KB)), "50 KB/s");
        assert_eq!(limit_text(Some(MB)), "1 MB/s（約 8 Mbps）");
        assert_eq!(limit_text(Some(3 * MB / 2)), "1.5 MB/s（約 13 Mbps）");
        assert_eq!(total_text(5 * MB), "5.00 MB");
    }

    #[test]
    fn limited_programs_stay_listed_after_they_close() {
        let rules = Rules::from([
            (
                "a.exe".to_string(),
                Rule {
                    path: "A.exe".into(),
                    blocked: true,
                    ..Rule::default()
                },
            ),
            ("b.exe".to_string(), Rule::default()),
        ]);
        let merged = merge(vec![program("c.exe", 1.0, 1)], &rules);
        assert_eq!(keys(&merged), ["c.exe", "a.exe"]);
        assert_eq!(merged[1].path, "A.exe");
        assert_eq!(merge(merged.clone(), &rules).len(), 2);
    }

    #[test]
    fn fastest_first_without_jumping_around() {
        let mut list = vec![
            program("small", 10.0, 0),
            program("b", 1100.0, 5),
            program("a", 1500.0, 1),
            program("big", 9_000_000.0, 0),
        ];
        sort_programs(&mut list);
        // a 比 b 快一點點，但累計少：同一級就看累計。
        assert_eq!(keys(&list), ["big", "b", "a", "small"]);
        let new = vec![
            program("new", 99_999_999.0, 0),
            program("small", 99_999.0, 0),
            program("b", 0.0, 0),
            program("big", 0.0, 0),
        ];
        assert_eq!(keys(&keep_order(&list, new)), ["big", "b", "small", "new"]);
    }
}
