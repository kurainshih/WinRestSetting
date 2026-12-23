//! 網路面板：各軟體的流量，點進去可以設最大下載／上傳、斷網。
//!
//! 點工作列上的網速打開。清單與限制的邏輯在 `traffic.rs`（跟設定視窗的「網路」頁共用），
//! 這裡只有畫面：
//! - **清單頁**：總速度、每個軟體一列（速度、累計、有沒有限制），依目前速度排序。
//! - **軟體頁**：允許連上網路的開關、最大下載與最大上傳兩條滑桿、移除限制。
//!
//! 看各軟體的速度與套用限制都需要系統管理員權限，所以要使用者按「開始」才啟動；
//! 還沒開始時只列出目前有連線的軟體。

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
use crate::netcontrol::{self, Phase, Program, Rule};
use crate::netspeed::format_rate;
use crate::settings;
use crate::traffic::{
    Limit, ListHold, Notice, Traffic, limit_fraction, limit_from_fraction, limit_text, total_text,
};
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

fn limit_from_x(x: Pixels, window_width: Pixels) -> Option<u64> {
    let width = f32::from(window_width) - LIMIT_LEFT - LIMIT_RIGHT;
    limit_from_fraction((f32::from(x) - LIMIT_LEFT) / width.max(1.0))
}

pub struct TrafficFlyout {
    traffic: Traffic,
    /// 正在看哪個軟體（key）；None 是清單頁。
    selected: Option<String>,
    drag: Option<Limit>,
    /// 滑鼠在清單上：暫時不重新排序。
    hovering: bool,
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
            traffic: Traffic::new(settings::load().net_rules),
            selected: None,
            drag: None,
            hovering: false,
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

    /// 每秒一次：讀最新的流量；還沒開始監看時在背景讀連線清單。
    pub(super) fn refresh(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let hold = self.hold();
        if self.traffic.refresh(&hold) {
            let task = cx
                .background_executor()
                .spawn(async { netcontrol::connected_programs() });
            cx.spawn_in(window, async move |this, cx| {
                let programs = task.await;
                let _ = this.update_in(cx, |view, window, cx| {
                    let hold = view.hold();
                    view.traffic.set_connected(programs, &hold);
                    view.relayout(window, cx);
                });
            })
            .detach();
        }
        self.relayout(window, cx);
    }

    fn hold(&self) -> ListHold {
        ListHold {
            keep_order: self.hovering && self.selected.is_none(),
            pinned: self.selected.iter().cloned().collect(),
        }
    }

    fn relayout(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let height = self.desired_height();
        if (height - self.height).abs() > 0.5 {
            self.height = height;
            place(window, cx, self.anchor, height);
        }
        cx.notify();
    }

    // ---------- 動作 ----------

    fn start(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (cmd_tx, anchor) = (self.cmd_tx.clone(), self.anchor);
        netcontrol::start(self.traffic.rules.clone(), move || {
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

    /// 改正在看的軟體的限制並存起來。
    fn change(&mut self, change: impl FnOnce(&mut Rule)) {
        if let Some(key) = &self.selected {
            self.traffic.change(key, change);
            self.save();
        }
    }

    fn save(&self) {
        let rules = self.traffic.rules.clone();
        persist(&self.cmd_tx, |s| s.net_rules = rules);
    }

    /// 設定上限並立刻套用；`save` 為 false 時（拖曳中）先不寫設定檔。
    fn set_limit(&mut self, which: Limit, limit: Option<u64>, save: bool) {
        if let Some(key) = &self.selected {
            self.traffic.set_limit(key, which, limit);
            if save {
                self.save();
            }
        }
    }

    fn end_drag(&mut self) {
        if self.drag.take().is_some() {
            self.save();
        }
    }

    // ---------- 版面高度 ----------

    fn notice_lines(&self) -> usize {
        match self.traffic.phase {
            Phase::Starting(_) => 1,
            Phase::Failed(_) => 3,
            Phase::Off | Phase::On => 2,
        }
    }

    fn notice_height(&self, notice: &Notice) -> f32 {
        let button = if notice.button.is_some() {
            BUTTON_H + 8.0
        } else {
            0.0
        };
        self.notice_lines() as f32 * LINE_H + button + 8.0
    }

    fn desired_height(&self) -> f32 {
        let notice = self
            .traffic
            .notice()
            .map_or(0.0, |n| self.notice_height(&n));
        let content = match self.selected.as_deref() {
            Some(key) => {
                let blockable = if netcontrol::can_block(key) {
                    SWITCH_H
                } else {
                    3.0 * LINE_H
                };
                let remove = if self.traffic.rule(key).is_active() {
                    DIVIDER_H + FOOTER_H
                } else {
                    0.0
                };
                3.0 * LINE_H + DIVIDER_H + blockable + 2.0 * LIMIT_H + remove
            }
            None => {
                let list = if self.traffic.programs.is_empty() {
                    EMPTY_H
                } else {
                    self.traffic.programs.len().min(VISIBLE_ROWS) as f32 * PROGRAM_H
                };
                let footer = if self.traffic.is_running() {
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
            .h(px(self.notice_height(&notice)))
            .pb(px(8.))
            .child(
                div()
                    .h(px(self.notice_lines() as f32 * LINE_H))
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
            .child(speed("↓", "全部下載", self.traffic.total.map(|t| t.down)))
            .child(speed("↑", "全部上傳", self.traffic.total.map(|t| t.up)))
    }

    /// 清單裡的一列。
    fn render_program(&self, program: &Program, cx: &mut Context<Self>) -> Stateful<Div> {
        let palette = self.palette;
        let name = netcontrol::display_name(&program.path);
        let rule = self.traffic.rule(&program.key);
        let running = self.traffic.is_running();
        let limits = self.traffic.limits(&program.key);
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
                            .child(self.traffic.detail(program)),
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
        if self.traffic.programs.is_empty() {
            let text = if self.traffic.is_loading() {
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
        for program in &self.traffic.programs {
            list = list.child(self.render_program(program, cx));
        }
        let mut page = div()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .child(self.render_total())
            .child(list);
        if self.traffic.is_running() {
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
        let fraction = limit_fraction(limit);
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
                    let limit = this.traffic.step_limit(&key, which, direction);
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
        let rule = self.traffic.rule(key);
        let program = self
            .traffic
            .program(key)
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
        let (speed, total) = if self.traffic.is_running() {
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
                                this.change(|rule| rule.blocked = !rule.blocked);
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
                        this.change(|rule| *rule = Rule::default());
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
            let hold = self.hold();
            self.traffic.update_list(&hold);
            self.relayout(window, cx);
        }
        was_open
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
        let settings = settings_button(
            "traffic-settings",
            palette,
            self.cmd_tx.clone(),
            TrayCommand::ShowNetwork,
            cx,
        );
        let head = match self.selected.as_deref() {
            None => header("網路", settings, palette),
            Some(key) => {
                let path = self.traffic.program(key).map_or(key, |p| p.path.as_str());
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
                    if which.of(&this.traffic.rule(&key)) != limit {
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
        if let Some(notice) = self.traffic.notice() {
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

    #[test]
    fn slider_position_matches_the_drawn_track() {
        let width = px(360.);
        assert_eq!(limit_from_x(px(360.), width), None);
        assert_eq!(limit_from_x(px(0.), width), limit_from_fraction(0.0));
        for step in 0..=20 {
            let fraction = step as f32 / 20.0;
            let x = LIMIT_LEFT + fraction * (360.0 - LIMIT_LEFT - LIMIT_RIGHT);
            // 避開剛好在兩格中間、浮點誤差會進到隔壁格的位置。
            let limit = limit_from_x(px(x + 0.01), width);
            assert_eq!(limit, limit_from_fraction(fraction + 1e-4));
        }
    }
}
