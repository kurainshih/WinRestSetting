//! GPUI 主視窗（v0.14 起改成 Windows 11「設定」App 的版面）。
//!
//! - 左側導覽清單：音量、螢幕亮度、設定、最佳化、裝置電量、工具（圖示＋文字，
//!   選取項目有淡底色與強調色指示條），最下面是「隱藏到系統匣」。
//! - 右側：頁面標題（最佳化的子頁面用麵包屑「最佳化 › 桌面」）、右上角「重新整理」，
//!   下面是群組標題＋圓角卡片列；可展開的卡片（程式／螢幕細部設定、亮度排程、
//!   DNS、下拉型最佳化項目）點標題列展開。
//! - 亮色／暗色跟著 Windows「應用程式模式」走，元件外觀在 `fluent.rs`。
//!
//! 拖曳滑桿的實作方式：每個滑桿裡放一個 `canvas`，在 prepaint 階段把軌道的實際
//! bounds 記到 `slider_bounds`；滑鼠按下時依點擊位置換算比例，拖曳時由根容器的
//! mouse move 事件持續更新（就算指標移出軌道也繼續跟隨），放開時才把設定寫入磁碟。
//! 以前是用「視窗寬度減固定邊距」推算軌道位置，版面一改就對不準；改成量實際 bounds
//! 之後，滑桿放在卡片右邊、頁面捲動都不受影響。

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use std::sync::mpsc;

use crate::audio::{self, AudioSession, MasterVolume};
use crate::battery::{self, BatteryDevice, DeviceKind as BatteryKind};
use crate::display::{self, BrightnessSource, Monitor};
use crate::elevate;
use crate::fluent::{self, ButtonKind, Glyph, Theme};
use crate::normalize;
use crate::optimize::{self, ItemState};
use crate::settings::{self, ScheduleEntry, Settings};
use crate::startup;
use crate::taskbar_speed;
use crate::tools;
use crate::tray::{TrayCommand, TrayRequest};
use gpui::{
    Bounds, Context, Div, FontWeight, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent,
    Pixels, ScrollEvent, Stateful, Window, canvas, div, prelude::*, px,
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

/// 左側導覽清單：分頁、圖示、名稱。
const NAV_ITEMS: [(Tab, Glyph, &str); 6] = [
    (Tab::Volume, Glyph::Volume, "音量"),
    (Tab::Display, Glyph::Brightness, "螢幕亮度"),
    (Tab::Settings, Glyph::Settings, "設定"),
    (Tab::Optimize, Glyph::Speed, "最佳化"),
    (Tab::Battery, Glyph::Battery, "裝置電量"),
    (Tab::Tools, Glyph::Repair, "工具"),
];

fn tab_title(tab: Tab) -> &'static str {
    NAV_ITEMS
        .iter()
        .find(|(t, _, _)| *t == tab)
        .map(|(_, _, name)| *name)
        .unwrap_or("")
}

/// 最佳化頁的一個子頁面（Windows 11 設定頁的「點進去」）。
enum OptGroupKind {
    /// 自訂項目：分類＋要顯示的小節（依序）。
    Customize {
        category: &'static str,
        sections: &'static [&'static str],
    },
    /// 最佳化項目：第幾批。
    Batch(u8),
}

struct OptGroup {
    title: &'static str,
    glyph: Glyph,
    kind: OptGroupKind,
}

/// 最佳化頁的子頁面清單。自訂：Desktop（桌面圖示／桌面行為）、Preferences（工作列／外觀／
/// 檔案總管）、Gaming（遊戲設定／輸入／顯示）、SystemFeatures（輸入／開機／網路／開發人員／電源）；
/// 最佳化：第 3～7 批。
const OPT_GROUPS: [OptGroup; 9] = [
    OptGroup {
        title: "桌面",
        glyph: Glyph::Monitor,
        kind: OptGroupKind::Customize {
            category: "Desktop",
            sections: &["桌面圖示", "桌面行為"],
        },
    },
    OptGroup {
        title: "喜好設定",
        glyph: Glyph::Personalize,
        kind: OptGroupKind::Customize {
            category: "Preferences",
            sections: &["工作列", "外觀", "檔案總管"],
        },
    },
    OptGroup {
        title: "遊戲",
        glyph: Glyph::Game,
        kind: OptGroupKind::Customize {
            category: "Gaming",
            sections: &["遊戲設定", "輸入", "顯示"],
        },
    },
    OptGroup {
        title: "系統功能",
        glyph: Glyph::System,
        kind: OptGroupKind::Customize {
            category: "SystemFeatures",
            sections: &["輸入", "開機", "網路", "開發人員", "電源"],
        },
    },
    OptGroup {
        title: "第 3 批 · 安全",
        glyph: Glyph::Shield,
        kind: OptGroupKind::Batch(3),
    },
    OptGroup {
        title: "第 4 批 · 中等",
        glyph: Glyph::Speed,
        kind: OptGroupKind::Batch(4),
    },
    OptGroup {
        title: "第 5 批 · 高風險",
        glyph: Glyph::Warning,
        kind: OptGroupKind::Batch(5),
    },
    OptGroup {
        title: "第 6 批 · 安全",
        glyph: Glyph::Shield,
        kind: OptGroupKind::Batch(6),
    },
    OptGroup {
        title: "第 7 批 · 中等",
        glyph: Glyph::Speed,
        kind: OptGroupKind::Batch(7),
    },
];

/// 最佳化項目的原分類（id → 中文名稱），子頁面依這個順序分組。
const OPT_CATEGORIES: [(&str, &str); 7] = [
    ("AI", "AI"),
    ("BloatwareAndServices", "臃腫軟體與服務"),
    ("Gpu", "顯示卡"),
    ("PowerManagement", "電源管理"),
    ("SecurityAndPrivacy", "安全性與隱私"),
    ("UserExperience", "使用者體驗"),
    ("Performance", "效能"),
];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum DragKind {
    Master,
    Session,
    Monitor,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
struct DragTarget {
    kind: DragKind,
    index: usize,
}

/// 每個滑桿軌道上一次畫出來的位置（視窗座標），prepaint 時更新。
type SliderBounds = Rc<RefCell<HashMap<DragTarget, Bounds<Pixels>>>>;

/// 滑鼠 x 座標換成滑桿比例（0～1）；該滑桿還沒畫過就回傳 None。
fn fraction_in(map: &SliderBounds, target: DragTarget, x: Pixels) -> Option<f32> {
    let bounds = *map.borrow().get(&target)?;
    fraction_in_bounds(bounds, x)
}

fn fraction_in_bounds(bounds: Bounds<Pixels>, x: Pixels) -> Option<f32> {
    if bounds.size.width <= px(0.) {
        return None;
    }
    Some(((x - bounds.origin.x) / bounds.size.width).clamp(0.0, 1.0))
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
    /// 最佳化頁目前打開的子頁面（`OPT_GROUPS` 的 index）；None＝最佳化首頁。
    opt_page: Option<usize>,
    /// 已展開的卡片（key 例如 `proc:chrome.exe`、`sched:<id>`、`choice:<id>`、`dns`）。
    expanded: HashSet<String>,
    /// 每個滑桿軌道上一次畫出來的位置，拖曳時換算比例用。
    slider_bounds: SliderBounds,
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
impl WinRestApp {
    pub fn new(
        tray_tx: Option<mpsc::Sender<TrayRequest>>,
        cmd_tx: Option<mpsc::Sender<TrayCommand>>,
    ) -> Self {
        let mut app = Self {
            tab: Tab::Volume,
            opt_page: None,
            expanded: HashSet::new(),
            slider_bounds: Rc::new(RefCell::new(HashMap::new())),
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

    // ---------- 介面小工具（把外觀元件接上點擊行為） ----------

    fn toggle_expanded(&mut self, key: &str) {
        if !self.expanded.remove(key) {
            self.expanded.insert(key.to_string());
        }
    }

    /// 切換分頁（左側導覽清單）。
    fn select_tab(&mut self, tab: Tab) {
        self.tab = tab;
        self.opt_page = None;
        match tab {
            Tab::Optimize => self.refresh_optimize(),
            Tab::Battery => self.refresh_battery(),
            Tab::Tools => self.refresh_tools(),
            _ => {}
        }
    }

    /// 開關：點一下呼叫 `f`。
    fn switch(
        &self,
        t: Theme,
        cx: &mut Context<Self>,
        id: String,
        state: Option<bool>,
        f: impl Fn(&mut Self) + 'static,
    ) -> Stateful<Div> {
        fluent::toggle_switch(t, state)
            .id(id)
            .on_click(cx.listener(move |this, _, _, cx| {
                f(this);
                cx.notify();
            }))
    }

    /// 按鈕：點一下呼叫 `f`。
    fn button(
        &self,
        t: Theme,
        cx: &mut Context<Self>,
        id: String,
        label: impl Into<String>,
        kind: ButtonKind,
        f: impl Fn(&mut Self) + 'static,
    ) -> Stateful<Div> {
        fluent::button(t, label, kind)
            .id(id)
            .on_click(cx.listener(move |this, _, _, cx| {
                f(this);
                cx.notify();
            }))
    }

    /// 數字微調 [−] 數值 [＋]：按 − 呼叫 `f(-1)`、按 ＋ 呼叫 `f(1)`。
    fn stepper(
        &self,
        t: Theme,
        cx: &mut Context<Self>,
        id: String,
        value: String,
        value_width: f32,
        f: impl Fn(&mut Self, i32) + 'static,
    ) -> Div {
        let f = Rc::new(f);
        let f_up = f.clone();
        div()
            .flex()
            .flex_row()
            .items_center()
            .gap(px(8.))
            .child(
                fluent::step_box(t)
                    .id(format!("{id}-down"))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        f(this, -1);
                        cx.notify();
                    }))
                    .child("−"),
            )
            .child(fluent::value_text(t, value, value_width).justify_center())
            .child(
                fluent::step_box(t)
                    .id(format!("{id}-up"))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        f_up(this, 1);
                        cx.notify();
                    }))
                    .child("＋"),
            )
    }

    /// 可展開卡片的標題列：點整列展開／收合。
    #[allow(clippy::too_many_arguments)]
    fn expander_header(
        &self,
        t: Theme,
        cx: &mut Context<Self>,
        key: String,
        leading: Option<Div>,
        title: impl IntoElement,
        desc: Option<String>,
        summary: Option<String>,
    ) -> Stateful<Div> {
        let expanded = self.expanded.contains(&key);
        let id = format!("expander-{key}");
        fluent::row_inner(
            t,
            leading,
            title,
            desc,
            fluent::expander_trailing(t, summary, expanded),
        )
        .id(id)
        .cursor_pointer()
        .hover(move |s| s.bg(t.card_hover))
        .on_click(cx.listener(move |this, _, _, cx| {
            this.toggle_expanded(&key);
            cx.notify();
        }))
    }

    /// 展開卡片裡的一個單選項目（圓圈＋文字），點一下呼叫 `f`。
    fn radio_row(
        &self,
        t: Theme,
        cx: &mut Context<Self>,
        id: String,
        label: &str,
        selected: bool,
        f: impl Fn(&mut Self) + 'static,
    ) -> Stateful<Div> {
        div()
            .id(id)
            .flex()
            .flex_row()
            .items_center()
            .gap(px(12.))
            .min_h(px(44.))
            .pl(px(fluent::CARD_INDENT))
            .pr(px(fluent::CARD_PAD_X))
            .border_t_1()
            .border_color(t.divider)
            .cursor_pointer()
            .hover(move |s| s.bg(t.card_hover))
            .on_click(cx.listener(move |this, _, _, cx| {
                f(this);
                cx.notify();
            }))
            .child(fluent::radio(t, selected))
            .child(div().text_sm().text_color(t.text).child(label.to_string()))
    }

    /// Windows 11 風格的滑桿（寬 200）：按下開始拖曳、滾輪微調。
    /// 軌道實際位置由裡面的 canvas 在 prepaint 時量出來。
    fn slider(
        &self,
        t: Theme,
        cx: &mut Context<Self>,
        target: DragTarget,
        fraction: f32,
        enabled: bool,
    ) -> Stateful<Div> {
        let bounds_for_down = self.slider_bounds.clone();
        let bounds_for_paint = self.slider_bounds.clone();
        div()
            .id(format!("slider-{target:?}"))
            .relative()
            .flex()
            .flex_none()
            .flex_row()
            .items_center()
            .w(px(fluent::SLIDER_W))
            .h(px(32.))
            .cursor_pointer()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, event: &MouseDownEvent, _window, cx| {
                    if let Some(fraction) = fraction_in(&bounds_for_down, target, event.position.x)
                    {
                        this.begin_drag(target, fraction);
                        cx.notify();
                    }
                }),
            )
            .on_scroll(cx.listener(move |this, event: &ScrollEvent, _window, cx| {
                let direction = crate::flyout::wheel_direction(&event.delta);
                if direction == 0 {
                    return;
                }
                match target.kind {
                    DragKind::Master => this.adjust_master(0.05 * direction as f32),
                    DragKind::Session => this.adjust_session(target.index, direction),
                    DragKind::Monitor => this.adjust_monitor(target.index, direction),
                }
                cx.stop_propagation();
                cx.notify();
            }))
            .child(fluent::slider_track(t, fraction, enabled))
            .child(
                canvas(
                    move |bounds, _window, _cx| {
                        bounds_for_paint.borrow_mut().insert(target, bounds);
                    },
                    |_, _, _, _| {},
                )
                .absolute()
                .top_0()
                .left_0()
                .size_full(),
            )
    }

    /// 音量卡片右邊：靜音按鈕、數字、滑桿（跟 Windows 11 音效頁的「音量」一樣）。
    fn volume_control(
        &self,
        t: Theme,
        cx: &mut Context<Self>,
        target: DragTarget,
        volume: f32,
        muted: bool,
        on_mute: impl Fn(&mut Self) + 'static,
    ) -> Div {
        let glyph = if muted { Glyph::Mute } else { Glyph::Volume };
        div()
            .flex()
            .flex_row()
            .items_center()
            .gap(px(8.))
            .child(
                fluent::icon_button(t, glyph, t.text)
                    .id(format!("mute-{target:?}"))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        on_mute(this);
                        cx.notify();
                    })),
            )
            .child(fluent::value_text(
                t,
                if muted {
                    "靜音".to_string()
                } else {
                    format!("{}", (volume * 100.0).round() as u32)
                },
                32.0,
            ))
            .child(self.slider(t, cx, target, volume, !muted))
    }

    // ---------- 版面 ----------

    fn render_nav(&self, t: Theme, cx: &mut Context<Self>) -> Div {
        let mut nav = div()
            .flex()
            .flex_col()
            .flex_none()
            .w(px(fluent::NAV_WIDTH))
            .h_full()
            .px(px(12.))
            .pt(px(16.))
            .pb(px(12.))
            .gap(px(4.))
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(12.))
                    .px(px(16.))
                    .pb(px(16.))
                    .child(fluent::icon(Glyph::Settings, t.accent))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .child(
                                div()
                                    .text_sm()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(t.text)
                                    .child("WinRestSetting"),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(t.text_secondary)
                                    .child(format!("版本 {}", env!("CARGO_PKG_VERSION"))),
                            ),
                    ),
            );
        for (tab, glyph, label) in NAV_ITEMS {
            nav = nav.child(
                fluent::nav_item(t, glyph, label, self.tab == tab)
                    .id(format!("nav-{label}"))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.select_tab(tab);
                        cx.notify();
                    })),
            );
        }
        nav.child(div().flex_1()).child(
            fluent::nav_item(t, Glyph::Minimize, "隱藏到系統匣", false)
                .id("hide-to-tray")
                .on_click(cx.listener(|this, _, _, cx| {
                    this.hide_to_tray();
                    cx.notify();
                })),
        )
    }

    /// 頁面標題列：標題（子頁面是麵包屑）＋右邊「重新整理」。
    fn render_page_header(&self, t: Theme, cx: &mut Context<Self>) -> Div {
        let title: Div = match (self.tab, self.opt_page.and_then(|i| OPT_GROUPS.get(i))) {
            (Tab::Optimize, Some(group)) => div()
                .flex()
                .flex_row()
                .items_center()
                .gap(px(12.))
                .child(
                    fluent::page_title(t, tab_title(Tab::Optimize))
                        .text_color(t.text_secondary)
                        .id("breadcrumb-optimize")
                        .cursor_pointer()
                        .hover(move |s| s.text_color(t.text))
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.opt_page = None;
                            cx.notify();
                        })),
                )
                .child(fluent::icon(Glyph::ChevronRight, t.text_secondary).text_size(px(14.)))
                .child(fluent::page_title(t, group.title)),
            _ => fluent::page_title(t, tab_title(self.tab)),
        };
        div()
            .flex()
            .flex_row()
            .items_center()
            .gap(px(16.))
            .px(px(40.))
            .pt(px(28.))
            .pb(px(12.))
            .child(div().flex_1().min_w_0().child(title))
            .child(self.button(
                t,
                cx,
                "refresh".to_string(),
                "重新整理",
                ButtonKind::Standard,
                |this| this.refresh(),
            ))
    }

    // ---------- 音量 ----------

    fn render_volume_page(&self, t: Theme, cx: &mut Context<Self>) -> Div {
        let mut page = div().flex().flex_col();

        page = page.child(fluent::group_header(t, "輸出"));
        let master_card = match &self.master {
            Some(master) => fluent::card_row(
                t,
                Some(Glyph::Speaker),
                "主音量",
                Some(master.device_name.clone()),
                self.volume_control(
                    t,
                    cx,
                    DragTarget {
                        kind: DragKind::Master,
                        index: 0,
                    },
                    master.volume,
                    master.muted,
                    |this| this.toggle_master_mute(),
                ),
            ),
            None => fluent::card_row(
                t,
                Some(Glyph::Speaker),
                "找不到輸出裝置",
                Some("確認喇叭或耳機已連接，再按「重新整理」。".to_string()),
                div(),
            ),
        };
        page = page.child(fluent::group().child(master_card));

        page = page.child(fluent::group_header(t, "應用程式"));
        let mut apps = fluent::group();
        for (index, session) in self.sessions.iter().enumerate() {
            let (leading, desc) = if session.is_system_sounds {
                (fluent::icon(Glyph::Speaker, t.text), "系統音效".to_string())
            } else {
                (
                    fluent::app_badge(&session.name),
                    format!("{} · PID {}", session.process_name, session.process_id),
                )
            };
            apps = apps.child(fluent::card_shell(t).child(fluent::row_inner(
                t,
                Some(leading),
                session.name.clone(),
                Some(desc),
                self.volume_control(
                    t,
                    cx,
                    DragTarget {
                        kind: DragKind::Session,
                        index,
                    },
                    session.volume,
                    session.muted,
                    move |this| this.toggle_session_mute(index),
                ),
            )));
        }
        if self.sessions.is_empty() {
            apps = apps.child(fluent::card_row(
                t,
                Some(Glyph::Info),
                "目前沒有正在發聲的程式",
                Some("播放音樂或影片後按右上角的「重新整理」。".to_string()),
                div(),
            ));
        }
        page.child(apps).child(fluent::caption(
            t,
            "滑鼠滾輪也可以微調。全域快捷鍵：Ctrl+Alt+↑/↓ 音量 · Ctrl+Alt+M 靜音 · \
             Ctrl+Alt+Shift+↑/↓ 亮度（僅 Windows）。",
        ))
    }

    // ---------- 螢幕亮度 ----------

    fn render_display_page(&self, t: Theme, cx: &mut Context<Self>) -> Div {
        let mut list = fluent::group();
        for (index, monitor) in self.monitors.iter().enumerate() {
            let percent = monitor.brightness_percent();
            let adjustable = monitor.adjustable();
            let mut desc = if !adjustable {
                "不支援 DDC/CI 也不支援 WMI，無法調整".to_string()
            } else {
                match monitor.source {
                    BrightnessSource::Ddc => "DDC/CI".to_string(),
                    BrightnessSource::Wmi => "內建螢幕（WMI）".to_string(),
                }
            };
            if monitor.primary {
                desc.push_str(" · 主螢幕");
            }
            let control = div()
                .flex()
                .flex_row()
                .items_center()
                .gap(px(8.))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_center()
                        .size(px(32.))
                        .child(fluent::icon(Glyph::Brightness, t.text_secondary)),
                )
                .child(fluent::value_text(
                    t,
                    if adjustable {
                        percent.to_string()
                    } else {
                        "—".to_string()
                    },
                    32.0,
                ))
                .child(self.slider(
                    t,
                    cx,
                    DragTarget {
                        kind: DragKind::Monitor,
                        index,
                    },
                    percent as f32 / 100.0,
                    adjustable,
                ));
            list = list.child(fluent::card_row(
                t,
                Some(Glyph::Monitor),
                monitor.name.clone(),
                Some(desc),
                control,
            ));
        }
        if self.monitors.is_empty() {
            list = list.child(fluent::card_row(
                t,
                Some(Glyph::Info),
                "找不到螢幕",
                None,
                div(),
            ));
        }
        div()
            .flex()
            .flex_col()
            .child(fluent::group_header(t, "亮度"))
            .child(list)
            .child(fluent::caption(
                t,
                "亮度優先走 DDC/CI（VCP 0x10）；不支援 DDC/CI 的內建螢幕改走 WMI。\
                 拖曳滑桿直接調整，滑鼠滾輪依「設定」頁的步進微調。\
                 全域快捷鍵：Ctrl+Alt+Shift+↑/↓ 亮度（僅 Windows）。",
            ))
    }

    // ---------- 設定 ----------

    fn render_settings_page(&self, t: Theme, cx: &mut Context<Self>) -> Div {
        let mut page = div().flex().flex_col();

        // ---------- 一般 ----------
        let net_on = self.settings.net_speed_taskbar;
        let mut net_card = fluent::card_shell(t).child(fluent::row_inner(
            t,
            Some(fluent::icon(Glyph::Globe, t.text)),
            "工作列網速",
            Some(
                "在通知區域左邊每秒更新上傳 ↑ 與下載 ↓ 速度，旁邊是音量與螢幕按鈕；\
                 點網速可以看各軟體的流量並限速。關掉時兩個按鈕回到系統匣。"
                    .to_string(),
            ),
            self.switch(t, cx, "net-speed-toggle".into(), Some(net_on), |this| {
                this.toggle_net_speed()
            }),
        ));
        if net_on && let Some(problem) = taskbar_speed::status().problem {
            net_card = net_card.child(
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
        page = page.child(fluent::group_header(t, "一般")).child(
            fluent::group()
                .child(fluent::card_row(
                    t,
                    Some(Glyph::Power),
                    "開機時自動啟動",
                    Some("登入 Windows 後自動常駐在系統匣。".to_string()),
                    self.switch(
                        t,
                        cx,
                        "startup-toggle".into(),
                        Some(self.startup_enabled),
                        |this| this.toggle_startup(),
                    ),
                ))
                .child(net_card),
        );

        // ---------- 音量正規化 ----------
        let target_pct = (self.settings.normalize_target * 100.0).round() as u32;
        page = page.child(fluent::group_header(t, "音量正規化")).child(
            fluent::group().child(
                fluent::card_shell(t)
                    .child(fluent::row_inner(
                        t,
                        Some(fluent::icon(Glyph::Equalizer, t.text)),
                        "自動正規化",
                        Some(
                            "每秒依峰值微調已開啟正規化的程式音量，讓各程式響度趨近一致。"
                                .to_string(),
                        ),
                        self.switch(
                            t,
                            cx,
                            "normalize-toggle".into(),
                            Some(self.settings.normalize_enabled),
                            |this| this.toggle_normalize_enabled(),
                        ),
                    ))
                    .child(fluent::sub_row(
                        t,
                        "目標峰值",
                        None,
                        self.stepper(
                            t,
                            cx,
                            "normalize-target".into(),
                            format!("{target_pct}%"),
                            44.0,
                            |this, d| this.adjust_normalize_target(d),
                        ),
                    ))
                    .child(fluent::sub_row(
                        t,
                        "一鍵正規化",
                        Some("把所有程式的音量設成跟主音量一樣。".to_string()),
                        self.button(
                            t,
                            cx,
                            "normalize-now".into(),
                            "立即套用",
                            ButtonKind::Standard,
                            |this| this.normalize_all_now(),
                        ),
                    )),
            ),
        );

        // ---------- 程式音量 ----------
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
        let mut process_group = fluent::group();
        if names.is_empty() {
            process_group = process_group.child(fluent::card_row(
                t,
                Some(Glyph::Info),
                "還沒有程式設定",
                Some("調整過音量的程式會出現在這裡。".to_string()),
                div(),
            ));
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
            let mut desc = format!("預設音量 {default_vol} · 步進 {step}%");
            if muted {
                desc.push_str(" · 靜音");
            }
            if norm {
                desc.push_str(" · 正規化");
            }
            let key = format!("proc:{name}");
            let mut card = fluent::card_shell(t).child(self.expander_header(
                t,
                cx,
                key.clone(),
                Some(fluent::app_badge(name)),
                name.clone(),
                Some(desc),
                None,
            ));
            if self.expanded.contains(&key) {
                let n1 = name.clone();
                let n2 = name.clone();
                let n3 = name.clone();
                card = card
                    .child(fluent::sub_row(
                        t,
                        "調整步進",
                        Some("面板滾輪、快捷鍵每次調多少。".to_string()),
                        self.stepper(
                            t,
                            cx,
                            format!("proc-{name}-step"),
                            format!("{step}%"),
                            44.0,
                            move |this, d| this.cycle_process_step(n1.clone(), d),
                        ),
                    ))
                    .child(fluent::sub_row(
                        t,
                        "靜音",
                        Some("這個程式出現時自動靜音。".to_string()),
                        self.switch(
                            t,
                            cx,
                            format!("proc-{name}-mute"),
                            Some(muted),
                            move |this| this.toggle_process_muted_setting(n2.clone()),
                        ),
                    ))
                    .child(fluent::sub_row(
                        t,
                        "參與自動正規化",
                        None,
                        self.switch(
                            t,
                            cx,
                            format!("proc-{name}-norm"),
                            Some(norm),
                            move |this| this.toggle_process_normalize(n3.clone()),
                        ),
                    ));
            }
            process_group = process_group.child(card);
        }
        page = page
            .child(fluent::group_header(t, "程式音量"))
            .child(process_group);

        // ---------- 螢幕亮度 ----------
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
        let mut monitor_group = fluent::group();
        for (id, name) in &monitors {
            let min = settings::monitor_min(&self.settings, id);
            let max = settings::monitor_max(&self.settings, id);
            let step = settings::monitor_step(&self.settings, id);
            let key = format!("mon:{id}");
            let mut card = fluent::card_shell(t).child(self.expander_header(
                t,
                cx,
                key.clone(),
                Some(fluent::icon(Glyph::Monitor, t.text)),
                name.clone(),
                Some(format!("亮度範圍 {min}%～{max}% · 步進 {step}%")),
                None,
            ));
            if self.expanded.contains(&key) {
                let i1 = id.clone();
                let i2 = id.clone();
                let i3 = id.clone();
                card = card
                    .child(fluent::sub_row(
                        t,
                        "最低亮度",
                        None,
                        self.stepper(
                            t,
                            cx,
                            format!("mon-{id}-min"),
                            format!("{min}%"),
                            44.0,
                            move |this, d| this.adjust_monitor_min(i1.clone(), d),
                        ),
                    ))
                    .child(fluent::sub_row(
                        t,
                        "最高亮度",
                        None,
                        self.stepper(
                            t,
                            cx,
                            format!("mon-{id}-max"),
                            format!("{max}%"),
                            44.0,
                            move |this, d| this.adjust_monitor_max(i2.clone(), d),
                        ),
                    ))
                    .child(fluent::sub_row(
                        t,
                        "調整步進",
                        Some("面板滾輪、快捷鍵每次調多少。".to_string()),
                        self.stepper(
                            t,
                            cx,
                            format!("mon-{id}-step"),
                            format!("{step}%"),
                            44.0,
                            move |this, d| this.cycle_monitor_step(i3.clone(), d),
                        ),
                    ));
            }
            monitor_group = monitor_group.child(card);
        }
        if monitors.is_empty() {
            monitor_group = monitor_group.child(fluent::card_row(
                t,
                Some(Glyph::Info),
                "找不到螢幕",
                None,
                div(),
            ));
        }
        page = page
            .child(fluent::group_header(t, "螢幕亮度"))
            .child(monitor_group);

        // ---------- 亮度排程 ----------
        let mut schedule_group = fluent::group().child(fluent::card_row(
            t,
            Some(Glyph::Clock),
            "依時段自動調整亮度",
            Some(
                "進入時段時套用一次；時段內手動調整不會被覆寫。開始晚於結束代表跨夜時段。"
                    .to_string(),
            ),
            self.switch(
                t,
                cx,
                "schedule-toggle".into(),
                Some(self.settings.schedule_enabled),
                |this| this.toggle_schedule_enabled(),
            ),
        ));
        for entry in self.settings.brightness_schedule.clone() {
            schedule_group = schedule_group.child(self.render_schedule_entry(t, cx, &entry));
        }
        schedule_group = schedule_group.child(fluent::card_row(
            t,
            Some(Glyph::Add),
            "新增排程",
            Some("預設 22:00～07:00，亮度 30%，套用到全部螢幕。".to_string()),
            self.button(
                t,
                cx,
                "schedule-add".into(),
                "新增",
                ButtonKind::Standard,
                |this| this.add_schedule_entry(),
            ),
        ));
        page.child(fluent::group_header(t, "亮度排程"))
            .child(schedule_group)
            .child(fluent::caption(
                t,
                "細部設定會立即儲存到 settings.json；新出現的程式工作階段會自動套用預設音量與靜音。",
            ))
    }

    fn render_schedule_entry(
        &self,
        t: Theme,
        cx: &mut Context<Self>,
        entry: &ScheduleEntry,
    ) -> Div {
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
        let key = format!("sched:{id}");
        let mut card = fluent::card_shell(t).child(self.expander_header(
            t,
            cx,
            key.clone(),
            Some(fluent::icon(Glyph::Brightness, t.text)),
            format!("{start_hour:02}:{start_minute:02} – {end_hour:02}:{end_minute:02}"),
            Some(format!("亮度 {}% · {monitor_label}", entry.brightness)),
            None,
        ));
        if !self.expanded.contains(&key) {
            return card;
        }
        // 時間：時、分各一個微調。
        let time_pair =
            |this: &Self, cx: &mut Context<Self>, prefix: &'static str, hour: u32, minute: u32| {
                let hour_field = format!("{prefix}-hour");
                let minute_field = format!("{prefix}-minute");
                let id_h = id.clone();
                let id_m = id.clone();
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(8.))
                    .child(this.stepper(
                        t,
                        cx,
                        format!("sched-{id}-{prefix}-h"),
                        format!("{hour:02}"),
                        24.0,
                        move |this, d| this.adjust_schedule_time(id_h.clone(), &hour_field, d),
                    ))
                    .child(div().text_color(t.text_secondary).child(":"))
                    .child(this.stepper(
                        t,
                        cx,
                        format!("sched-{id}-{prefix}-m"),
                        format!("{minute:02}"),
                        24.0,
                        move |this, d| this.adjust_schedule_time(id_m.clone(), &minute_field, d),
                    ))
            };
        let start = time_pair(self, cx, "start", start_hour, start_minute);
        let end = time_pair(self, cx, "end", end_hour, end_minute);
        let id_bri = id.clone();
        let id_mon = id.clone();
        let id_del = id.clone();
        card = card
            .child(fluent::sub_row(t, "開始時間", None, start))
            .child(fluent::sub_row(t, "結束時間", None, end))
            .child(fluent::sub_row(
                t,
                "亮度",
                None,
                self.stepper(
                    t,
                    cx,
                    format!("sched-{id}-bri"),
                    format!("{}%", entry.brightness),
                    44.0,
                    move |this, d| this.adjust_schedule_brightness(id_bri.clone(), d),
                ),
            ))
            .child(fluent::sub_row(
                t,
                "套用到",
                Some("點一下換下一台螢幕。".to_string()),
                self.button(
                    t,
                    cx,
                    format!("sched-{id}-monitor"),
                    monitor_label,
                    ButtonKind::Standard,
                    move |this| this.cycle_schedule_monitor(id_mon.clone()),
                ),
            ))
            .child(fluent::sub_row(
                t,
                "刪除這個排程",
                None,
                self.button(
                    t,
                    cx,
                    format!("sched-{id}-delete"),
                    "刪除",
                    ButtonKind::Standard,
                    move |this| this.delete_schedule_entry(id_del.clone()),
                ),
            ));
        card
    }

    // ---------- 最佳化 ----------

    fn customize_items(category: &str, section: &str) -> Vec<&'static optimize::CustomizeItem> {
        optimize::CUSTOMIZE_ITEMS
            .iter()
            .filter(|item| item.category == category && item.section == section)
            .collect()
    }

    fn batch_items(batch: u8, category: &str) -> Vec<&'static optimize::OptimizeItem> {
        optimize::OPTIMIZE_ITEMS
            .iter()
            .filter(|item| item.batch == batch && item.category == category)
            .collect()
    }

    /// 最佳化首頁：說明、還原全部，以及各子頁面的入口卡片。
    fn render_optimize_page(&self, t: Theme, cx: &mut Context<Self>) -> Div {
        if let Some(index) = self.opt_page
            && let Some(group) = OPT_GROUPS.get(index)
        {
            return self.render_optimize_group(t, cx, group);
        }
        let mut page = div().flex().flex_col().child(fluent::info_bar(
            t,
            Glyph::Info,
            "套用前會先備份",
            "一次性套用，沒開就不執行。第一次套用前會把舊值備份到 revert.json，可隨時一鍵還原。\
             標「需管理員」的項目會彈 UAC 提權；部分設定需重開機、重新登入或重開檔案總管才生效。",
        ));
        page = page
            .child(fluent::group_header(t, "還原"))
            .child(fluent::group().child(fluent::card_row(
                t,
                Some(Glyph::History),
                "還原全部",
                Some("把改過的項目還原到第一次套用前的舊值。".to_string()),
                self.button(
                    t,
                    cx,
                    "optimize-revert-all".into(),
                    "還原全部",
                    ButtonKind::Standard,
                    |this| this.revert_all_customize(),
                ),
            )));
        let mut customize = fluent::group();
        let mut batches = fluent::group();
        for (index, group) in OPT_GROUPS.iter().enumerate() {
            let (count, desc) = match &group.kind {
                OptGroupKind::Customize { category, sections } => {
                    let count: usize = sections
                        .iter()
                        .map(|s| Self::customize_items(category, s).len())
                        .sum();
                    (count, sections.join("、"))
                }
                OptGroupKind::Batch(batch) => {
                    let names: Vec<&str> = OPT_CATEGORIES
                        .iter()
                        .filter(|(c, _)| !Self::batch_items(*batch, c).is_empty())
                        .map(|(_, name)| *name)
                        .collect();
                    let count = optimize::OPTIMIZE_ITEMS
                        .iter()
                        .filter(|item| item.batch == *batch)
                        .count();
                    (count, names.join("、"))
                }
            };
            let card = fluent::nav_card(
                t,
                group.glyph,
                group.title,
                Some(desc),
                div()
                    .text_sm()
                    .text_color(t.text_secondary)
                    .child(format!("{count} 項")),
            )
            .id(format!("opt-group-{index}"))
            .on_click(cx.listener(move |this, _, _, cx| {
                this.opt_page = Some(index);
                cx.notify();
            }));
            match group.kind {
                OptGroupKind::Customize { .. } => customize = customize.child(card),
                OptGroupKind::Batch(_) => batches = batches.child(card),
            }
        }
        page.child(fluent::group_header(t, "自訂"))
            .child(customize)
            .child(fluent::group_header(t, "最佳化"))
            .child(batches)
    }

    /// 最佳化子頁面：依小節（自訂）或原分類（最佳化）分組列出項目。
    fn render_optimize_group(&self, t: Theme, cx: &mut Context<Self>, group: &OptGroup) -> Div {
        let mut page = div().flex().flex_col();
        match &group.kind {
            OptGroupKind::Customize { category, sections } => {
                for section in *sections {
                    let items = Self::customize_items(category, section);
                    if items.is_empty() {
                        continue;
                    }
                    let mut list = fluent::group();
                    for item in items {
                        list = list.child(self.render_customize_card(t, cx, item));
                    }
                    page = page.child(fluent::group_header(t, *section)).child(list);
                }
            }
            OptGroupKind::Batch(batch) => {
                for (category, category_name) in OPT_CATEGORIES {
                    let items = Self::batch_items(*batch, category);
                    if items.is_empty() {
                        continue;
                    }
                    let mut list = fluent::group();
                    for item in items {
                        list = list.child(self.render_optimize_card(t, cx, item));
                    }
                    page = page
                        .child(fluent::group_header(t, category_name))
                        .child(list);
                }
            }
        }
        page
    }

    /// 項目名稱＋小標籤（風險、需管理員、需重開機）。
    fn item_title(t: Theme, name: &str, tags: Vec<(String, gpui::Rgba)>) -> Div {
        let mut title = div()
            .flex()
            .flex_row()
            .flex_wrap()
            .items_center()
            .gap(px(6.))
            .child(div().text_sm().text_color(t.text).child(name.to_string()));
        for (tag, color) in tags {
            title = title.child(
                div()
                    .px(px(6.))
                    .rounded(px(4.))
                    .border_1()
                    .border_color(t.control_border)
                    .text_xs()
                    .text_color(color)
                    .child(tag),
            );
        }
        title
    }

    fn render_optimize_card(
        &self,
        t: Theme,
        cx: &mut Context<Self>,
        item: &'static optimize::OptimizeItem,
    ) -> Div {
        let id = item.id;
        let (risk, risk_color) = match item.risk {
            optimize::Risk::Safe => ("安全", t.text_secondary),
            optimize::Risk::Moderate => ("中等", t.warning),
            optimize::Risk::Risky => ("高風險", t.critical),
        };
        let mut tags = vec![(risk.to_string(), risk_color)];
        if item.needs_elevation() {
            tags.push(("需管理員".to_string(), t.text_secondary));
        }
        let restart = item.requires_restart.as_str();
        if !restart.is_empty() {
            tags.push((restart.to_string(), t.text_secondary));
        }
        let title = Self::item_title(t, item.name, tags);
        if item.is_choice {
            let current = self.optimize_choices.get(id).copied().flatten();
            let summary = current
                .and_then(|i| item.choice_options.get(i))
                .map(|o| o.label.to_string())
                .unwrap_or_else(|| "未設定".to_string());
            let key = format!("choice:{id}");
            let mut card = fluent::card_shell(t).child(self.expander_header(
                t,
                cx,
                key.clone(),
                None,
                title,
                Some(item.desc.to_string()),
                Some(summary),
            ));
            if self.expanded.contains(&key) {
                for (index, option) in item.choice_options.iter().enumerate() {
                    card = card.child(self.radio_row(
                        t,
                        cx,
                        format!("opt-choice-{id}-{index}"),
                        option.label,
                        current == Some(index),
                        move |this| this.apply_optimize_with_elevation(id, true, Some(index)),
                    ));
                }
            }
            return card;
        }
        let armed = item.risk == optimize::Risk::Risky && self.confirm_risky.as_deref() == Some(id);
        let control = if armed {
            self.button(
                t,
                cx,
                format!("opt-toggle-{id}"),
                "確認套用？",
                ButtonKind::Danger,
                move |this| this.toggle_optimize(id),
            )
        } else {
            let state = self.optimize_toggles.get(id).copied().flatten();
            self.switch(t, cx, format!("opt-toggle-{id}"), state, move |this| {
                this.toggle_optimize(id)
            })
        };
        fluent::card_shell(t).child(fluent::row_inner(
            t,
            None,
            title,
            Some(item.desc.to_string()),
            control,
        ))
    }

    fn render_customize_card(
        &self,
        t: Theme,
        cx: &mut Context<Self>,
        item: &'static optimize::CustomizeItem,
    ) -> Div {
        let id = item.id;
        let tags = if item.needs_elevation {
            vec![("需管理員".to_string(), t.text_secondary)]
        } else {
            Vec::new()
        };
        let title = Self::item_title(t, item.name, tags);
        if item.is_toggle {
            let state = self.optimize_toggles.get(id).copied().flatten();
            return fluent::card_shell(t).child(fluent::row_inner(
                t,
                None,
                title,
                Some(item.desc.to_string()),
                self.switch(t, cx, format!("opt-toggle-{id}"), state, move |this| {
                    this.toggle_customize(id)
                }),
            ));
        }
        let options = item.active_options();
        let current = self.optimize_choices.get(id).copied().flatten();
        let summary = current
            .and_then(|i| options.get(i))
            .map(|o| o.label.to_string())
            .unwrap_or_else(|| "未設定".to_string());
        let key = format!("choice:{id}");
        let mut card = fluent::card_shell(t).child(self.expander_header(
            t,
            cx,
            key.clone(),
            None,
            title,
            Some(item.desc.to_string()),
            Some(summary),
        ));
        if self.expanded.contains(&key) {
            for (index, option) in options.iter().enumerate() {
                card = card.child(self.radio_row(
                    t,
                    cx,
                    format!("opt-choice-{id}-{index}"),
                    option.label,
                    current == Some(index),
                    move |this| this.apply_customize_with_elevation(id, true, Some(index)),
                ));
            }
        }
        card
    }

    // ---------- 裝置電量 ----------

    fn render_battery_page(&self, t: Theme, cx: &mut Context<Self>) -> Div {
        let threshold = self.settings.battery_low_threshold;
        let mut page = div()
            .flex()
            .flex_col()
            .child(fluent::group_header(t, "通知"))
            .child(fluent::group().child(fluent::card_row(
                t,
                Some(Glyph::Battery),
                "低電量提醒",
                Some(format!(
                    "每 {} 秒在背景檢查一次，電量低於門檻時跳通知（同一台只通知一次，\
                     充回門檻以上後才會再通知）。",
                    self.settings.battery_poll_secs
                )),
                self.stepper(
                    t,
                    cx,
                    "battery-threshold".into(),
                    format!("{threshold}%"),
                    44.0,
                    |this, d| this.adjust_battery_threshold(d),
                ),
            )));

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

        page = page.child(fluent::group_header(
            t,
            format!("裝置（{} 台）", visible.len()),
        ));
        if self.battery_devices.is_empty() {
            page = page.child(fluent::group().child(fluent::card_row(
                t,
                Some(Glyph::Info),
                "目前讀不到任何裝置電量",
                Some(
                    "藍牙裝置要先配對並連線；部分品牌滑鼠／鍵盤走廠商專屬協定，通用路徑讀不到。"
                        .to_string(),
                ),
                div(),
            )));
        } else {
            let mut list = fluent::group();
            for device in &visible {
                list = list.child(self.render_battery_card(t, cx, device, false));
            }
            page = page.child(list);
            if !hidden.is_empty() {
                let mut list = fluent::group();
                for device in &hidden {
                    list = list.child(self.render_battery_card(t, cx, device, true));
                }
                page = page
                    .child(fluent::group_header(
                        t,
                        format!("已隱藏（{} 台）", hidden.len()),
                    ))
                    .child(list);
            }
        }
        page.child(fluent::caption(
            t,
            "來源：藍牙裝置屬性、XInput、HID 通用路徑。Xbox 手把只有粗略等級，百分比是約略值。",
        ))
    }

    fn render_battery_card(
        &self,
        t: Theme,
        cx: &mut Context<Self>,
        device: &BatteryDevice,
        hidden: bool,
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
        let glyph = match device.kind {
            BatteryKind::Mouse => Glyph::Mouse,
            BatteryKind::Keyboard => Glyph::Keyboard,
            BatteryKind::Headset => Glyph::Headphone,
            BatteryKind::Controller => Glyph::Controller,
            BatteryKind::Other => Glyph::Device,
        };
        let desc = format!(
            "{} · {}{}",
            device.kind.label(),
            device.source,
            if device.connected {
                ""
            } else {
                " · 未連線"
            }
        );
        let key = device.key.clone();
        let control = div()
            .flex()
            .flex_row()
            .items_center()
            .gap(px(16.))
            .child(
                div()
                    .text_base()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(if low { t.critical } else { t.text })
                    .child(percent_text),
            )
            .child(self.button(
                t,
                cx,
                format!("battery-hide-{}", device.key),
                if hidden { "顯示" } else { "隱藏" },
                ButtonKind::Standard,
                move |this| this.toggle_battery_hidden(&key),
            ));
        let card = fluent::card_row(t, Some(glyph), device.name.clone(), Some(desc), control);
        if hidden { card.opacity(0.7) } else { card }
    }

    // ---------- 工具 ----------

    fn render_tools_page(&self, t: Theme, cx: &mut Context<Self>) -> Div {
        let mut page = div().flex().flex_col();

        // 系統還原點
        page = page.child(fluent::group_header(t, "系統保護")).child(
            fluent::group().child(fluent::card_row(
                t,
                Some(Glyph::History),
                "系統還原點",
                Some(
                    "套用最佳化或修復前先建立一個還原點，出問題可還原（需管理員、系統保護需開啟）。"
                        .to_string(),
                ),
                self.button(
                    t,
                    cx,
                    "tool-restore-point".into(),
                    "建立還原點",
                    ButtonKind::Standard,
                    |this| {
                        this.run_tool_ui("create-restore-point", &[], false, "建立系統還原點")
                    },
                ),
            )),
        );

        // DNS 切換（可展開）
        let dns_key = "dns".to_string();
        let mut dns_card = fluent::card_shell(t).child(self.expander_header(
            t,
            cx,
            dns_key.clone(),
            Some(fluent::icon(Glyph::Globe, t.text)),
            "DNS 伺服器",
            Some(self.dns_display.clone()),
            None,
        ));
        if self.expanded.contains(&dns_key) {
            for preset in tools::DNS_PRESETS {
                let preset_id = preset.id;
                dns_card = dns_card.child(fluent::sub_row(
                    t,
                    preset.name,
                    Some(format!("{} · {}", preset.primary, preset.secondary)),
                    self.button(
                        t,
                        cx,
                        format!("tool-dns-{preset_id}"),
                        "套用",
                        ButtonKind::Standard,
                        move |this| this.run_tool_ui("set-dns", &[preset_id], false, "DNS 切換"),
                    ),
                ));
            }
            dns_card = dns_card.child(fluent::sub_row(
                t,
                "自動取得（DHCP）",
                Some("交給路由器或網路自動指定。".to_string()),
                self.button(
                    t,
                    cx,
                    "tool-dns-dhcp".into(),
                    "套用",
                    ButtonKind::Standard,
                    |this| this.run_tool_ui("set-dns", &["dhcp"], false, "DNS 切換"),
                ),
            ));
        }
        page = page
            .child(fluent::group_header(t, "網路"))
            .child(fluent::group().child(dns_card));

        // Windows 選用功能
        let mut features = fluent::group();
        if self.feature_loading && self.feature_states.is_none() {
            features = features.child(fluent::card_row(
                t,
                Some(Glyph::Info),
                "正在查詢狀態（DISM）…",
                None,
                div(),
            ));
        }
        for feature in tools::WINDOWS_FEATURES {
            let state = self
                .feature_states
                .as_ref()
                .and_then(|states| states.get(feature.id).copied());
            let enable = state != Some(true);
            let feature_id = feature.id;
            let feature_name = feature.name;
            features = features.child(fluent::card_row(
                t,
                Some(Glyph::Apps),
                feature.name,
                Some(feature.desc.to_string()),
                self.switch(
                    t,
                    cx,
                    format!("tool-feature-{feature_id}"),
                    state,
                    move |this| {
                        this.run_tool_ui(
                            "set-feature",
                            &[feature_id, if enable { "on" } else { "off" }],
                            false,
                            feature_name,
                        )
                    },
                ),
            ));
        }
        page = page
            .child(fluent::group_header(t, "Windows 選用功能"))
            .child(features);

        // 修復工具
        let mut repairs = fluent::group();
        for tool in tools::REPAIR_TOOLS {
            let tool_id = tool.id;
            let tool_name = tool.name;
            let destructive = tool.destructive;
            let armed = self
                .confirm_tool
                .as_deref()
                .map(|key| key.starts_with(tool_id))
                .unwrap_or(false);
            repairs = repairs.child(fluent::card_row(
                t,
                Some(Glyph::Repair),
                tool.name,
                Some(tool.desc.to_string()),
                self.button(
                    t,
                    cx,
                    format!("tool-repair-{tool_id}"),
                    if armed { "確認執行？" } else { "執行" },
                    if armed {
                        ButtonKind::Danger
                    } else {
                        ButtonKind::Standard
                    },
                    move |this| this.run_tool_ui(tool_id, &[], destructive, tool_name),
                ),
            ));
        }
        page = page.child(fluent::group_header(t, "修復")).child(repairs);

        // OneDrive 移除
        let onedrive_armed = self
            .confirm_tool
            .as_deref()
            .map(|key| key.starts_with("remove-onedrive"))
            .unwrap_or(false);
        page.child(fluent::group_header(t, "OneDrive")).child(
            fluent::group().child(fluent::card_row(
                t,
                Some(Glyph::Cloud),
                "移除 OneDrive",
                Some(
                    "用官方解除安裝程式移除。檔案還在使用者資料夾的 OneDrive 目錄裡；\
                     要裝回來可執行 winget install Microsoft.OneDrive。"
                        .to_string(),
                ),
                self.button(
                    t,
                    cx,
                    "tool-remove-onedrive".into(),
                    if onedrive_armed {
                        "確認移除？"
                    } else {
                        "移除"
                    },
                    if onedrive_armed {
                        ButtonKind::Danger
                    } else {
                        ButtonKind::Standard
                    },
                    |this| this.run_tool_ui("remove-onedrive", &[], true, "OneDrive 移除"),
                ),
            )),
        )
    }
}

impl Render for WinRestApp {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = Theme::app();
        let content = match self.tab {
            Tab::Volume => self.render_volume_page(t, cx),
            Tab::Display => self.render_display_page(t, cx),
            Tab::Settings => self.render_settings_page(t, cx),
            Tab::Optimize => self.render_optimize_page(t, cx),
            Tab::Battery => self.render_battery_page(t, cx),
            Tab::Tools => self.render_tools_page(t, cx),
        };
        // 每個頁面（含最佳化子頁面）各自一個捲動位置。
        let scroll_id = format!("page-{:?}-{:?}", self.tab, self.opt_page);
        let mut main = div()
            .flex()
            .flex_col()
            .flex_1()
            .min_w_0()
            .h_full()
            .child(self.render_page_header(t, cx))
            .child(
                div()
                    .id(scroll_id)
                    .flex_1()
                    .overflow_y_scroll()
                    .px(px(40.))
                    .pb(px(28.))
                    .child(content),
            );
        if !self.status.is_empty() {
            main = main.child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(8.))
                    .px(px(40.))
                    .py(px(10.))
                    .border_t_1()
                    .border_color(t.card_border)
                    .child(fluent::small_icon(Glyph::Info, t.text_secondary))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_xs()
                            .text_color(t.text_secondary)
                            .child(self.status.clone()),
                    ),
            );
        }
        div()
            .flex()
            .flex_row()
            .size_full()
            .bg(t.window)
            .text_color(t.text)
            .id("root")
            .on_mouse_move(cx.listener(|this, event: &MouseMoveEvent, _window, cx| {
                if let Some(target) = this.drag
                    && let Some(fraction) =
                        fraction_in(&this.slider_bounds, target, event.position.x)
                {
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
            .child(self.render_nav(t, cx))
            .child(main)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::{point, size};

    #[test]
    fn slider_fraction_follows_track_bounds() {
        let bounds = Bounds::new(point(px(500.), px(80.)), size(px(200.), px(32.)));
        assert_eq!(fraction_in_bounds(bounds, px(500.)), Some(0.0));
        assert_eq!(fraction_in_bounds(bounds, px(600.)), Some(0.5));
        assert_eq!(fraction_in_bounds(bounds, px(700.)), Some(1.0));
        // 拖出軌道外：夾在 0～1。
        assert_eq!(fraction_in_bounds(bounds, px(100.)), Some(0.0));
        assert_eq!(fraction_in_bounds(bounds, px(900.)), Some(1.0));
        let empty = Bounds::new(point(px(0.), px(0.)), size(px(0.), px(0.)));
        assert_eq!(fraction_in_bounds(empty, px(10.)), None);
    }

    #[test]
    fn slider_fraction_needs_painted_bounds() {
        let map: SliderBounds = Rc::new(RefCell::new(HashMap::new()));
        let target = DragTarget {
            kind: DragKind::Session,
            index: 2,
        };
        assert_eq!(fraction_in(&map, target, px(50.)), None);
        map.borrow_mut().insert(
            target,
            Bounds::new(point(px(0.), px(0.)), size(px(100.), px(32.))),
        );
        assert_eq!(fraction_in(&map, target, px(25.)), Some(0.25));
    }

    #[test]
    fn nav_titles_and_opt_groups_are_complete() {
        assert_eq!(tab_title(Tab::Optimize), "最佳化");
        assert_eq!(tab_title(Tab::Tools), "工具");
        // 每個自訂項目與最佳化項目都要出現在某個子頁面裡，不能因為改版面而漏掉。
        for item in optimize::CUSTOMIZE_ITEMS {
            let found = OPT_GROUPS.iter().any(|g| match &g.kind {
                OptGroupKind::Customize { category, sections } => {
                    *category == item.category && sections.contains(&item.section)
                }
                OptGroupKind::Batch(_) => false,
            });
            assert!(found, "自訂項目 {} 沒有出現在任何子頁面", item.id);
        }
        for item in optimize::OPTIMIZE_ITEMS {
            let found = OPT_GROUPS
                .iter()
                .any(|g| matches!(g.kind, OptGroupKind::Batch(b) if b == item.batch))
                && OPT_CATEGORIES.iter().any(|(c, _)| *c == item.category);
            assert!(found, "最佳化項目 {} 沒有出現在任何子頁面", item.id);
        }
    }

    #[test]
    fn step_cycles_within_range() {
        assert_eq!(cycle_step(5, 1), 10);
        assert_eq!(cycle_step(25, 1), 25);
        assert_eq!(cycle_step(1, -1), 1);
    }
}
