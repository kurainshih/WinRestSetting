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

use std::collections::{HashMap, HashSet};
use std::sync::mpsc;

use crate::audio::{self, AudioSession, MasterVolume};
use crate::battery::{self, BatteryDevice};
use crate::display::{self, BrightnessSource, Monitor};
use crate::elevate;
use crate::normalize;
use crate::optimize::{self, ItemState};
use crate::settings::{self, ScheduleEntry, Settings};
use crate::startup;
use crate::taskbar_speed;
use crate::tools;
use crate::tray::{TrayCommand, TrayRequest};
use gpui::{
    Context, Div, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, Pixels, Stateful,
    Window, div, prelude::*, px, relative, rgb,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Tab {
    Volume,
    Display,
    Settings,
    Optimize,
    Battery,
    Tools,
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
    /// 最佳化／自訂開關目前狀態（id → 開／關／未知）。
    optimize_toggles: HashMap<String, Option<bool>>,
    /// 最佳化／自訂下拉選項目前選中的是第幾項（id → 選項 index／未知）。
    optimize_choices: HashMap<String, Option<usize>>,
    /// 高風險項目已進入「再按一次確認」狀態的 id（只同時有一個）。
    confirm_risky: Option<String>,
    /// 裝置電量清單（切到電量分頁或按重新整理時更新）。
    battery_devices: Vec<BatteryDevice>,
    /// 送命令給主執行緒 bridge（背景工作回報結果用）。
    cmd_tx: Option<mpsc::Sender<TrayCommand>>,
    /// Windows 選用功能狀態（None＝還沒載入；DISM 查詢慢，背景載入）。
    feature_states: Option<HashMap<String, bool>>,
    /// 功能狀態是否正在背景載入。
    feature_loading: bool,
    /// 目前 DNS 顯示字串（切到工具分頁時重讀）。
    dns_display: String,
    /// 破壞性工具已進入「再按一次確認」狀態的 key（工具 id＋參數）。
    confirm_tool: Option<String>,
}

/// 啟動時套用上次設定的結果訊息（主視窗第一次打開時顯示）。
fn startup_status() -> &'static std::sync::Mutex<Option<String>> {
    static STATUS: std::sync::OnceLock<std::sync::Mutex<Option<String>>> =
        std::sync::OnceLock::new();
    STATUS.get_or_init(|| std::sync::Mutex::new(None))
}

/// 啟動時套用上次的音量與亮度。v0.10 起啟動不開主視窗（只常駐系統匣），
/// 所以改在背景執行緒做（讀 DDC/CI 慢，不卡 UI），做完通知畫面重讀。
/// 程式沒在跑的工作階段直接跳過（不算失敗）。
pub fn apply_saved_settings(cmd_tx: mpsc::Sender<TrayCommand>) {
    std::thread::spawn(move || {
        // 音量（Core Audio）與內建螢幕亮度（WMI）都要 COM。
        crate::com::ensure();
        let message = apply_saved_now();
        if let Ok(mut slot) = startup_status().lock() {
            *slot = Some(message);
        }
        let _ = cmd_tx.send(TrayCommand::Refresh);
    });
}

fn apply_saved_now() -> String {
    let saved = settings::load();
    let sessions = audio::controller().sessions().unwrap_or_default();
    let monitors = display::controller().monitors().unwrap_or_default();
    let mut applied_master = false;
    let mut applied_sessions = 0usize;
    let mut applied_monitors = 0usize;
    let mut failed: Vec<&str> = Vec::new();

    if let Some(volume) = saved.master_volume {
        match audio::controller().set_master_volume(volume) {
            Ok(()) => applied_master = true,
            Err(_) => failed.push("主音量"),
        }
    }
    for (process_name, volume) in &saved.session_volumes {
        let targets: Vec<&AudioSession> = sessions
            .iter()
            .filter(|s| s.process_name.eq_ignore_ascii_case(process_name))
            .collect();
        if targets.is_empty() {
            continue;
        }
        let ok = targets.iter().all(|target| {
            audio::controller()
                .set_session_volume(&target.id, *volume)
                .is_ok()
        });
        if ok {
            applied_sessions += 1;
        } else {
            failed.push("程式音量");
        }
    }
    for (monitor_id, percent) in &saved.monitor_brightness {
        if !monitors.iter().any(|m| &m.id == monitor_id) {
            continue;
        }
        match display::controller().set_brightness(monitor_id, *percent) {
            Ok(()) => applied_monitors += 1,
            Err(_) => failed.push("螢幕亮度"),
        }
    }
    if !applied_master && applied_sessions == 0 && applied_monitors == 0 && failed.is_empty() {
        return "沒有可套用的上次設定。".to_string();
    }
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
    if parts.ends_with('、') {
        parts.pop();
    }
    parts.push('。');
    if !failed.is_empty() {
        failed.dedup();
        parts.push_str(&format!("（{} 套用失敗）", failed.join("、")));
    }
    parts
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
    pub fn new(
        tray_tx: Option<mpsc::Sender<TrayRequest>>,
        cmd_tx: Option<mpsc::Sender<TrayCommand>>,
    ) -> Self {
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
            optimize_toggles: HashMap::new(),
            optimize_choices: HashMap::new(),
            confirm_risky: None,
            battery_devices: Vec::new(),
            cmd_tx,
            feature_states: None,
            feature_loading: false,
            dns_display: String::new(),
            confirm_tool: None,
        };
        app.refresh();
        if !cfg!(windows) {
            app.status = "非 Windows 環境：顯示範例資料，實際調整僅在 Windows 上生效。".to_string();
        } else if let Some(message) = startup_status()
            .lock()
            .ok()
            .and_then(|mut slot| slot.take())
        {
            // 啟動時（背景）套用上次設定的結果，主視窗第一次打開時顯示一次。
            app.status = message;
        }
        app
    }

    pub fn refresh(&mut self) {
        self.refresh_audio();
        self.refresh_rest();
    }

    /// 只重讀音量（主音量＋各程式），新出現的程式套用預設音量／靜音。
    pub fn refresh_audio(&mut self) {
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
    }

    fn refresh_rest(&mut self) {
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
        // 最佳化狀態要讀上百個登錄值，還會跑 schtasks／powercfg：只有正在看那一頁時才重讀
        // （切到「最佳化」分頁時會讀一次）。以前快捷鍵、正規化每次觸發重新整理都會跑一遍，
        // 主視窗開著時會卡頓。
        if self.tab == Tab::Optimize {
            self.refresh_optimize();
        }
        if self.tab == Tab::Battery {
            self.refresh_battery();
        }
        if self.tab == Tab::Tools {
            self.feature_states = None;
            self.refresh_tools();
        }
    }

    /// 重讀裝置電量清單（藍牙／XInput／HID 通用路徑）。
    fn refresh_battery(&mut self) {
        match battery::controller().devices() {
            Ok(devices) => self.battery_devices = devices,
            Err(e) => self.status = e.to_string(),
        }
    }

    /// 切換某台裝置是否隱藏（不顯示、不跳低電量通知）。
    fn toggle_battery_hidden(&mut self, key: &str) {
        if let Some(pos) = self.settings.battery_hidden.iter().position(|k| k == key) {
            self.settings.battery_hidden.remove(pos);
        } else {
            self.settings.battery_hidden.push(key.to_string());
        }
        self.persist();
    }

    /// 調整低電量通知門檻（5~50%，5% 步進）。
    fn adjust_battery_threshold(&mut self, direction: i32) {
        let next = self.settings.battery_low_threshold as i32 + direction * 5;
        self.settings.battery_low_threshold = next.clamp(5, 50) as u32;
        self.persist();
    }

    /// 切到工具分頁時：重讀目前 DNS，背景載入 Windows 功能狀態。
    fn refresh_tools(&mut self) {
        self.dns_display = match tools::current_dns() {
            Some(dns) => format!("目前 DNS：{dns}"),
            None => "目前 DNS：自動取得（DHCP）".to_string(),
        };
        if self.feature_states.is_none() && !self.feature_loading {
            self.load_feature_states();
        }
    }

    /// 背景查詢 Windows 選用功能狀態（DISM 慢，不擋 UI）。
    fn load_feature_states(&mut self) {
        let Some(cmd_tx) = self.cmd_tx.clone() else {
            return;
        };
        self.feature_loading = true;
        std::thread::spawn(move || {
            let states = tools::feature_states();
            let _ = cmd_tx.send(TrayCommand::FeatureStates(states));
        });
    }

    /// bridge 收到功能狀態查詢結果。
    pub fn set_feature_states(&mut self, states: HashMap<String, bool>) {
        self.feature_states = Some(states);
        self.feature_loading = false;
    }

    /// 以 UAC 提權執行一個操作；提權程序結束後把結果寫到狀態列並自動重新整理。
    fn run_elevated_ui(&mut self, args: &[&str], label: &str) {
        let cmd_tx = self.cmd_tx.clone();
        let label = label.to_string();
        elevate::run_elevated(args, move |result| {
            let message = match result {
                Ok(0) => format!("「{label}」已用管理員權限完成。"),
                Ok(code) => format!("「{label}」執行失敗（結束代碼 {code}）。"),
                Err(e) => e,
            };
            if let Some(tx) = cmd_tx {
                let _ = tx.send(TrayCommand::Status(message));
                let _ = tx.send(TrayCommand::Refresh);
            }
        });
    }

    /// 執行一個工具。破壞性工具要按兩次確認；需管理員且目前不是管理員時
    /// 走 UAC 提權在主控台視窗執行，否則背景執行緒跑、結果回報狀態列。
    fn run_tool_ui(&mut self, id: &str, args: &[&str], destructive: bool, label: &str) {
        let key = format!("{id}:{}", args.join(":"));
        if destructive && self.confirm_tool.as_deref() != Some(key.as_str()) {
            self.confirm_tool = Some(key);
            self.status = format!("「{label}」影響較大，再按一次確認執行。");
            return;
        }
        self.confirm_tool = None;
        if tools::tool_needs_elevation(id) && !elevate::is_admin() {
            let mut elevated_args: Vec<&str> = vec!["--tool", id];
            elevated_args.extend_from_slice(args);
            self.status = format!(
                "已要求管理員權限執行「{label}」，請在 UAC 視窗按「是」，進度看主控台視窗。"
            );
            self.run_elevated_ui(&elevated_args, label);
            return;
        }
        let Some(cmd_tx) = self.cmd_tx.clone() else {
            return;
        };
        self.status = format!("「{label}」執行中…");
        let id = id.to_string();
        let args: Vec<String> = args.iter().map(|a| a.to_string()).collect();
        let reload_features = id == "set-feature";
        std::thread::spawn(move || {
            let arg_refs: Vec<&str> = args.iter().map(String::as_str).collect();
            let message = match tools::run_tool(&id, &arg_refs) {
                Ok(message) => message,
                Err(e) => e,
            };
            let _ = cmd_tx.send(TrayCommand::Status(message));
            if reload_features {
                let states = tools::feature_states();
                let _ = cmd_tx.send(TrayCommand::FeatureStates(states));
            }
        });
    }

    /// 重讀最佳化／自訂項目的目前狀態（開關／下拉選項）。
    fn refresh_optimize(&mut self) {
        self.optimize_toggles.clear();
        self.optimize_choices.clear();
        self.confirm_risky = None;
        if !cfg!(windows) {
            return;
        }
        optimize::warm_task_cache();
        for item in optimize::CUSTOMIZE_ITEMS {
            if !item.applicable() {
                continue;
            }
            let snap = optimize::snapshot_for(item);
            if item.is_toggle {
                let state = optimize::item_state(item, &snap);
                self.optimize_toggles.insert(
                    item.id.to_string(),
                    match state {
                        ItemState::On => Some(true),
                        ItemState::Off => Some(false),
                        _ => None,
                    },
                );
            } else {
                self.optimize_choices.insert(
                    item.id.to_string(),
                    optimize::choice_state(item.active_options(), &snap),
                );
            }
        }
        for item in optimize::OPTIMIZE_ITEMS {
            if !item.applicable() {
                continue;
            }
            if item.is_choice {
                self.optimize_choices
                    .insert(item.id.to_string(), optimize::hibernate_choice_state());
            } else {
                let state = optimize::optimize_item_state(item);
                self.optimize_toggles.insert(
                    item.id.to_string(),
                    match state {
                        ItemState::On => Some(true),
                        ItemState::Off => Some(false),
                        _ => None,
                    },
                );
            }
        }
    }

    /// 切換一個開關型最佳化項目。
    /// 高風險項目要開啟時需按兩次確認（第一次進入確認狀態，第二次才套用）；
    /// 關閉是還原舊值，不需確認。
    fn toggle_optimize(&mut self, id: &str) {
        let current = self.toggle_current(id);
        let turning_on = !current;
        if turning_on
            && let Some(item) = optimize::optimize_item_by_id(id)
            && item.risk == optimize::Risk::Risky
            && self.confirm_risky.as_deref() != Some(id)
        {
            self.confirm_risky = Some(id.to_string());
            self.status = format!("「{}」是高風險項目，再按一次確認套用。", item.name);
            return;
        }
        self.confirm_risky = None;
        self.apply_optimize_with_elevation(id, turning_on, None);
    }

    /// 開關目前算不算「開」。狀態判斷不出來（未知）時：有還原備份就當成開著，
    /// 按一下是還原；以前一律當成關著，按一下又套用一次，永遠關不掉
    /// （電源計畫還會每按一次就多複製一份）。
    fn toggle_current(&self, id: &str) -> bool {
        match self.optimize_toggles.get(id).copied().flatten() {
            Some(on) => on,
            None => optimize::has_backup(id),
        }
    }

    /// 下拉型項目的下一個選項。目前狀態認不出來（不是任何一個選項）時從第一個開始，
    /// 不要跳過第一個（休眠模式以前第一下就直接跳到「全關」）。
    fn next_choice(&self, id: &str, len: usize) -> usize {
        match self.optimize_choices.get(id).copied().flatten() {
            Some(current) => (current + 1) % len,
            None => 0,
        }
    }

    /// 循環切換一個下拉型最佳化項目（休眠模式：點一下換下一個選項）。
    fn cycle_optimize_choice(&mut self, id: &str) {
        let Some(item) = optimize::optimize_item_by_id(id) else {
            return;
        };
        if item.choice_options.is_empty() {
            return;
        }
        let next = self.next_choice(id, item.choice_options.len());
        self.apply_optimize_with_elevation(id, true, Some(next));
    }

    /// 套用最佳化項目；需提權且目前無管理員權限時走 UAC 提權重啟自己執行。
    fn apply_optimize_with_elevation(&mut self, id: &str, on: bool, choice: Option<usize>) {
        // 第一次套用前提示建立系統還原點（只提示一次，與自訂共用）。
        if !self.settings.optimizer_restore_prompted {
            self.settings.optimizer_restore_prompted = true;
            let _ = settings::save(&self.settings);
            self.status = "提醒：第一次套用最佳化／自訂前，建議先建立系統還原點（設定 → 系統 → 關於 → 系統保護）。舊值已備份，可一鍵還原。".to_string();
        }
        let Some(item) = optimize::optimize_item_by_id(id) else {
            return;
        };
        if item.needs_elevation() && !elevate::is_admin() {
            let args: Vec<String> = match choice {
                Some(index) => vec![
                    "--optimize-choice".to_string(),
                    id.to_string(),
                    index.to_string(),
                ],
                None => vec![
                    "--optimize-apply".to_string(),
                    id.to_string(),
                    if on {
                        "on".to_string()
                    } else {
                        "off".to_string()
                    },
                ],
            };
            let args_ref: Vec<&str> = args.iter().map(String::as_str).collect();
            self.status = "已要求管理員權限，請在 UAC 視窗按「是」。".to_string();
            self.run_elevated_ui(&args_ref, item.name);
            return;
        }
        let result = match choice {
            Some(index) => optimize::apply_optimize_choice(id, index),
            None => {
                if on {
                    optimize::apply_optimize(id)
                } else {
                    optimize::apply_optimize_off(id)
                }
            }
        };
        match result {
            Ok(message) => {
                self.status = message;
                self.refresh_optimize();
            }
            Err(e) => self.status = e,
        }
    }

    /// 切換一個開關型自訂項目。
    fn toggle_customize(&mut self, id: &str) {
        let current = self.toggle_current(id);
        self.apply_customize_with_elevation(id, !current, None);
    }

    /// 循環切換一個下拉型自訂項目（點一下換下一個選項）。
    fn cycle_customize_choice(&mut self, id: &str) {
        let Some(item) = optimize::item_by_id(id) else {
            return;
        };
        let options = item.active_options();
        if options.is_empty() {
            return;
        }
        let next = self.next_choice(id, options.len());
        self.apply_customize_with_elevation(id, true, Some(next));
    }

    /// 套用自訂項目；需提權且目前無管理員權限時走 UAC 提權重啟自己執行。
    fn apply_customize_with_elevation(&mut self, id: &str, on: bool, choice: Option<usize>) {
        // 第一次套用前提示建立系統還原點（只提示一次）。
        if !self.settings.optimizer_restore_prompted {
            self.settings.optimizer_restore_prompted = true;
            let _ = settings::save(&self.settings);
            self.status = "提醒：第一次套用最佳化／自訂前，建議先建立系統還原點（設定 → 系統 → 關於 → 系統保護）。舊值已備份，可一鍵還原。".to_string();
        }
        let Some(item) = optimize::item_by_id(id) else {
            return;
        };
        if item.needs_elevation && !elevate::is_admin() {
            let args: Vec<String> = match choice {
                Some(index) => vec![
                    "--optimize-choice".to_string(),
                    id.to_string(),
                    index.to_string(),
                ],
                None => vec![
                    "--optimize-apply".to_string(),
                    id.to_string(),
                    if on {
                        "on".to_string()
                    } else {
                        "off".to_string()
                    },
                ],
            };
            let args_ref: Vec<&str> = args.iter().map(String::as_str).collect();
            self.status = "已要求管理員權限，請在 UAC 視窗按「是」。".to_string();
            self.run_elevated_ui(&args_ref, item.name);
            return;
        }
        let result = match choice {
            Some(index) => optimize::apply_choice(id, index),
            None => optimize::apply_customize(id, on),
        };
        match result {
            Ok(message) => {
                self.status = message;
                self.refresh_optimize();
            }
            Err(e) => self.status = e,
        }
    }

    /// 一鍵還原全部有備份的設定（自訂＋最佳化）。
    fn revert_all_customize(&mut self) {
        if !cfg!(windows) {
            self.status = "僅在 Windows 上生效。".to_string();
            return;
        }
        // 備份裡有 HKLM、服務、排程、電源計畫這些要管理員權限的東西：
        // 一般權限直接還原會全部「拒絕存取」，改走 UAC 提權。
        if optimize::revert_all_needs_elevation() && !elevate::is_admin() {
            self.status = "已要求管理員權限，請在 UAC 視窗按「是」。".to_string();
            self.run_elevated_ui(&["--optimize-revert-all"], "還原全部");
            return;
        }
        match optimize::revert_all_items() {
            Ok(0) => self.status = "沒有可還原的備份。".to_string(),
            Ok(n) => {
                self.status = format!("已還原 {n} 項設定。");
                self.refresh_optimize();
            }
            Err(e) => self.status = e,
        }
    }

    pub fn set_startup_enabled(&mut self, enabled: bool) {
        self.startup_enabled = enabled;
    }

    pub fn set_status(&mut self, message: String) {
        self.status = message;
    }

    /// 重讀設定檔（面板或匣執行緒改了 `settings.json` 之後）。只換設定、不重讀系統狀態：
    /// 面板拖曳／滾輪時會一直寫設定，每次都重讀 DDC/CI 會卡；面板收起時另外送 `Refresh`。
    pub fn reload_settings(&mut self) {
        if self.drag.is_none() {
            self.settings = settings::load();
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
            self.status =
                "已隱藏到系統匣。右鍵點喇叭或太陽圖示選「設定…」可再顯示主視窗。".to_string();
        }
        #[cfg(not(windows))]
        {
            self.status = "系統匣僅支援 Windows。".to_string();
        }
    }

    // ---------- 設定分頁的操作 ----------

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
            .child(
                div()
                    .px_3()
                    .py_1()
                    .rounded_md()
                    .bg(rgb(if self.tab == Tab::Optimize {
                        0x4f8cff
                    } else {
                        0x2e2e38
                    }))
                    .text_color(rgb(0xffffff))
                    .id("tab-optimize")
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.tab = Tab::Optimize;
                        this.refresh_optimize();
                        cx.notify();
                    }))
                    .child("最佳化".to_string()),
            )
            .child(
                div()
                    .px_3()
                    .py_1()
                    .rounded_md()
                    .bg(rgb(if self.tab == Tab::Battery {
                        0x4f8cff
                    } else {
                        0x2e2e38
                    }))
                    .text_color(rgb(0xffffff))
                    .id("tab-battery")
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.tab = Tab::Battery;
                        this.refresh_battery();
                        cx.notify();
                    }))
                    .child("裝置電量".to_string()),
            )
            .child(
                div()
                    .px_3()
                    .py_1()
                    .rounded_md()
                    .bg(rgb(if self.tab == Tab::Tools {
                        0x4f8cff
                    } else {
                        0x2e2e38
                    }))
                    .text_color(rgb(0xffffff))
                    .id("tab-tools")
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.tab = Tab::Tools;
                        this.refresh_tools();
                        cx.notify();
                    }))
                    .child("工具".to_string()),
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

        // ---------- 工作列網速 ----------
        let net_on = self.settings.net_speed_taskbar;
        let net_problem = taskbar_speed::status().problem;
        let mut net_card = div()
            .flex()
            .flex_col()
            .gap_2()
            .p_3()
            .bg(rgb(0x232329))
            .rounded_lg()
            .child(
                div()
                    .text_color(rgb(0xffffff))
                    .child("工作列網速".to_string()),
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
                            .bg(rgb(if net_on { 0x4f8cff } else { 0x2e2e38 }))
                            .text_color(rgb(0xffffff))
                            .id("net-speed-toggle")
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.toggle_net_speed();
                                cx.notify();
                            }))
                            .child(if net_on {
                                "顯示網速 ✓".to_string()
                            } else {
                                "顯示網速".to_string()
                            }),
                    )
                    .child(
                        div().flex_1().text_sm().text_color(rgb(0x9a9aa3)).child(
                            "在工作列右下角（通知區域左邊）每秒更新上傳 ↑ 與下載 ↓ 速度；匣選單也可以切換。"
                                .to_string(),
                        ),
                    ),
            );
        if net_on && let Some(problem) = net_problem {
            net_card = net_card.child(
                div()
                    .text_sm()
                    .text_color(rgb(0xf0b450))
                    .child(format!("{problem}，目前改顯示在太陽圖示的游標提示裡。")),
            );
        }
        column = column.child(net_card);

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

    /// 最佳化／自訂分頁：自訂 47 項＋最佳化 81 項。
    /// 開關點一下切換，下拉點一下換下一個選項；第一次套用前會備份舊值。
    fn render_optimize_tab(&self, cx: &mut Context<Self>) -> Stateful<Div> {
        let mut column = div().flex().flex_col().gap_3();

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
                        .text_color(rgb(0xffffff))
                        .child("最佳化與自訂設定（自訂 47 項＋最佳化 81 項）".to_string()),
                )
                .child(
                    div().flex_1().text_sm().text_color(rgb(0x9a9aa3)).child(
                        "一次性套用，沒開就不執行。第一次套用前會把舊值備份到 revert.json，\
                        可隨時一鍵還原。標「需管理員」的項目會彈 UAC 提權。\
                        部分設定需重開機、重新登入或重開檔案總管才生效。"
                            .to_string(),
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
                                .px_3()
                                .py_1()
                                .rounded_md()
                                .bg(rgb(0x2e2e38))
                                .text_color(rgb(0xe8e8ea))
                                .id("optimize-revert-all")
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.revert_all_customize();
                                    cx.notify();
                                }))
                                .child("還原全部".to_string()),
                        )
                        .child(
                            div()
                                .flex_1()
                                .text_sm()
                                .text_color(rgb(0x9a9aa3))
                                .child("還原到第一次套用前的舊值。".to_string()),
                        ),
                ),
        );

        // 分組：Desktop（桌面圖示／桌面行為）、Preferences（工作列／外觀／檔案總管）、
        // Gaming（遊戲設定／輸入／顯示）、SystemFeatures（輸入／開機／網路／開發人員／電源）。
        for (category, category_name, sections) in [
            ("Desktop", "桌面", &["桌面圖示", "桌面行為"][..]),
            (
                "Preferences",
                "喜好設定",
                &["工作列", "外觀", "檔案總管"][..],
            ),
            ("Gaming", "遊戲", &["遊戲設定", "輸入", "顯示"][..]),
            (
                "SystemFeatures",
                "系統功能",
                &["輸入", "開機", "網路", "開發人員", "電源"][..],
            ),
        ] {
            for section in sections {
                let items: Vec<&optimize::CustomizeItem> = optimize::CUSTOMIZE_ITEMS
                    .iter()
                    .filter(|item| item.category == category && item.section == *section)
                    .collect();
                if items.is_empty() {
                    continue;
                }
                let mut card = div()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .p_3()
                    .bg(rgb(0x232329))
                    .rounded_lg()
                    .child(
                        div()
                            .text_color(rgb(0xffffff))
                            .child(format!("{category_name} · {section}")),
                    );
                for item in items {
                    card = card.child(self.render_customize_row(item, cx));
                }
                column = column.child(card);
            }
        }

        // 最佳化：第 3 批（安全）／第 4 批（中等）／第 5 批（高風險）／
        // 第 6 批（安全，winutil）／第 7 批（中等，winutil），每批再依原分類分組。
        for (batch, batch_name) in [
            (3u8, "第 3 批 · 安全"),
            (4u8, "第 4 批 · 中等"),
            (5u8, "第 5 批 · 高風險"),
            (6u8, "第 6 批 · 安全"),
            (7u8, "第 7 批 · 中等"),
        ] {
            for (category, category_name) in [
                ("AI", "AI"),
                ("BloatwareAndServices", "臃腫軟體與服務"),
                ("Gpu", "顯示卡"),
                ("PowerManagement", "電源管理"),
                ("SecurityAndPrivacy", "安全性與隱私"),
                ("UserExperience", "使用者體驗"),
                ("Performance", "效能"),
            ] {
                let items: Vec<&optimize::OptimizeItem> = optimize::OPTIMIZE_ITEMS
                    .iter()
                    .filter(|item| item.batch == batch && item.category == category)
                    .collect();
                if items.is_empty() {
                    continue;
                }
                let mut card = div()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .p_3()
                    .bg(rgb(0x232329))
                    .rounded_lg()
                    .child(
                        div()
                            .text_color(rgb(0xffffff))
                            .child(format!("{batch_name} · {category_name}")),
                    );
                for item in items {
                    card = card.child(self.render_optimize_row(item, cx));
                }
                column = column.child(card);
            }
        }

        div()
            .flex_1()
            .id("optimize-scroll")
            .overflow_y_scroll()
            .child(column)
    }

    /// 最佳化項目的一列：名稱＋風險＋說明＋開關／下拉按鈕。
    fn render_optimize_row(&self, item: &optimize::OptimizeItem, cx: &mut Context<Self>) -> Div {
        let id = item.id.to_string();
        let control = if item.is_choice {
            let current = self
                .optimize_choices
                .get(item.id)
                .copied()
                .flatten()
                .and_then(|i| item.choice_options.get(i))
                .map(|o| o.label.to_string())
                .unwrap_or_else(|| "未設定".to_string());
            let id_clone = id.clone();
            div()
                .px_3()
                .py_1()
                .rounded_md()
                .bg(rgb(0x2e2e38))
                .text_color(rgb(0xffffff))
                .id(format!("opt-choice-{id}"))
                .on_click(cx.listener(move |this, _, _, cx| {
                    let id = id_clone.clone();
                    this.cycle_optimize_choice(&id);
                    cx.notify();
                }))
                .child(format!("{current} ▸"))
        } else {
            let state = self.optimize_toggles.get(item.id).copied().flatten();
            let armed = item.risk == optimize::Risk::Risky
                && self.confirm_risky.as_deref() == Some(item.id);
            let (label, active) = if armed {
                ("確認套用？".to_string(), true)
            } else {
                match state {
                    Some(true) => ("開 ✓".to_string(), true),
                    Some(false) => ("關".to_string(), false),
                    None => ("未設定".to_string(), false),
                }
            };
            let id_clone = id.clone();
            div()
                .px_3()
                .py_1()
                .rounded_md()
                .bg(rgb(if armed {
                    0xd43d3d
                } else if active {
                    0x4f8cff
                } else {
                    0x2e2e38
                }))
                .text_color(rgb(0xffffff))
                .id(format!("opt-toggle-{id}"))
                .on_click(cx.listener(move |this, _, _, cx| {
                    let id = id_clone.clone();
                    this.toggle_optimize(&id);
                    cx.notify();
                }))
                .child(label)
        };
        let risk = match item.risk {
            optimize::Risk::Safe => "安全",
            optimize::Risk::Moderate => "中等",
            optimize::Risk::Risky => "高風險",
        };
        let restart = item.requires_restart.as_str();
        let mut name = format!("{}（{risk}", item.name);
        if item.needs_elevation() {
            name.push_str("，需管理員");
        }
        if !restart.is_empty() {
            name.push('，');
            name.push_str(restart);
        }
        name.push('）');
        div()
            .flex()
            .flex_row()
            .items_center()
            .gap_3()
            .child(control)
            .child(
                div()
                    .flex()
                    .flex_col()
                    .child(div().text_color(rgb(0xe8e8ea)).child(name))
                    .child(
                        div()
                            .text_sm()
                            .text_color(rgb(0x9a9aa3))
                            .child(item.desc.to_string()),
                    ),
            )
    }

    fn render_customize_row(&self, item: &optimize::CustomizeItem, cx: &mut Context<Self>) -> Div {
        let id = item.id.to_string();
        let control = if item.is_toggle {
            let state = self.optimize_toggles.get(item.id).copied().flatten();
            let (label, active) = match state {
                Some(true) => ("開 ✓".to_string(), true),
                Some(false) => ("關".to_string(), false),
                None => ("未設定".to_string(), false),
            };
            let id_clone = id.clone();
            div()
                .px_3()
                .py_1()
                .rounded_md()
                .bg(rgb(if active { 0x4f8cff } else { 0x2e2e38 }))
                .text_color(rgb(0xffffff))
                .id(format!("opt-toggle-{id}"))
                .on_click(cx.listener(move |this, _, _, cx| {
                    let id = id_clone.clone();
                    this.toggle_customize(&id);
                    cx.notify();
                }))
                .child(label)
        } else {
            let options = item.active_options();
            let current = self
                .optimize_choices
                .get(item.id)
                .copied()
                .flatten()
                .and_then(|i| options.get(i))
                .map(|o| o.label.to_string())
                .unwrap_or_else(|| "未設定".to_string());
            let id_clone = id.clone();
            div()
                .px_3()
                .py_1()
                .rounded_md()
                .bg(rgb(0x2e2e38))
                .text_color(rgb(0xffffff))
                .id(format!("opt-choice-{id}"))
                .on_click(cx.listener(move |this, _, _, cx| {
                    let id = id_clone.clone();
                    this.cycle_customize_choice(&id);
                    cx.notify();
                }))
                .child(format!("{current} ▸"))
        };
        let name = if item.needs_elevation {
            format!("{}（需管理員）", item.name)
        } else {
            item.name.to_string()
        };
        div()
            .flex()
            .flex_row()
            .items_center()
            .gap_3()
            .child(control)
            .child(
                div()
                    .flex()
                    .flex_col()
                    .child(div().text_color(rgb(0xe8e8ea)).child(name))
                    .child(
                        div()
                            .text_sm()
                            .text_color(rgb(0x9a9aa3))
                            .child(item.desc.to_string()),
                    ),
            )
    }

    /// 裝置電量分頁：無線滑鼠／鍵盤／耳機／手把電量（通用路徑）。
    fn render_battery_tab(&self, cx: &mut Context<Self>) -> Stateful<Div> {
        let threshold = self.settings.battery_low_threshold;
        let mut column = div().flex().flex_col().gap_3();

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
                            .child("裝置電量（藍牙／XInput／HID 通用路徑）".to_string()),
                    )
                    .child(
                        div()
                            .flex_1()
                            .text_sm()
                            .text_color(rgb(0x9a9aa3))
                            .child(format!(
                                "每 {} 秒在背景檢查一次，電量 ≤ {}% 時跳通知（同一台只通知一次，\
                        充回門檻以上後才會再通知）。Xbox 手把只有粗略等級，百分比是約略值。",
                                self.settings.battery_poll_secs, threshold
                            )),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap_2()
                            .child(
                                div()
                                    .text_sm()
                                    .text_color(rgb(0xe8e8ea))
                                    .child("低電量門檻".to_string()),
                            )
                            .child(step_button("−").id("battery-threshold-down").on_click(
                                cx.listener(|this, _, _, cx| {
                                    this.adjust_battery_threshold(-1);
                                    cx.notify();
                                }),
                            ))
                            .child(
                                div()
                                    .text_sm()
                                    .text_color(rgb(0xffffff))
                                    .child(format!("{threshold}%")),
                            )
                            .child(step_button("＋").id("battery-threshold-up").on_click(
                                cx.listener(|this, _, _, cx| {
                                    this.adjust_battery_threshold(1);
                                    cx.notify();
                                }),
                            )),
                    ),
            );

        let visible: Vec<&BatteryDevice> = self
            .battery_devices
            .iter()
            .filter(|d| !self.settings.battery_hidden.contains(&d.key))
            .collect();
        let hidden: Vec<&BatteryDevice> = self
            .battery_devices
            .iter()
            .filter(|d| self.settings.battery_hidden.contains(&d.key))
            .collect();

        if self.battery_devices.is_empty() {
            column = column.child(
                div()
                    .p_3()
                    .bg(rgb(0x232329))
                    .rounded_lg()
                    .text_sm()
                    .text_color(rgb(0x9a9aa3))
                    .child(
                        "目前讀不到任何裝置電量。藍牙裝置要先配對並連線；\
                        部分品牌滑鼠／鍵盤走廠商專屬協定，通用路徑讀不到（之後版本再補）。"
                            .to_string(),
                    ),
            );
        } else {
            let mut card = div()
                .flex()
                .flex_col()
                .gap_2()
                .p_3()
                .bg(rgb(0x232329))
                .rounded_lg()
                .child(
                    div()
                        .text_color(rgb(0xffffff))
                        .child(format!("裝置（{} 台）", visible.len())),
                );
            for device in &visible {
                card = card.child(self.render_battery_row(device, false, cx));
            }
            if !hidden.is_empty() {
                card = card.child(
                    div()
                        .text_sm()
                        .text_color(rgb(0x9a9aa3))
                        .child(format!("已隱藏（{} 台）", hidden.len())),
                );
                for device in &hidden {
                    card = card.child(self.render_battery_row(device, true, cx));
                }
            }
            column = column.child(card);
        }

        div()
            .flex_1()
            .id("battery-scroll")
            .overflow_y_scroll()
            .child(column)
    }

    fn render_battery_row(
        &self,
        device: &BatteryDevice,
        hidden: bool,
        cx: &mut Context<Self>,
    ) -> Div {
        let threshold = self.settings.battery_low_threshold;
        let low = device
            .percent
            .map(|p| u32::from(p) <= threshold)
            .unwrap_or(false);
        let percent_text = match device.percent {
            Some(p) if device.charging => format!("{p}% ⚡"),
            Some(p) => format!("{p}%"),
            None => "—".to_string(),
        };
        let key = device.key.clone();
        div()
            .flex()
            .flex_row()
            .items_center()
            .gap_3()
            .child(
                div()
                    .flex_1()
                    .flex()
                    .flex_col()
                    .child(
                        div()
                            .text_color(rgb(if hidden { 0x9a9aa3 } else { 0xffffff }))
                            .child(device.name.clone()),
                    )
                    .child(div().text_sm().text_color(rgb(0x9a9aa3)).child(format!(
                        "{} · {}{}",
                        device.kind.label(),
                        device.source,
                        if device.connected {
                            ""
                        } else {
                            " · 未連線"
                        }
                    ))),
            )
            .child(
                div()
                    .text_lg()
                    .text_color(rgb(if low { 0xd43d3d } else { 0xffffff }))
                    .child(percent_text),
            )
            .child(
                step_button(if hidden { "顯示" } else { "隱藏" })
                    .id(format!("battery-hide-{}", device.key))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.toggle_battery_hidden(&key.clone());
                        cx.notify();
                    })),
            )
    }

    /// 工具分頁：一鍵動作（還原點／DNS／Windows 功能／修復／OneDrive）。
    fn render_tools_tab(&self, cx: &mut Context<Self>) -> Stateful<Div> {
        let mut column = div().flex().flex_col().gap_3();

        // 系統還原點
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
                        .text_color(rgb(0xffffff))
                        .child("系統還原點".to_string()),
                )
                .child(div().text_sm().text_color(rgb(0x9a9aa3)).child(
                    "套用最佳化或修復前先建立一個還原點，出問題可還原（需管理員、系統保護需開啟）。"
                        .to_string(),
                ))
                .child(
                    step_button("建立還原點")
                        .id("tool-restore-point")
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.run_tool_ui(
                                "create-restore-point",
                                &[],
                                false,
                                "建立系統還原點",
                            );
                            cx.notify();
                        })),
                ),
        );

        // DNS 切換
        let mut dns_card = div()
            .flex()
            .flex_col()
            .gap_2()
            .p_3()
            .bg(rgb(0x232329))
            .rounded_lg()
            .child(
                div()
                    .text_color(rgb(0xffffff))
                    .child("DNS 切換".to_string()),
            )
            .child(
                div()
                    .text_sm()
                    .text_color(rgb(0x9a9aa3))
                    .child(self.dns_display.clone()),
            );
        let mut dns_row = div().flex().flex_row().flex_wrap().gap_2();
        for preset in tools::DNS_PRESETS {
            let preset_id = preset.id;
            let label = format!("{}（{}）", preset.name, preset.primary);
            dns_row = dns_row.child(
                step_button(&label)
                    .id(format!("tool-dns-{preset_id}"))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.run_tool_ui("set-dns", &[preset_id], false, "DNS 切換");
                        cx.notify();
                    })),
            );
        }
        dns_row = dns_row.child(
            step_button("自動取得（DHCP）")
                .id("tool-dns-dhcp")
                .on_click(cx.listener(|this, _, _, cx| {
                    this.run_tool_ui("set-dns", &["dhcp"], false, "DNS 切換");
                    cx.notify();
                })),
        );
        dns_card = dns_card.child(dns_row);
        column = column.child(dns_card);

        // Windows 選用功能
        let mut feature_card = div()
            .flex()
            .flex_col()
            .gap_2()
            .p_3()
            .bg(rgb(0x232329))
            .rounded_lg()
            .child(
                div()
                    .text_color(rgb(0xffffff))
                    .child("Windows 選用功能".to_string()),
            );
        if self.feature_loading && self.feature_states.is_none() {
            feature_card = feature_card.child(
                div()
                    .text_sm()
                    .text_color(rgb(0x9a9aa3))
                    .child("狀態查詢中（DISM）…".to_string()),
            );
        }
        for feature in tools::WINDOWS_FEATURES {
            let state = self
                .feature_states
                .as_ref()
                .and_then(|states| states.get(feature.id).copied());
            let (button_label, enable) = match state {
                Some(true) => ("已啟用 · 點此停用", false),
                Some(false) => ("已停用 · 點此啟用", true),
                None => ("狀態未知 · 點此啟用", true),
            };
            let feature_id = feature.id;
            let feature_name = feature.name;
            feature_card = feature_card.child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap_3()
                    .child(
                        div()
                            .flex_1()
                            .flex()
                            .flex_col()
                            .child(
                                div()
                                    .text_color(rgb(0xffffff))
                                    .child(feature.name.to_string()),
                            )
                            .child(
                                div()
                                    .text_sm()
                                    .text_color(rgb(0x9a9aa3))
                                    .child(feature.desc.to_string()),
                            ),
                    )
                    .child(
                        step_button(button_label)
                            .id(format!("tool-feature-{feature_id}"))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.run_tool_ui(
                                    "set-feature",
                                    &[feature_id, if enable { "on" } else { "off" }],
                                    false,
                                    feature_name,
                                );
                                cx.notify();
                            })),
                    ),
            );
        }
        column = column.child(feature_card);

        // 修復工具
        let mut repair_card = div()
            .flex()
            .flex_col()
            .gap_2()
            .p_3()
            .bg(rgb(0x232329))
            .rounded_lg()
            .child(
                div()
                    .text_color(rgb(0xffffff))
                    .child("修復工具".to_string()),
            );
        for tool in tools::REPAIR_TOOLS {
            let tool_id = tool.id;
            let tool_name = tool.name;
            let destructive = tool.destructive;
            let armed = self
                .confirm_tool
                .as_deref()
                .map(|key| key.starts_with(tool_id))
                .unwrap_or(false);
            repair_card = repair_card.child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap_3()
                    .child(
                        div()
                            .flex_1()
                            .flex()
                            .flex_col()
                            .child(div().text_color(rgb(0xffffff)).child(tool.name.to_string()))
                            .child(
                                div()
                                    .text_sm()
                                    .text_color(rgb(0x9a9aa3))
                                    .child(tool.desc.to_string()),
                            ),
                    )
                    .child(
                        div()
                            .px_3()
                            .py_1()
                            .bg(rgb(if armed { 0xd43d3d } else { 0x2e2e38 }))
                            .rounded_md()
                            .text_color(rgb(0xe8e8ea))
                            .id(format!("tool-repair-{tool_id}"))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.run_tool_ui(tool_id, &[], destructive, tool_name);
                                cx.notify();
                            }))
                            .child(if armed { "確認執行？" } else { "執行" }.to_string()),
                    ),
            );
        }
        column = column.child(repair_card);

        // OneDrive 移除
        let onedrive_armed = self
            .confirm_tool
            .as_deref()
            .map(|key| key.starts_with("remove-onedrive"))
            .unwrap_or(false);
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
                        .text_color(rgb(0xffffff))
                        .child("OneDrive 移除".to_string()),
                )
                .child(
                    div().text_sm().text_color(rgb(0x9a9aa3)).child(
                        "用官方解除安裝程式移除 OneDrive。檔案還在使用者資料夾的 OneDrive 目錄裡；\
                    要裝回來可執行 winget install Microsoft.OneDrive。"
                            .to_string(),
                    ),
                )
                .child(
                    div()
                        .px_3()
                        .py_1()
                        .bg(rgb(if onedrive_armed { 0xd43d3d } else { 0x2e2e38 }))
                        .rounded_md()
                        .text_color(rgb(0xe8e8ea))
                        .id("tool-remove-onedrive")
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.run_tool_ui("remove-onedrive", &[], true, "OneDrive 移除");
                            cx.notify();
                        }))
                        .child(
                            if onedrive_armed {
                                "確認移除？"
                            } else {
                                "移除 OneDrive"
                            }
                            .to_string(),
                        ),
                ),
        );

        div()
            .flex_1()
            .id("tools-scroll")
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
            Tab::Optimize => self.render_optimize_tab(cx).into_any_element(),
            Tab::Battery => self.render_battery_tab(cx).into_any_element(),
            Tab::Tools => self.render_tools_tab(cx).into_any_element(),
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
