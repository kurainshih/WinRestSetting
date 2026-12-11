//! GPUI 介面（v0.1）。
//!
//! 兩個分頁：
//! - 音量：主音量＋逐程式音量（EarTrumpet 風格），每個項目有 − / ＋ 按鈕、
//!   靜音切換與音量長條。
//! - 螢幕：逐螢幕亮度（Twinkle Tray 風格），每個螢幕有 − / ＋ 按鈕與亮度長條，
//!   不支援 DDC/CI 的螢幕會標示原因。
//!
//! v0.1 的調整方式是按鈕步進（音量 ±5、亮度 ±5），拖曳滑桿是 v0.2 的工作，
//! 避免在 GPUI 0.3 剛獨立出來、API 還在變動時寫出脆弱的自訂拖曳邏輯。

use crate::audio::{self, AudioSession, MasterVolume};
use crate::display::{self, Monitor};
use crate::settings::{self, Settings};
use gpui::{Context, Div, Window, div, prelude::*, px, relative, rgb};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Tab {
    Volume,
    Display,
}

pub struct WinRestApp {
    tab: Tab,
    master: Option<MasterVolume>,
    sessions: Vec<AudioSession>,
    monitors: Vec<Monitor>,
    status: String,
    settings: Settings,
}

fn pct(volume: f32) -> String {
    format!("{}%", (volume * 100.0).round() as u32)
}

fn bar(fraction: f32, color: u32) -> Div {
    div()
        .relative()
        .h(px(10.))
        .w_full()
        .bg(rgb(0x33333d))
        .rounded_md()
        .child(
            div()
                .h_full()
                .w(relative(fraction.clamp(0.0, 1.0)))
                .bg(rgb(color))
                .rounded_md(),
        )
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
    pub fn new() -> Self {
        let mut app = Self {
            tab: Tab::Volume,
            master: None,
            sessions: Vec::new(),
            monitors: Vec::new(),
            status: String::new(),
            settings: settings::load(),
        };
        app.refresh();
        if !cfg!(windows) {
            app.status = "非 Windows 環境：顯示範例資料，實際調整僅在 Windows 上生效。".to_string();
        }
        app
    }

    fn refresh(&mut self) {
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

    fn persist(&mut self) {
        if let Err(e) = settings::save(&self.settings) {
            self.status = format!("儲存設定失敗：{e}");
        }
    }

    fn adjust_master(&mut self, delta: f32) {
        let Some(master) = &self.master else {
            return;
        };
        let next = (master.volume + delta).clamp(0.0, 1.0);
        match audio::controller().set_master_volume(next) {
            Ok(()) => {
                self.settings.master_volume = Some(next);
                self.persist();
                self.refresh();
            }
            Err(e) => self.status = e.to_string(),
        }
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
        let Some(session) = self.sessions.get(index).cloned() else {
            return;
        };
        let next = (session.volume + delta).clamp(0.0, 1.0);
        match audio::controller().set_session_volume(&session.id, next) {
            Ok(()) => {
                self.settings
                    .session_volumes
                    .insert(session.id.clone(), next);
                self.persist();
                self.refresh();
            }
            Err(e) => self.status = e.to_string(),
        }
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
        let Some(monitor) = self.monitors.get(index).cloned() else {
            return;
        };
        if !monitor.supports_ddc {
            self.status = format!("{} 不支援 DDC/CI，無法調整亮度。", monitor.name);
            return;
        }
        let next = (monitor.brightness_percent() as i32 + delta).clamp(0, 100) as u32;
        match display::controller().set_brightness(&monitor.id, next) {
            Ok(()) => {
                self.settings
                    .monitor_brightness
                    .insert(monitor.id.clone(), next);
                self.persist();
                self.refresh();
            }
            Err(e) => self.status = e.to_string(),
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
    }

    fn render_volume_tab(&self, cx: &mut Context<Self>) -> Div {
        let mut column = div().flex().flex_col().gap_3();
        if let Some(master) = &self.master {
            let muted_label = if master.muted {
                "取消靜音"
            } else {
                "靜音"
            };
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
                                pct(master.volume)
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
                    .child(bar(master.volume, 0x4f8cff)),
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
                            .child(div().text_color(rgb(0x9a9aa3)).child(if session.muted {
                                "已靜音".to_string()
                            } else {
                                pct(session.volume)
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
                    .child(bar(session.volume, 0x3fb27f)),
            );
        }
        if self.sessions.is_empty() {
            column = column.child(
                div()
                    .text_color(rgb(0x9a9aa3))
                    .child("目前沒有正在發聲的程式。播放音樂或影片後按「重新整理」。".to_string()),
            );
        }
        column
    }

    fn render_display_tab(&self, cx: &mut Context<Self>) -> Div {
        let mut column = div().flex().flex_col().gap_3();
        for (index, monitor) in self.monitors.iter().enumerate() {
            let percent = monitor.brightness_percent();
            column =
                column.child(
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
                                        .text_color(rgb(0xe8e8ea))
                                        .child(monitor.name.clone()),
                                )
                                .child(div().text_color(rgb(0x9a9aa3)).child(
                                    if monitor.supports_ddc {
                                        format!("{percent}%")
                                    } else {
                                        "不支援 DDC/CI".to_string()
                                    },
                                ))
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
                        .child(bar(percent as f32 / 100.0, 0xffb020)),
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
            div()
                .text_sm()
                .text_color(rgb(0x9a9aa3))
                .child("亮度經 DDC/CI（VCP 0x10）調整；不支援 DDC/CI 的螢幕無法調整，筆電內建螢幕支援排入 v0.2。".to_string()),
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
