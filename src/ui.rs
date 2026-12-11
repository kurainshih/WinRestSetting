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

use std::collections::HashSet;
use std::sync::mpsc;

use crate::audio::{self, AudioSession, MasterVolume};
use crate::display::{self, BrightnessSource, Monitor};
use crate::normalize;
use crate::settings::{self, ScheduleEntry, Settings};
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
    Settings,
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

/// 步進值在 [1, 5, 10, 25] 之間循環（設定分頁的 − / ＋ 用）。
fn cycle_step(current: u32, direction: i32) -> u32 {
    const STEPS: [u32; 4] = [1, 5, 10, 25];
    let pos = STEPS.iter().position(|&s| s == current).unwrap_or(1);
    let next = (pos as i32 + direction).clamp(0, STEPS.len() as i32 - 1) as usize;
    STEPS[next]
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
    /// 已看過的 process 名稱：新出現的工作階段會自動套用該程式的預設設定。
    seen_processes: HashSet<String>,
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
            seen_processes: HashSet::new(),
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
            Ok(sessions) => {
                // 新出現的工作階段：套用該程式的預設音量／靜音（設定分頁可改）。
                // 只在第一次看到該 process 名稱時套用，之後手動調整不會被覆寫。
                let mut applied = false;
                for session in &sessions {
                    if !self.seen_processes.contains(&session.process_name) {
                        self.seen_processes.insert(session.process_name.clone());
                        if let Some(&volume) =
                            self.settings.session_volumes.get(&session.process_name)
                            && (session.volume - volume).abs() > 0.01
                            && audio::controller()
                                .set_session_volume(&session.id, volume)
                                .is_ok()
                        {
                            applied = true;
                        }
                        if let Some(&muted) = self.settings.process_muted.get(&session.process_name)
                            && session.muted != muted
                            && audio::controller()
                                .set_session_mute(&session.id, muted)
                                .is_ok()
                        {
                            applied = true;
                        }
                    }
                }
                // 有套用就重讀一次，讓畫面顯示真正的數值。
                self.sessions = if applied {
                    audio.sessions().unwrap_or(sessions)
                } else {
                    sessions
                };
            }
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
        let percent = settings::clamp_monitor(&self.settings, &monitor.id, percent);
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

    /// − / ＋ 按鈕：一次調該程式的步進（設定分頁可改，預設 5%）。
    fn adjust_session(&mut self, index: usize, direction: i32) {
        let Some(session) = self.sessions.get(index).cloned() else {
            return;
        };
        let step = settings::process_step(&self.settings, &session.process_name) as f32 / 100.0;
        self.set_session_value(index, session.volume + step * direction as f32, true);
    }

    fn toggle_session_mute(&mut self, index: usize) {
        let Some(session) = self.sessions.get(index).cloned() else {
            return;
        };
        let next = !session.muted;
        match audio::controller().set_session_mute(&session.id, next) {
            Ok(()) => {
                // 記住該程式的靜音狀態，新出現的工作階段會自動套用。
                self.settings
                    .process_muted
                    .insert(session.process_name.clone(), next);
                self.persist();
                self.refresh();
            }
            Err(e) => self.status = e.to_string(),
        }
    }

    /// − / ＋ 按鈕：一次調該螢幕的步進（設定分頁可改，預設 5%）。
    fn adjust_monitor(&mut self, index: usize, direction: i32) {
        let Some(monitor) = self.monitors.get(index).cloned() else {
            return;
        };
        let step = settings::monitor_step(&self.settings, &monitor.id) as i32;
        let next = (monitor.brightness_percent() as i32 + step * direction).clamp(0, 100) as u32;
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

    // ---------- 設定分頁的操作 ----------

    fn toggle_normalize_enabled(&mut self) {
        self.settings.normalize_enabled = !self.settings.normalize_enabled;
        self.persist();
        self.status = if self.settings.normalize_enabled {
            "已啟用自動音量正規化。".to_string()
        } else {
            "已停用自動音量正規化。".to_string()
        };
    }

    fn adjust_normalize_target(&mut self, direction: i32) {
        let next = (self.settings.normalize_target * 100.0).round() as i32 + 10 * direction;
        self.settings.normalize_target = (next.clamp(10, 90) as f32) / 100.0;
        self.persist();
    }

    fn normalize_all_now(&mut self) {
        match normalize::normalize_all_to_master() {
            Ok(count) => {
                self.status = format!("已將 {count} 個程式音量設為主音量。");
                self.refresh();
            }
            Err(e) => self.status = e,
        }
    }

    fn toggle_process_normalize(&mut self, name: String) {
        let next = !self
            .settings
            .process_normalize
            .get(&name)
            .copied()
            .unwrap_or(false);
        self.settings.process_normalize.insert(name, next);
        self.persist();
    }

    fn toggle_process_muted_setting(&mut self, name: String) {
        let next = !self
            .settings
            .process_muted
            .get(&name)
            .copied()
            .unwrap_or(false);
        self.settings.process_muted.insert(name.clone(), next);
        self.persist();
        // 程式正在跑就馬上套用。
        if let Some(session) = self
            .sessions
            .iter()
            .find(|s| s.process_name == name)
            .cloned()
            && audio::controller()
                .set_session_mute(&session.id, next)
                .is_ok()
        {
            self.refresh();
        }
    }

    fn cycle_process_step(&mut self, name: String, direction: i32) {
        let current = settings::process_step(&self.settings, &name);
        self.settings
            .process_steps
            .insert(name, cycle_step(current, direction));
        self.persist();
    }

    fn cycle_monitor_step(&mut self, id: String, direction: i32) {
        let current = settings::monitor_step(&self.settings, &id);
        self.settings
            .monitor_steps
            .insert(id, cycle_step(current, direction));
        self.persist();
    }

    fn adjust_monitor_min(&mut self, id: String, direction: i32) {
        let min = settings::monitor_min(&self.settings, &id);
        let max = settings::monitor_max(&self.settings, &id);
        let next = (min as i32 + 5 * direction).clamp(0, max as i32) as u32;
        self.settings.monitor_min.insert(id.clone(), next);
        self.persist();
        self.reclamp_monitor(&id);
    }

    fn adjust_monitor_max(&mut self, id: String, direction: i32) {
        let min = settings::monitor_min(&self.settings, &id);
        let max = settings::monitor_max(&self.settings, &id);
        let next = (max as i32 + 5 * direction).clamp(min as i32, 100) as u32;
        self.settings.monitor_max.insert(id.clone(), next);
        self.persist();
        self.reclamp_monitor(&id);
    }

    /// 改完上下限後，若該螢幕目前亮度超出範圍就拉回來。
    fn reclamp_monitor(&mut self, id: &str) {
        let Some(index) = self.monitors.iter().position(|m| m.id == id) else {
            return;
        };
        let current = self.monitors[index].brightness_percent();
        let clamped = settings::clamp_monitor(&self.settings, id, current);
        if clamped != current {
            self.set_monitor_value(index, clamped, true);
        }
    }

    fn toggle_schedule_enabled(&mut self) {
        self.settings.schedule_enabled = !self.settings.schedule_enabled;
        self.persist();
        self.status = if self.settings.schedule_enabled {
            "已啟用亮度排程。".to_string()
        } else {
            "已停用亮度排程。".to_string()
        };
    }

    fn add_schedule_entry(&mut self) {
        let id = format!(
            "sched-{}",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_millis())
                .unwrap_or(0)
        );
        self.settings.brightness_schedule.push(ScheduleEntry {
            id,
            start_minutes: 22 * 60,
            end_minutes: 7 * 60,
            brightness: 30,
            monitor: None,
        });
        self.persist();
    }

    fn delete_schedule_entry(&mut self, id: String) {
        self.settings
            .brightness_schedule
            .retain(|entry| entry.id != id);
        self.persist();
    }

    fn adjust_schedule_time(&mut self, id: String, field: &str, direction: i32) {
        let Some(entry) = self
            .settings
            .brightness_schedule
            .iter_mut()
            .find(|entry| entry.id == id)
        else {
            return;
        };
        let delta = match field {
            "start-hour" | "end-hour" => 60 * direction,
            _ => 15 * direction,
        };
        let value = match field {
            "start-hour" | "start-minute" => &mut entry.start_minutes,
            _ => &mut entry.end_minutes,
        };
        *value = (*value as i32 + delta).rem_euclid(1440) as u32;
        self.persist();
    }

    fn adjust_schedule_brightness(&mut self, id: String, direction: i32) {
        let Some(entry) = self
            .settings
            .brightness_schedule
            .iter_mut()
            .find(|entry| entry.id == id)
        else {
            return;
        };
        entry.brightness = (entry.brightness as i32 + 5 * direction).clamp(0, 100) as u32;
        self.persist();
    }

    fn cycle_schedule_monitor(&mut self, id: String) {
        let Some(entry) = self
            .settings
            .brightness_schedule
            .iter_mut()
            .find(|entry| entry.id == id)
        else {
            return;
        };
        let mut options: Vec<Option<String>> = vec![None];
        options.extend(self.monitors.iter().map(|m| Some(m.id.clone())));
        let pos = options
            .iter()
            .position(|option| option == &entry.monitor)
            .unwrap_or(0);
        entry.monitor = options[(pos + 1) % options.len()].clone();
        self.persist();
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
            .child(
                div()
                    .px_3()
                    .py_1()
                    .rounded_md()
                    .bg(rgb(if self.tab == Tab::Settings {
                        0x4f8cff
                    } else {
                        0x2e2e38
                    }))
                    .text_color(rgb(0xffffff))
                    .id("tab-settings")
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.tab = Tab::Settings;
                        cx.notify();
                    }))
                    .child("設定".to_string()),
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
                                        this.adjust_session(index, -1);
                                        cx.notify();
                                    })),
                            )
                            .child(
                                step_button("＋")
                                    .id(format!("session-{index}-up"))
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.adjust_session(index, 1);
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
                    "全域快捷鍵：Ctrl+Alt+↑/↓ 音量 · Ctrl+Alt+M 靜音 · Ctrl+Alt+Shift+↑/↓ 亮度（僅 Windows）。"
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
                                        this.adjust_monitor(index, -1);
                                        cx.notify();
                                    })),
                            )
                            .child(
                                step_button("＋")
                                    .id(format!("monitor-{index}-up"))
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.adjust_monitor(index, 1);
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
                    拖曳滑桿可直接調整，− / ＋ 按鈕微調 5%。\
                    全域快捷鍵：Ctrl+Alt+Shift+↑/↓ 亮度（僅 Windows）。"
                    .to_string(),
            ),
        )
    }
    fn render_settings_tab(&self, cx: &mut Context<Self>) -> Stateful<Div> {
        let mut column = div().flex().flex_col().gap_3();

        // ---------- 音量正規化 ----------
        let normalize_on = self.settings.normalize_enabled;
        let target_pct = (self.settings.normalize_target * 100.0).round() as u32;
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
                            .text_color(rgb(0xffffff))
                            .child("音量正規化".to_string()),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap_3()
                            .child(
                                div()
                                    .px_3()
                                    .py_1()
                                    .rounded_md()
                                    .bg(rgb(if normalize_on { 0x4f8cff } else { 0x2e2e38 }))
                                    .text_color(rgb(0xffffff))
                                    .id("normalize-toggle")
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.toggle_normalize_enabled();
                                        cx.notify();
                                    }))
                                    .child(if normalize_on {
                                        "自動正規化 ✓".to_string()
                                    } else {
                                        "自動正規化".to_string()
                                    }),
                            )
                            .child(
                                div().flex_1().text_sm().text_color(rgb(0x9a9aa3)).child(
                                    "開啟後每秒依峰值微調已開啟的程式音量，讓各程式響度趨近一致。"
                                        .to_string(),
                                ),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap_3()
                            .child(
                                div()
                                    .text_color(rgb(0xe8e8ea))
                                    .child("目標峰值".to_string()),
                            )
                            .child(step_button("−").id("normalize-target-down").on_click(
                                cx.listener(|this, _, _, cx| {
                                    this.adjust_normalize_target(-1);
                                    cx.notify();
                                }),
                            ))
                            .child(
                                div()
                                    .text_color(rgb(0xe8e8ea))
                                    .child(format!("{target_pct}%")),
                            )
                            .child(step_button("＋").id("normalize-target-up").on_click(
                                cx.listener(|this, _, _, cx| {
                                    this.adjust_normalize_target(1);
                                    cx.notify();
                                }),
                            ))
                            .child(
                                div()
                                    .px_3()
                                    .py_1()
                                    .rounded_md()
                                    .bg(rgb(0x2e2e38))
                                    .text_color(rgb(0xe8e8ea))
                                    .id("normalize-now")
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.normalize_all_now();
                                        cx.notify();
                                    }))
                                    .child("一鍵正規化：全部設為主音量".to_string()),
                            ),
                    ),
            );

        // ---------- 程式細部設定 ----------
        let mut names: Vec<String> = Vec::new();
        for session in &self.sessions {
            if !names.contains(&session.process_name) {
                names.push(session.process_name.clone());
            }
        }
        for key in self
            .settings
            .session_volumes
            .keys()
            .chain(self.settings.process_muted.keys())
            .chain(self.settings.process_normalize.keys())
        {
            if !names.contains(key) {
                names.push(key.clone());
            }
        }
        names.sort();
        let mut process_card = div()
            .flex()
            .flex_col()
            .gap_2()
            .p_3()
            .bg(rgb(0x232329))
            .rounded_lg()
            .child(
                div()
                    .text_color(rgb(0xffffff))
                    .child("程式細部設定".to_string()),
            );
        if names.is_empty() {
            process_card = process_card.child(
                div()
                    .text_sm()
                    .text_color(rgb(0x9a9aa3))
                    .child("還沒有程式設定：調整過音量的程式會出現在這裡。".to_string()),
            );
        }
        for name in &names {
            let step = settings::process_step(&self.settings, name);
            let muted = self
                .settings
                .process_muted
                .get(name)
                .copied()
                .unwrap_or(false);
            let norm = self
                .settings
                .process_normalize
                .get(name)
                .copied()
                .unwrap_or(false);
            let default_vol = self
                .settings
                .session_volumes
                .get(name)
                .map(|v| pct(*v))
                .unwrap_or_else(|| "—".to_string());
            let name_step_down = name.clone();
            let name_step_up = name.clone();
            let name_mute = name.clone();
            let name_norm = name.clone();
            process_card = process_card.child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap_3()
                    .child(div().flex_1().text_color(rgb(0xe8e8ea)).child(name.clone()))
                    .child(
                        div()
                            .text_sm()
                            .text_color(rgb(0x9a9aa3))
                            .child(format!("預設 {default_vol}")),
                    )
                    .child(
                        step_button("−")
                            .id(format!("proc-{name}-step-down"))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.cycle_process_step(name_step_down.clone(), -1);
                                cx.notify();
                            })),
                    )
                    .child(
                        div()
                            .text_color(rgb(0xe8e8ea))
                            .child(format!("步進 {step}%")),
                    )
                    .child(
                        step_button("＋")
                            .id(format!("proc-{name}-step-up"))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.cycle_process_step(name_step_up.clone(), 1);
                                cx.notify();
                            })),
                    )
                    .child(
                        div()
                            .px_3()
                            .py_1()
                            .rounded_md()
                            .bg(rgb(if muted { 0x4f8cff } else { 0x2e2e38 }))
                            .text_color(rgb(0xffffff))
                            .id(format!("proc-{name}-mute"))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.toggle_process_muted_setting(name_mute.clone());
                                cx.notify();
                            }))
                            .child(if muted {
                                "靜音 ✓".to_string()
                            } else {
                                "靜音".to_string()
                            }),
                    )
                    .child(
                        div()
                            .px_3()
                            .py_1()
                            .rounded_md()
                            .bg(rgb(if norm { 0x4f8cff } else { 0x2e2e38 }))
                            .text_color(rgb(0xffffff))
                            .id(format!("proc-{name}-norm"))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.toggle_process_normalize(name_norm.clone());
                                cx.notify();
                            }))
                            .child(if norm {
                                "正規化 ✓".to_string()
                            } else {
                                "正規化".to_string()
                            }),
                    ),
            );
        }
        column = column.child(process_card);

        // ---------- 螢幕細部設定 ----------
        let mut monitors: Vec<(String, String)> = self
            .monitors
            .iter()
            .map(|m| (m.id.clone(), m.name.clone()))
            .collect();
        for key in self
            .settings
            .monitor_brightness
            .keys()
            .chain(self.settings.monitor_min.keys())
            .chain(self.settings.monitor_max.keys())
            .chain(self.settings.monitor_steps.keys())
        {
            if !monitors.iter().any(|(id, _)| id == key) {
                monitors.push((key.clone(), key.clone()));
            }
        }
        monitors.sort();
        let mut monitor_card = div()
            .flex()
            .flex_col()
            .gap_2()
            .p_3()
            .bg(rgb(0x232329))
            .rounded_lg()
            .child(
                div()
                    .text_color(rgb(0xffffff))
                    .child("螢幕細部設定".to_string()),
            );
        for (id, name) in &monitors {
            let min = settings::monitor_min(&self.settings, id);
            let max = settings::monitor_max(&self.settings, id);
            let step = settings::monitor_step(&self.settings, id);
            let id_min_down = id.clone();
            let id_min_up = id.clone();
            let id_max_down = id.clone();
            let id_max_up = id.clone();
            let id_step_down = id.clone();
            let id_step_up = id.clone();
            monitor_card =
                monitor_card.child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap_3()
                        .child(div().flex_1().text_color(rgb(0xe8e8ea)).child(name.clone()))
                        .child(
                            div()
                                .text_sm()
                                .text_color(rgb(0x9a9aa3))
                                .child("下限".to_string()),
                        )
                        .child(step_button("−").id(format!("mon-{id}-min-down")).on_click(
                            cx.listener(move |this, _, _, cx| {
                                this.adjust_monitor_min(id_min_down.clone(), -1);
                                cx.notify();
                            }),
                        ))
                        .child(div().text_color(rgb(0xe8e8ea)).child(format!("{min}%")))
                        .child(step_button("＋").id(format!("mon-{id}-min-up")).on_click(
                            cx.listener(move |this, _, _, cx| {
                                this.adjust_monitor_min(id_min_up.clone(), 1);
                                cx.notify();
                            }),
                        ))
                        .child(
                            div()
                                .text_sm()
                                .text_color(rgb(0x9a9aa3))
                                .child("上限".to_string()),
                        )
                        .child(step_button("−").id(format!("mon-{id}-max-down")).on_click(
                            cx.listener(move |this, _, _, cx| {
                                this.adjust_monitor_max(id_max_down.clone(), -1);
                                cx.notify();
                            }),
                        ))
                        .child(div().text_color(rgb(0xe8e8ea)).child(format!("{max}%")))
                        .child(step_button("＋").id(format!("mon-{id}-max-up")).on_click(
                            cx.listener(move |this, _, _, cx| {
                                this.adjust_monitor_max(id_max_up.clone(), 1);
                                cx.notify();
                            }),
                        ))
                        .child(step_button("−").id(format!("mon-{id}-step-down")).on_click(
                            cx.listener(move |this, _, _, cx| {
                                this.cycle_monitor_step(id_step_down.clone(), -1);
                                cx.notify();
                            }),
                        ))
                        .child(
                            div()
                                .text_color(rgb(0xe8e8ea))
                                .child(format!("步進 {step}%")),
                        )
                        .child(step_button("＋").id(format!("mon-{id}-step-up")).on_click(
                            cx.listener(move |this, _, _, cx| {
                                this.cycle_monitor_step(id_step_up.clone(), 1);
                                cx.notify();
                            }),
                        )),
                );
        }
        column = column.child(monitor_card);

        // ---------- 亮度排程 ----------
        let schedule_on = self.settings.schedule_enabled;
        let mut schedule_card = div()
            .flex()
            .flex_col()
            .gap_2()
            .p_3()
            .bg(rgb(0x232329))
            .rounded_lg()
            .child(div().text_color(rgb(0xffffff)).child("亮度排程".to_string()))
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap_3()
                    .child(
                        div()
                            .px_3()
                            .py_1()
                            .rounded_md()
                            .bg(rgb(if schedule_on { 0x4f8cff } else { 0x2e2e38 }))
                            .text_color(rgb(0xffffff))
                            .id("schedule-toggle")
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.toggle_schedule_enabled();
                                cx.notify();
                            }))
                            .child(if schedule_on {
                                "亮度排程 ✓".to_string()
                            } else {
                                "亮度排程".to_string()
                            }),
                    )
                    .child(
                        div()
                            .flex_1()
                            .text_sm()
                            .text_color(rgb(0x9a9aa3))
                            .child(
                                "進入時段時套用一次；時段內手動調整不會被覆寫。開始晚於結束代表跨夜時段。"
                                    .to_string(),
                            ),
                    ),
            );
        let entries = self.settings.brightness_schedule.clone();
        if entries.is_empty() {
            schedule_card = schedule_card.child(
                div()
                    .text_sm()
                    .text_color(rgb(0x9a9aa3))
                    .child("還沒有排程，按「新增排程」建立。".to_string()),
            );
        }
        for entry in &entries {
            let start_hour = entry.start_minutes / 60;
            let start_minute = entry.start_minutes % 60;
            let end_hour = entry.end_minutes / 60;
            let end_minute = entry.end_minutes % 60;
            let monitor_label = match &entry.monitor {
                None => "全部螢幕".to_string(),
                Some(id) => self
                    .monitors
                    .iter()
                    .find(|m| &m.id == id)
                    .map(|m| m.name.clone())
                    .unwrap_or_else(|| id.clone()),
            };
            let id = entry.id.clone();
            let id_sh_down = id.clone();
            let id_sh_up = id.clone();
            let id_sm_down = id.clone();
            let id_sm_up = id.clone();
            let id_eh_down = id.clone();
            let id_eh_up = id.clone();
            let id_em_down = id.clone();
            let id_em_up = id.clone();
            let id_bri_down = id.clone();
            let id_bri_up = id.clone();
            let id_mon = id.clone();
            let id_del = id.clone();
            schedule_card = schedule_card.child(
                div()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .p_3()
                    .bg(rgb(0x2e2e38))
                    .rounded_lg()
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap_2()
                            .child(div().text_color(rgb(0xe8e8ea)).child("開始".to_string()))
                            .child(step_button("−").id(format!("sched-{id}-sh-down")).on_click(
                                cx.listener(move |this, _, _, cx| {
                                    this.adjust_schedule_time(id_sh_down.clone(), "start-hour", -1);
                                    cx.notify();
                                }),
                            ))
                            .child(
                                div()
                                    .text_color(rgb(0xe8e8ea))
                                    .child(format!("{start_hour:02}")),
                            )
                            .child(step_button("＋").id(format!("sched-{id}-sh-up")).on_click(
                                cx.listener(move |this, _, _, cx| {
                                    this.adjust_schedule_time(id_sh_up.clone(), "start-hour", 1);
                                    cx.notify();
                                }),
                            ))
                            .child(div().text_color(rgb(0x9a9aa3)).child(":".to_string()))
                            .child(step_button("−").id(format!("sched-{id}-sm-down")).on_click(
                                cx.listener(move |this, _, _, cx| {
                                    this.adjust_schedule_time(
                                        id_sm_down.clone(),
                                        "start-minute",
                                        -1,
                                    );
                                    cx.notify();
                                }),
                            ))
                            .child(
                                div()
                                    .text_color(rgb(0xe8e8ea))
                                    .child(format!("{start_minute:02}")),
                            )
                            .child(step_button("＋").id(format!("sched-{id}-sm-up")).on_click(
                                cx.listener(move |this, _, _, cx| {
                                    this.adjust_schedule_time(id_sm_up.clone(), "start-minute", 1);
                                    cx.notify();
                                }),
                            ))
                            .child(div().text_color(rgb(0xe8e8ea)).child("結束".to_string()))
                            .child(step_button("−").id(format!("sched-{id}-eh-down")).on_click(
                                cx.listener(move |this, _, _, cx| {
                                    this.adjust_schedule_time(id_eh_down.clone(), "end-hour", -1);
                                    cx.notify();
                                }),
                            ))
                            .child(
                                div()
                                    .text_color(rgb(0xe8e8ea))
                                    .child(format!("{end_hour:02}")),
                            )
                            .child(step_button("＋").id(format!("sched-{id}-eh-up")).on_click(
                                cx.listener(move |this, _, _, cx| {
                                    this.adjust_schedule_time(id_eh_up.clone(), "end-hour", 1);
                                    cx.notify();
                                }),
                            ))
                            .child(div().text_color(rgb(0x9a9aa3)).child(":".to_string()))
                            .child(step_button("−").id(format!("sched-{id}-em-down")).on_click(
                                cx.listener(move |this, _, _, cx| {
                                    this.adjust_schedule_time(id_em_down.clone(), "end-minute", -1);
                                    cx.notify();
                                }),
                            ))
                            .child(
                                div()
                                    .text_color(rgb(0xe8e8ea))
                                    .child(format!("{end_minute:02}")),
                            )
                            .child(step_button("＋").id(format!("sched-{id}-em-up")).on_click(
                                cx.listener(move |this, _, _, cx| {
                                    this.adjust_schedule_time(id_em_up.clone(), "end-minute", 1);
                                    cx.notify();
                                }),
                            )),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap_3()
                            .child(div().text_color(rgb(0xe8e8ea)).child("亮度".to_string()))
                            .child(
                                step_button("−")
                                    .id(format!("sched-{id}-bri-down"))
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.adjust_schedule_brightness(id_bri_down.clone(), -1);
                                        cx.notify();
                                    })),
                            )
                            .child(
                                div()
                                    .text_color(rgb(0xe8e8ea))
                                    .child(format!("{}%", entry.brightness)),
                            )
                            .child(step_button("＋").id(format!("sched-{id}-bri-up")).on_click(
                                cx.listener(move |this, _, _, cx| {
                                    this.adjust_schedule_brightness(id_bri_up.clone(), 1);
                                    cx.notify();
                                }),
                            ))
                            .child(
                                div()
                                    .px_3()
                                    .py_1()
                                    .rounded_md()
                                    .bg(rgb(0x2e2e38))
                                    .text_color(rgb(0xe8e8ea))
                                    .id(format!("sched-{id}-monitor"))
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.cycle_schedule_monitor(id_mon.clone());
                                        cx.notify();
                                    }))
                                    .child(monitor_label),
                            )
                            .child(
                                div()
                                    .px_3()
                                    .py_1()
                                    .rounded_md()
                                    .bg(rgb(0x5a2e2e))
                                    .text_color(rgb(0xffffff))
                                    .id(format!("sched-{id}-delete"))
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.delete_schedule_entry(id_del.clone());
                                        cx.notify();
                                    }))
                                    .child("刪除".to_string()),
                            ),
                    ),
            );
        }
        schedule_card = schedule_card.child(
            div()
                .px_3()
                .py_1()
                .rounded_md()
                .bg(rgb(0x2e2e38))
                .text_color(rgb(0xe8e8ea))
                .id("schedule-add")
                .on_click(cx.listener(|this, _, _, cx| {
                    this.add_schedule_entry();
                    cx.notify();
                }))
                .child("＋ 新增排程（預設 22:00～07:00 → 30%）".to_string()),
        );
        column = column.child(schedule_card);

        column = column.child(
            div()
                .text_sm()
                .text_color(rgb(0x9a9aa3))
                .child(
                    "細部設定會立即儲存到 settings.json；新出現的程式工作階段會自動套用預設音量與靜音。"
                        .to_string(),
                ),
        );

        div()
            .flex()
            .flex_col()
            .gap_3()
            .flex_1()
            .id("settings-scroll")
            .overflow_y_scroll()
            .child(column)
    }
}

impl Render for WinRestApp {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let content = match self.tab {
            Tab::Volume => self.render_volume_tab(cx).into_any_element(),
            Tab::Display => self.render_display_tab(cx).into_any_element(),
            Tab::Settings => self.render_settings_tab(cx).into_any_element(),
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
