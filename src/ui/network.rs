//! 設定視窗的「網路」頁：工作列網速、流量監看的開始與停止、各軟體的限速與斷網。
//!
//! 清單、文字與限制跟工作列的網路面板共用 `traffic.rs`，限制都存在 `settings.json` 的
//! `net_rules`：在這裡改的，面板下次打開就看得到；面板改的，這裡會收到
//! `TrayCommand::SettingsChanged` 重讀。

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;
use std::time::Duration;

use gpui::{
    Bounds, Context, Div, MouseButton, MouseDownEvent, Pixels, Stateful, Task, canvas, div,
    prelude::*, px,
};

use super::{WinRestApp, fraction_in_bounds};
use crate::fluent::{self, ButtonKind, Glyph, Theme};
use crate::netcontrol::{self, Phase, Program, Rule, Rules};
use crate::netspeed::format_rate;
use crate::settings;
use crate::taskbar_speed;
use crate::traffic::{
    Limit, ListHold, Traffic, limit_fraction, limit_from_fraction, limit_text, total_text,
};
use crate::tray::{self, TrayRequest};

const REFRESH_INTERVAL: Duration = Duration::from_secs(1);
/// 滑桿左邊的限制文字寬度（放得下「100 MB/s（約 839 Mbps）」）。
const LIMIT_TEXT_W: f32 = 176.0;

/// 哪個軟體（key）的哪一條滑桿。用 key 不用清單位置：清單每秒會重新排序。
type LimitTarget = (String, Limit);

pub(super) struct NetworkPage {
    traffic: Traffic,
    drag: Option<LimitTarget>,
    /// 滑鼠在清單上：暫時不重新排序。
    hovering: bool,
    /// 每條滑桿上一次畫出來的位置，拖曳時換算比例用。
    bounds: Rc<RefCell<HashMap<LimitTarget, Bounds<Pixels>>>>,
    /// 每秒更新；離開這一頁就停掉。
    tick: Option<Task<()>>,
}

impl NetworkPage {
    pub(super) fn new(rules: Rules) -> Self {
        Self {
            traffic: Traffic::new(rules),
            drag: None,
            hovering: false,
            bounds: Rc::default(),
            tick: None,
        }
    }

    pub(super) fn is_dragging(&self) -> bool {
        self.drag.is_some()
    }

    pub(super) fn set_rules(&mut self, rules: Rules) {
        self.traffic.rules = rules;
    }

    /// 離開這一頁。
    pub(super) fn stop(&mut self) {
        self.tick = None;
        self.hovering = false;
    }

    /// 下一次更新時重讀連線清單（「重新整理」）。
    pub(super) fn reload(&mut self) {
        self.traffic.reread();
    }

    fn fraction_at(&self, target: &LimitTarget, x: Pixels) -> Option<f32> {
        fraction_in_bounds(*self.bounds.borrow().get(target)?, x)
    }
}

/// 展開中的軟體在 `WinRestApp::expanded` 裡的 key。
fn card_key(program: &str) -> String {
    format!("net:{program}")
}

impl WinRestApp {
    /// 切到「網路」頁：馬上讀一次，之後每秒更新，直到離開。
    pub(super) fn start_network(&mut self, cx: &mut Context<Self>) {
        self.network.traffic.restart();
        self.refresh_network(cx);
        self.network.tick = Some(cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(REFRESH_INTERVAL).await;
                let updated = this.update(cx, |app, cx| {
                    // 藏在系統匣或最小化時沒人在看，不用更新。
                    if tray::main_window_visible() {
                        app.refresh_network(cx);
                    }
                });
                if updated.is_err() {
                    break;
                }
            }
        }));
    }

    fn refresh_network(&mut self, cx: &mut Context<Self>) {
        let hold = self.network_hold();
        if self.network.traffic.refresh(&hold) {
            let task = cx
                .background_executor()
                .spawn(async { netcontrol::connected_programs() });
            cx.spawn(async move |this, cx| {
                let programs = task.await;
                let _ = this.update(cx, |app, cx| {
                    let hold = app.network_hold();
                    app.network.traffic.set_connected(programs, &hold);
                    cx.notify();
                });
            })
            .detach();
        }
        cx.notify();
    }

    fn network_hold(&self) -> ListHold {
        ListHold {
            keep_order: self.network.hovering || self.network.is_dragging(),
            pinned: self
                .network
                .traffic
                .programs
                .iter()
                .filter(|p| self.expanded.contains(&card_key(&p.key)))
                .map(|p| p.key.clone())
                .collect(),
        }
    }

    // ---------- 操作 ----------

    fn toggle_net_speed(&mut self) {
        let enabled = !self.settings.net_speed_taskbar;
        self.settings.net_speed_taskbar = enabled;
        self.persist();
        taskbar_speed::set_enabled(enabled);
        if let Some(tx) = &self.tray_tx {
            let _ = tx.send(TrayRequest::SyncNetSpeedCheckbox(enabled));
        }
        self.status = if enabled {
            "已開啟工作列網速。".to_string()
        } else {
            "已關閉工作列網速。".to_string()
        };
    }

    fn start_monitoring(&mut self) {
        // 這一頁每秒都會讀狀態，不用另外通知。
        netcontrol::start(self.network.traffic.rules.clone(), || {});
        self.network.traffic.phase = netcontrol::state().phase;
    }

    /// 改一個軟體的限制、立刻套用並存起來。
    fn change_rule(&mut self, key: &str, change: impl FnOnce(&mut Rule)) {
        self.network.traffic.change(key, change);
        self.save_rules();
    }

    /// 只換掉設定檔裡的 `net_rules`，再把整份重讀回來（拖曳期間別處可能改過其他設定）。
    fn save_rules(&mut self) {
        let rules = self.network.traffic.rules.clone();
        match settings::update(|s| s.net_rules = rules) {
            Ok(()) => self.settings = settings::load(),
            Err(e) => self.status = format!("儲存設定失敗：{e}"),
        }
    }

    /// 拖曳中：依滑鼠位置改限制並立刻套用，放開才存檔。回傳有沒有變。
    pub(super) fn drag_limit(&mut self, x: Pixels) -> bool {
        let Some(target) = self.network.drag.clone() else {
            return false;
        };
        let Some(fraction) = self.network.fraction_at(&target, x) else {
            return false;
        };
        let (key, which) = target;
        let limit = limit_from_fraction(fraction);
        if which.of(&self.network.traffic.rule(&key)) == limit {
            return false;
        }
        self.network.traffic.set_limit(&key, which, limit);
        true
    }

    pub(super) fn end_limit_drag(&mut self) {
        if self.network.drag.take().is_some() {
            self.save_rules();
        }
    }

    // ---------- 畫面 ----------

    pub(super) fn render_network_page(&self, t: Theme, cx: &mut Context<Self>) -> Div {
        let traffic = &self.network.traffic;
        let mut list = fluent::group().id("network-programs").on_hover(cx.listener(
            |this, hovering: &bool, _, _| {
                this.network.hovering = *hovering;
            },
        ));
        if traffic.programs.is_empty() {
            let text = if traffic.is_loading() {
                "正在讀取連線…"
            } else {
                "目前沒有軟體在使用網路"
            };
            list = list.child(fluent::card_row(t, Some(Glyph::Apps), text, None, div()));
        }
        for program in &traffic.programs {
            list = list.child(self.render_network_program(t, cx, program));
        }
        div()
            .flex()
            .flex_col()
            .child(fluent::group_header(t, "工作列"))
            .child(fluent::group().child(self.render_net_speed_card(t, cx)))
            .child(fluent::group_header(t, "流量監看與限制"))
            .child(
                fluent::group()
                    .child(self.render_monitor_card(t, cx))
                    .child(self.render_total_card(t)),
            )
            .child(fluent::group_header(t, "各軟體"))
            .child(list)
            .child(fluent::caption(
                t,
                "跟工作列的網路面板是同一份清單與限制。限制只在監看運作中有效；\
                 停止監看或離開 WinRestSetting，所有軟體都會馬上恢復正常。",
            ))
    }

    fn render_net_speed_card(&self, t: Theme, cx: &mut Context<Self>) -> Div {
        let on = self.settings.net_speed_taskbar;
        let mut card = fluent::card_shell(t).child(fluent::row_inner(
            t,
            Some(fluent::icon(Glyph::Globe, t.text)),
            "工作列網速",
            Some(
                "在通知區域左邊每秒更新上傳 ↑ 與下載 ↓ 速度，旁邊是音量與螢幕按鈕；\
                 點網速會打開網路面板。關掉時兩個按鈕回到系統匣。"
                    .to_string(),
            ),
            self.switch(t, cx, "net-speed-toggle".into(), Some(on), |this| {
                this.toggle_net_speed()
            }),
        ));
        if on && let Some(problem) = taskbar_speed::status().problem {
            card = card.child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(8.))
                    .pl(px(fluent::CARD_INDENT))
                    .pr(px(fluent::CARD_PAD_X))
                    .pb(px(12.))
                    .child(fluent::small_icon(Glyph::Warning, t.warning))
                    .child(div().text_xs().text_color(t.warning).child(format!(
                        "{problem}。音量與螢幕按鈕已移回系統匣，網速顯示在太陽圖示的游標提示裡。"
                    ))),
            );
        }
        card
    }

    /// 監看的狀態與「開始／停止」。
    fn render_monitor_card(&self, t: Theme, cx: &mut Context<Self>) -> Div {
        let traffic = &self.network.traffic;
        let title = match traffic.phase {
            Phase::Off => "監看還沒開始",
            Phase::Starting(_) => "正在啟動監看",
            Phase::On => "監看運作中",
            Phase::Failed(_) => "監看沒有在運作",
        };
        let glyph = if matches!(traffic.phase, Phase::Failed(_)) {
            Glyph::Warning
        } else {
            Glyph::Shield
        };
        let (text, control) = match traffic.notice() {
            Some(notice) => (
                notice.text,
                notice.button.map(|label| {
                    self.button(
                        t,
                        cx,
                        "network-start".to_string(),
                        label,
                        ButtonKind::Standard,
                        |this| this.start_monitoring(),
                    )
                }),
            ),
            None => (
                "每秒更新各軟體的速度，設定的限制馬上生效。".to_string(),
                Some(self.button(
                    t,
                    cx,
                    "network-stop".to_string(),
                    "停止監看",
                    ButtonKind::Standard,
                    |_| netcontrol::stop(),
                )),
            ),
        };
        fluent::card_row(
            t,
            Some(glyph),
            title,
            Some(text),
            div().flex().children(control),
        )
    }

    fn render_total_card(&self, t: Theme) -> Div {
        let total = self.network.traffic.total;
        let rate = |value: Option<f64>| value.map_or_else(|| "—".to_string(), format_rate);
        fluent::card_row(
            t,
            Some(Glyph::Speed),
            "整台電腦的速度",
            None,
            div()
                .flex()
                .flex_row()
                .gap(px(8.))
                .child(fluent::value_text(
                    t,
                    format!("↓ {}", rate(total.map(|s| s.down))),
                    110.0,
                ))
                .child(fluent::value_text(
                    t,
                    format!("↑ {}", rate(total.map(|s| s.up))),
                    110.0,
                )),
        )
    }

    /// 一個軟體：標題列是速度與限制摘要，展開後可以斷網、限速。
    fn render_network_program(&self, t: Theme, cx: &mut Context<Self>, program: &Program) -> Div {
        let traffic = &self.network.traffic;
        let name = netcontrol::display_name(&program.path);
        let badge = fluent::app_badge(&name);
        let detail = Some(traffic.detail(program));
        let total = program.down_total + program.up_total;
        let summary = match traffic.limits(&program.key) {
            limits if !limits.is_empty() => Some(limits.join("　")),
            _ if total > 0 => Some(format!("累計 {}", total_text(total))),
            _ => None,
        };
        let card = fluent::card_shell(t);
        // 對應不到程式的流量只能看，不能限制。
        if !netcontrol::can_limit(&program.key) {
            let summary = div()
                .text_sm()
                .text_color(t.text_secondary)
                .children(summary);
            return card.child(fluent::row_inner(t, Some(badge), name, detail, summary));
        }
        let key = card_key(&program.key);
        let expanded = self.expanded.contains(&key);
        let card = card.child(self.expander_header(t, cx, key, Some(badge), name, detail, summary));
        if !expanded {
            return card;
        }
        let rule = traffic.rule(&program.key);
        let card = if netcontrol::can_block(&program.key) {
            let key = program.key.clone();
            card.child(fluent::sub_row(
                t,
                "允許連上網路",
                Some(if rule.blocked {
                    "已斷網，打開後馬上恢復".to_string()
                } else {
                    "關掉後這個軟體完全不能上網".to_string()
                }),
                self.switch(
                    t,
                    cx,
                    format!("network-allow-{key}"),
                    Some(!rule.blocked),
                    move |this| this.change_rule(&key, |rule| rule.blocked = !rule.blocked),
                ),
            ))
        } else {
            card.child(fluent::sub_row(
                t,
                "只能限速",
                Some(
                    "這是 Windows 自己的服務（例如查網址、對時、更新），斷網會讓其他軟體也不能上網。"
                        .to_string(),
                ),
                div(),
            ))
        };
        let reset = rule.is_active().then(|| {
            let key = program.key.clone();
            self.button(
                t,
                cx,
                format!("network-reset-{key}"),
                "移除限制",
                ButtonKind::Standard,
                move |this| this.change_rule(&key, |rule| *rule = Rule::default()),
            )
        });
        card.child(self.render_limit_row(t, cx, &program.key, Limit::Down, &rule))
            .child(self.render_limit_row(t, cx, &program.key, Limit::Up, &rule))
            .child(fluent::sub_row(
                t,
                "程式位置",
                Some(program.path.clone()),
                div().flex().children(reset),
            ))
    }

    /// 「最大下載」或「最大上傳」：限制文字＋滑桿（最右邊是不限）。
    fn render_limit_row(
        &self,
        t: Theme,
        cx: &mut Context<Self>,
        key: &str,
        which: Limit,
        rule: &Rule,
    ) -> Div {
        let title = match which {
            Limit::Down => "最大下載",
            Limit::Up => "最大上傳",
        };
        let limit = which.of(rule);
        fluent::sub_row(
            t,
            title,
            None,
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap(px(12.))
                .child(fluent::value_text(t, limit_text(limit), LIMIT_TEXT_W))
                .child(self.limit_slider(
                    t,
                    cx,
                    (key.to_string(), which),
                    limit_fraction(limit),
                    !rule.blocked,
                )),
        )
    }

    /// 不接滾輪：清單很長，捲動頁面時滑過去會不小心把軟體限速。
    fn limit_slider(
        &self,
        t: Theme,
        cx: &mut Context<Self>,
        target: LimitTarget,
        fraction: f32,
        enabled: bool,
    ) -> Stateful<Div> {
        let bounds = self.network.bounds.clone();
        let (for_down, for_paint) = (target.clone(), target.clone());
        div()
            .id(format!("limit-{target:?}"))
            .relative()
            .flex()
            .flex_none()
            .flex_row()
            .items_center()
            .w(px(fluent::SLIDER_W))
            .h(px(32.))
            .when(enabled, |slider| {
                slider.cursor_pointer().on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, event: &MouseDownEvent, _, cx| {
                        this.network.drag = Some(for_down.clone());
                        this.drag_limit(event.position.x);
                        cx.notify();
                    }),
                )
            })
            .child(fluent::slider_track(t, fraction, enabled))
            .child(
                canvas(
                    move |area, _, _| {
                        bounds.borrow_mut().insert(for_paint, area);
                    },
                    |_, _, _, _| {},
                )
                .absolute()
                .top_0()
                .left_0()
                .size_full(),
            )
    }
}
