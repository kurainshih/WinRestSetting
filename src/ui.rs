//! GPUI 介面（v0.2）。
//!
//! 兩個分頁：
//! - 音量：主音量＋逐程式音量（EarTrumpet 風格），每個項目有拖曳滑桿、
//!   − / ＋ 按鈕、靜音切換。
//! - 螢幕：逐螢幕亮度（Twinkle Tray 風格），每個螢幕有拖曳滑桿與 − / ＋ 按鈕，
//!   不支援 DDC/CI 與 WMI 的螢幕會標示原因。
//!
//! 拖曳滑桿的實作方式：滑桿軌道固定在卡片內，左邊距是根容器 padding（16px）
//! 加卡片 padding（12px）＝ 28px，軌道寬度＝視窗寬度 − 56px；
//! 滑鼠按下時依點擊位置換算比例，拖曳時由根容器的 mouse move 事件
//! 持續更新（就算指標移出軌道也繼續跟隨），放開時才把設定寫入磁碟。
//! 這比在 render 時猜軌道 bounds 可靠，因為 GPUI 的元素 bounds 只在
//! paint 階段才知道，view 層拿不到。

use std::sync::mpsc;

use crate::audio::{self, AudioSession, MasterVolume};
use crate::display::{self, BrightnessSource, Monitor};
use crate::settings::{self, Settings};
use crate::startup;
use crate::tray::TrayRequest;
use gpui::{
    Context, Div, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, Pixels, Stateful,
    Window, div, prelude::*, px, relative, rgb,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Tab {
    Volume,
    Display,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum DragKind {
    Master,
    Session,
    Monitor,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct DragTarget {
    kind: DragKind,
    index: usize,
}

/// 滑桿軌道在視窗座標中的左邊距（根容器 padding 16px ＋ 卡片 padding 12px），
/// 軌道寬度＝視窗寬度 − 2 × 28px。
const TRACK_INSET: f32 = 28.0;

fn fraction_from_position(position_x: Pixels, window_width: Pixels) -> f32 {
    let width = window_width - px(TRACK_INSET * 2.0);
    if width <= px(0.) {
        return 0.0;
    }
    ((position_x - px(TRACK_INSET)) / width).clamp(0.0, 1.0)
}

fn pct(volume: f32) -> String {
    format!("{}%", (volume * 100.0).round() as u32)
}

pub struct WinRestApp {
    tab: Tab,
    master: Option<MasterVolume>,
    sessions: Vec<AudioSession>,
    monitors: Vec<Monitor>,
    status: String,
    settings: Settings,
    drag: Option<DragTarget>,
    tray_tx: Option<mpsc::Sender<TrayRequest>>,
    startup_enabled: bool,
}

fn step_button(label: &str) -> Div {
    div()
        .px_3()
        .py_1()
        .bg(rgb(0x2e2e38))
        .rounded_md()
        .text_color(rgb(0xe8e8ea))
        .child(label.to_string())
}

impl WinRestApp {
    pub fn new(tray_tx: Option<mpsc::Sender<TrayRequest>>) -> Self {
        let mut app = Self {
            tab: Tab::Volume,
            master: None,
            sessions: Vec::new(),
            monitors: Vec::new(),
            status: String::new(),
            settings: settings::load(),
            drag: None,
            tray_tx,
            startup_enabled: startup::is_enabled(),
        };
        app.refresh();
        if cfg!(windows) {
            app.apply_saved();
        } else {
            app.status = "非 Windows 環境：顯示範例資料，實際調整僅在 Windows 上生效。".to_string();
        }
        app
    }

    pub fn refresh(&mut self) {
        let audio = audio::controller();
        match audio.master() {
            Ok(master) => self.master = Some(master),
            Err(e) => self.status = e.to_string(),
        }
        match audio.sessions() {
            Ok(sessions) => self.sessions = sessions,
            Err(e) => self.status = e.to_string(),
        }
        let display = display::controller();
        match display.monitors() {
            Ok(monitors) => self.monitors = monitors,
            Err(e) => self.status = e.to_string(),
        }
        if self.status.is_empty() {
            self.status = format!(
                "已載入：{} 個音訊工作階段、{} 台螢幕。",
                self.sessions.len(),
                self.monitors.len()
            );
        }
    }

    pub fn set_startup_enabled(&mut self, enabled: bool) {
        self.startup_enabled = enabled;
    }

    pub fn set_status(&mut self, message: String) {
        self.status = message;
    }

    /// 啟動時套用上次的設定。程式沒在跑的工作階段直接跳過（不算失敗），
    /// 套用完重新讀取一次實際狀態，讓畫面顯示真正的數值。
    fn apply_saved(&mut self) {
        let mut applied_master = false;
        let mut applied_sessions = 0usize;
        let mut applied_monitors = 0usize;
        let mut failed: Vec<&str> = Vec::new();

        if let Some(volume) = self.settings.master_volume {
            match audio::controller().set_master_volume(volume) {
                Ok(()) => applied_master = true,
                Err(_) => failed.push("主音量"),
            }
        }
        for (process_name, volume) in self.settings.session_volumes.clone() {
            let targets: Vec<AudioSession> = self
                .sessions
                .iter()
                .filter(|s| s.process_name.eq_ignore_ascii_case(&process_name))
                .cloned()
                .collect();
            if targets.is_empty() {
                continue;
            }
            let mut ok = true;
            for target in targets {
                if audio::controller()
                    .set_session_volume(&target.id, volume)
                    .is_err()
                {
                    ok = false;
                }
            }
            if ok {
                applied_sessions += 1;
            } else {
                failed.push("程式音量");
            }
        }
        for (monitor_id, percent) in self.settings.monitor_brightness.clone() {
            if !self.monitors.iter().any(|m| m.id == monitor_id) {
                continue;
            }
            match display::controller().set_brightness(&monitor_id, percent) {
                Ok(()) => applied_monitors += 1,
                Err(_) => failed.push("螢幕亮度"),
            }
        }
        self.refresh();
        if !applied_master && applied_sessions == 0 && applied_monitors == 0 && failed.is_empty() {
            self.status = "沒有可套用的上次設定。".to_string();
        } else {
            let mut parts = String::from("已套用上次設定：");
            if applied_master {
                parts.push_str("主音量、");
            }
            if applied_sessions > 0 {
                parts.push_str(&format!("{applied_sessions} 個程式音量、"));
            }
            if applied_monitors > 0 {
                parts.push_str(&format!("{applied_monitors} 台螢幕亮度、"));
            }
            parts.pop();
            parts.push('。');
            if !failed.is_empty() {
                parts.push_str(&format!("（{} 套用失敗）", failed.join("、")));
            }
            self.status = parts;
        }
    }

    fn persist(&mut self) {
        if let Err(e) = settings::save(&self.settings) {
            self.status = format!("儲存設定失敗：{e}");
        }
    }

    /// 設定主音量。`persist` 為 false 時只更新記憶體中的設定（拖曳中），
    /// 放開滑鼠時再由 `end_drag` 一次寫入磁碟。
    fn set_master_value(&mut self, value: f32, persist: bool) {
        let value = value.clamp(0.0, 1.0);
        match audio::controller().set_master_volume(value) {
            Ok(()) => {
                if let Some(master) = &mut self.master {
                    master.volume = value;
                }
                self.settings.master_volume = Some(value);
                if persist {
                    self.persist();
                }
            }
            Err(e) => self.status = e.to_string(),
        }
    }

    fn set_session_value(&mut self, index: usize, value: f32, persist: bool) {
        let Some(session) = self.sessions.get(index).cloned() else {
            return;
        };
        let value = value.clamp(0.0, 1.0);
        match audio::controller().set_session_volume(&session.id, value) {
            Ok(()) => {
                if let Some(local) = self.sessions.get_mut(index) {
                    local.volume = value;
                }
                self.settings
                    .session_volumes
                    .insert(session.process_name.clone(), value);
                if persist {
                    self.persist();
                }
            }
            Err(e) => self.status = e.to_string(),
        }
    }

    fn set_monitor_value(&mut self, index: usize, percent: u32, persist: bool) {
        let Some(monitor) = self.monitors.get(index).cloned() else {
            return;
        };
        if !monitor.adjustable() {
            self.status = format!("{} 無法調整亮度（DDC/CI 與 WMI 皆不支援）。", monitor.name);
            return;
        }
        let percent = percent.clamp(0, 100);
        match display::controller().set_brightness(&monitor.id, percent) {
            Ok(()) => {
                if let Some(local) = self.monitors.get_mut(index) {
                    local.brightness = percent * local.max_brightness / 100;
                }
                self.settings
                    .monitor_brightness
                    .insert(monitor.id.clone(), percent);
                if persist {
                    self.persist();
                }
            }
            Err(e) => self.status = e.to_string(),
        }
    }

    fn begin_drag(&mut self, target: DragTarget, fraction: f32) {
        self.apply_drag_value(target, fraction);
        self.drag = Some(target);
    }

    fn apply_drag_value(&mut self, target: DragTarget, fraction: f32) {
        match target.kind {
            DragKind::Master => self.set_master_value(fraction, false),
            DragKind::Session => self.set_session_value(target.index, fraction, false),
            DragKind::Monitor => {
                self.set_monitor_value(target.index, (fraction * 100.0).round() as u32, false)
            }
        }
    }

    fn end_drag(&mut self) {
        if self.drag.take().is_some() {
            self.persist();
        }
    }

    fn adjust_master(&mut self, delta: f32) {
        let Some(master) = &self.master else {
            return;
        };
        self.set_master_value(master.volume + delta, true);
    }

    fn toggle_master_mute(&mut self) {
        let Some(master) = &self.master else {
            return;
        };
        let next = !master.muted;
        match audio::controller().set_master_mute(next) {
            Ok(()) => self.refresh(),
            Err(e) => self.status = e.to_string(),
        }
    }

    fn adjust_session(&mut self, index: usize, delta: f32) {
        let Some(session) = self.sessions.get(index) else {
            return;
        };
        self.set_session_value(index, session.volume + delta, true);
    }

    fn toggle_session_mute(&mut self, index: usize) {
        let Some(session) = self.sessions.get(index).cloned() else {
            return;
        };
        let next = !session.muted;
        match audio::controller().set_session_mute(&session.id, next) {
            Ok(()) => self.refresh(),
            Err(e) => self.status = e.to_string(),
        }
    }

    fn adjust_monitor(&mut self, index: usize, delta: i32) {
        let Some(monitor) = self.monitors.get(index) else {
            return;
        };
        let next = (monitor.brightness_percent() as i32 + delta).clamp(0, 100) as u32;
        self.set_monitor_value(index, next, true);
    }

    /// 拖曳滑桿：外層是 22px 高的點擊區，內層是 10px 高的軌道，
    /// 填滿部分右端有一顆圓形把手。
    fn slider(
        &self,
        cx: &mut Context<Self>,
        target: DragTarget,
        fraction: f32,
        color: u32,
    ) -> Stateful<Div> {
        let fraction = fraction.clamp(0.0, 1.0);
        div()
            .flex()
            .flex_row()
            .items_center()
            .h(px(22.))
            .w_full()
            .id(format!("slider-{target:?}"))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                    let fraction =
                        fraction_from_position(event.position.x, window.bounds().size.width);
                    this.begin_drag(target, fraction);
                    cx.notify();
                }),
            )
            .child(
                div()
                    .relative()
                    .h(px(10.))
                    .w_full()
                    .bg(rgb(0x33333d))
                    .rounded_md()
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .justify_end()
                            .items_center()
                            .h_full()
                            .w(relative(fraction))
                            .bg(rgb(color))
                            .rounded_md()
                            .child(
                                div()
                                    .w(px(14.))
                                    .h(px(14.))
                                    .mr(px(-7.))
                                    .bg(rgb(0xffffff))
                                    .rounded_full(),
                            ),
                    ),
            )
    }

    fn toggle_startup(&mut self) {
        let enabled = !self.startup_enabled;
        match startup::set_enabled(enabled) {
            Ok(()) => {
                self.startup_enabled = enabled;
                if let Some(tx) = &self.tray_tx {
                    let _ = tx.send(TrayRequest::SyncStartupCheckbox(enabled));
                }
                self.status = if enabled {
                    "已啟用開機啟動。".to_string()
                } else {
                    "已停用開機啟動。".to_string()
                };
            }
            Err(e) => self.status = e,
        }
    }

    fn hide_to_tray(&mut self) {
        #[cfg(windows)]
        {
            crate::tray::hide_main_window();
            self.status = "已隱藏到系統匣。點一下匣圖示可再顯示主視窗。".to_string();
        }
        #[cfg(not(windows))]
        {
            self.status = "系統匣僅支援 Windows。".to_string();
        }
    }

    fn render_header(&self, cx: &mut Context<Self>) -> Div {
        let volume_active = self.tab == Tab::Volume;
        let display_active = self.tab == Tab::Display;
        div()
            .flex()
            .flex_row()
            .items_center()
            .gap_3()
            .child(
                div()
                    .text_lg()
                    .text_color(rgb(0xffffff))
                    .child("WinRestSetting".to_string()),
            )
            .child(
                div()
                    .px_3()
                    .py_1()
                    .rounded_md()
                    .bg(rgb(if volume_active { 0x4f8cff } else { 0x2e2e38 }))
                    .text_color(rgb(0xffffff))
                    .id("tab-volume")
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.tab = Tab::Volume;
                        cx.notify();
                    }))
                    .child("音量".to_string()),
            )
            .child(
                div()
                    .px_3()
                    .py_1()
                    .rounded_md()
                    .bg(rgb(if display_active { 0x4f8cff } else { 0x2e2e38 }))
                    .text_color(rgb(0xffffff))
                    .id("tab-display")
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.tab = Tab::Display;
                        cx.notify();
                    }))
                    .child("螢幕亮度".to_string()),
            )
            .child(div().flex_1().child("".to_string()))
            .child(
                div()
                    .px_3()
                    .py_1()
                    .rounded_md()
                    .bg(rgb(0x2e2e38))
                    .text_color(rgb(0xe8e8ea))
                    .id("refresh")
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.refresh();
                        cx.notify();
                    }))
                    .child("重新整理".to_string()),
            )
            .child(
                div()
                    .px_3()
                    .py_1()
                    .rounded_md()
                    .bg(rgb(if self.startup_enabled {
                        0x4f8cff
                    } else {
                        0x2e2e38
                    }))
                    .text_color(rgb(0xffffff))
                    .id("startup-toggle")
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.toggle_startup();
                        cx.notify();
                    }))
                    .child(if self.startup_enabled {
                        "開機啟動 ✓".to_string()
                    } else {
                        "開機啟動".to_string()
                    }),
            )
            .child(
                div()
                    .px_3()
                    .py_1()
                    .rounded_md()
                    .bg(rgb(0x2e2e38))
                    .text_color(rgb(0xe8e8ea))
                    .id("hide-to-tray")
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.hide_to_tray();
                        cx.notify();
                    }))
                    .child("隱藏到系統匣".to_string()),
            )
    }

    fn render_volume_tab(&self, cx: &mut Context<Self>) -> Div {
        let mut column = div().flex().flex_col().gap_3();
        if let Some(master) = &self.master {
            let muted_label = if master.muted {
                "取消靜音"
            } else {
                "靜音"
            };
            let volume = master.volume;
            column = column.child(
                div()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .p_3()
                    .bg(rgb(0x232329))
                    .rounded_lg()
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap_3()
                            .child(
                                div()
                                    .flex_1()
                                    .text_color(rgb(0xffffff))
                                    .child(format!("主音量 · {}", master.device_name)),
                            )
                            .child(div().text_color(rgb(0xe8e8ea)).child(if master.muted {
                                "已靜音".to_string()
                            } else {
                                pct(volume)
                            }))
                            .child(step_button("−").id("master-down").on_click(cx.listener(
                                |this, _, _, cx| {
                                    this.adjust_master(-0.05);
                                    cx.notify();
                                },
                            )))
                            .child(step_button("＋").id("master-up").on_click(cx.listener(
                                |this, _, _, cx| {
                                    this.adjust_master(0.05);
                                    cx.notify();
                                },
                            )))
                            .child(step_button(muted_label).id("master-mute").on_click(
                                cx.listener(|this, _, _, cx| {
                                    this.toggle_master_mute();
                                    cx.notify();
                                }),
                            )),
                    )
                    .child(self.slider(
                        cx,
                        DragTarget {
                            kind: DragKind::Master,
                            index: 0,
                        },
                        volume,
                        0x4f8cff,
                    )),
            );
        }
        for (index, session) in self.sessions.iter().enumerate() {
            let muted_label = if session.muted {
                "取消靜音"
            } else {
                "靜音"
            };
            let title = if session.is_system_sounds {
                format!("{}（系統音效）", session.name)
            } else {
                format!(
                    "{} · {} (PID {})",
                    session.name, session.process_name, session.process_id
                )
            };
            let volume = session.volume;
            let muted = session.muted;
            column = column.child(
                div()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .p_3()
                    .bg(rgb(0x232329))
                    .rounded_lg()
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap_3()
                            .child(div().flex_1().text_color(rgb(0xe8e8ea)).child(title))
                            .child(div().text_color(rgb(0x9a9aa3)).child(if muted {
                                "已靜音".to_string()
                            } else {
                                pct(volume)
                            }))
                            .child(
                                step_button("−")
                                    .id(format!("session-{index}-down"))
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.adjust_session(index, -0.05);
                                        cx.notify();
                                    })),
                            )
                            .child(
                                step_button("＋")
                                    .id(format!("session-{index}-up"))
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.adjust_session(index, 0.05);
                                        cx.notify();
                                    })),
                            )
                            .child(
                                step_button(muted_label)
                                    .id(format!("session-{index}-mute"))
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.toggle_session_mute(index);
                                        cx.notify();
                                    })),
                            ),
                    )
                    .child(self.slider(
                        cx,
                        DragTarget {
                            kind: DragKind::Session,
                            index,
                        },
                        volume,
                        0x3fb27f,
                    )),
            );
        }
        if self.sessions.is_empty() {
            column = column.child(
                div()
                    .text_color(rgb(0x9a9aa3))
                    .child("目前沒有正在發聲的程式。播放音樂或影片後按「重新整理」。".to_string()),
            );
        }
        column.child(
            div()
                .text_sm()
                .text_color(rgb(0x9a9aa3))
                .child(
                    "全域快捷鍵：Ctrl+Alt+↑/↓ 音量 · Ctrl+Alt+M 靜音 ·                     Ctrl+Alt+Shift+↑/↓ 亮度（僅 Windows）。"
                        .to_string(),
                ),
        )
    }

    fn render_display_tab(&self, cx: &mut Context<Self>) -> Div {
        let mut column = div().flex().flex_col().gap_3();
        for (index, monitor) in self.monitors.iter().enumerate() {
            let percent = monitor.brightness_percent();
            let adjustable = monitor.adjustable();
            let source_label = match monitor.source {
                BrightnessSource::Wmi => " · WMI",
                BrightnessSource::Ddc => "",
            };
            let name = format!("{}{}", monitor.name, source_label);
            column = column.child(
                div()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .p_3()
                    .bg(rgb(0x232329))
                    .rounded_lg()
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap_3()
                            .child(div().flex_1().text_color(rgb(0xe8e8ea)).child(name))
                            .child(div().text_color(rgb(0x9a9aa3)).child(if adjustable {
                                format!("{percent}%")
                            } else {
                                "不支援".to_string()
                            }))
                            .child(
                                step_button("−")
                                    .id(format!("monitor-{index}-down"))
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.adjust_monitor(index, -5);
                                        cx.notify();
                                    })),
                            )
                            .child(
                                step_button("＋")
                                    .id(format!("monitor-{index}-up"))
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.adjust_monitor(index, 5);
                                        cx.notify();
                                    })),
                            ),
                    )
                    .child(self.slider(
                        cx,
                        DragTarget {
                            kind: DragKind::Monitor,
                            index,
                        },
                        percent as f32 / 100.0,
                        0xffb020,
                    )),
            );
        }
        if self.monitors.is_empty() {
            column = column.child(
                div()
                    .text_color(rgb(0x9a9aa3))
                    .child("找不到螢幕。".to_string()),
            );
        }
        column.child(
            div().text_sm().text_color(rgb(0x9a9aa3)).child(
                "亮度優先走 DDC/CI（VCP 0x10）；不支援 DDC/CI 的內建螢幕改走 WMI。\
                    拖曳滑桿可直接調整，− / ＋ 按鈕微調 5%。"
                    .to_string(),
            ),
        )
    }
}

impl Render for WinRestApp {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let content = match self.tab {
            Tab::Volume => self.render_volume_tab(cx),
            Tab::Display => self.render_display_tab(cx),
        };
        div()
            .flex()
            .flex_col()
            .gap_3()
            .p_4()
            .size_full()
            .bg(rgb(0x1a1a1f))
            .text_color(rgb(0xe8e8ea))
            .id("root")
            .on_mouse_move(cx.listener(|this, event: &MouseMoveEvent, window, cx| {
                if let Some(target) = this.drag {
                    let fraction =
                        fraction_from_position(event.position.x, window.bounds().size.width);
                    this.apply_drag_value(target, fraction);
                    cx.notify();
                }
            }))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, _event: &MouseUpEvent, _window, cx| {
                    this.end_drag();
                    cx.notify();
                }),
            )
            .on_mouse_up_out(
                MouseButton::Left,
                cx.listener(|this, _event: &MouseUpEvent, _window, cx| {
                    this.end_drag();
                    cx.notify();
                }),
            )
            .child(self.render_header(cx))
            .child(content)
            .child(
                div()
                    .text_sm()
                    .text_color(rgb(0x9a9aa3))
                    .child(self.status.clone()),
            )
    }
}
