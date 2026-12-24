//! 各軟體流量的清單與限制：網路面板（`flyout/traffic.rs`）與設定視窗的「網路」頁
//! （`ui/network.rs`）共用同一份邏輯，兩邊看到的清單、文字與限制才會一樣。
//!
//! 流量與限制的引擎在 `netcontrol.rs`；限制存在 `settings.json` 的 `net_rules`。
//! 這裡只有狀態與文字，不管畫面長什麼樣子。

use std::cmp::Reverse;

use crate::netcontrol::{self, Phase, Program, Rule, Rules};
use crate::netspeed::{Meter, Speed, format_rate};

/// 還沒開始監看時，多久重讀一次連線清單（秒）。
const CONNECTED_INTERVAL: u32 = 3;

const KB: u64 = 1024;
const MB: u64 = 1024 * 1024;
/// 滑桿的刻度；最右邊再多一格是「不限」。
pub const LIMITS: [u64; 25] = [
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

/// 滑桿比例（0～1）對應的限制；最右邊是不限。
pub fn limit_from_fraction(fraction: f32) -> Option<u64> {
    limit_at((fraction.clamp(0.0, 1.0) * LIMITS.len() as f32).round() as usize)
}

/// 限制值在滑桿上的比例（0～1）。
pub fn limit_fraction(limit: Option<u64>) -> f32 {
    limit_index(limit) as f32 / LIMITS.len() as f32
}

pub fn limit_text(limit: Option<u64>) -> String {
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
pub fn total_text(bytes: u64) -> String {
    format_rate(bytes as f64).trim_end_matches("/s").to_string()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Limit {
    Down,
    Up,
}

impl Limit {
    pub fn of(self, rule: &Rule) -> Option<u64> {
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

/// 狀態說明與按鈕文字（運作中時沒有說明）。
pub struct Notice {
    pub text: String,
    /// 「開始」或「再試一次」；啟動中沒有按鈕。
    pub button: Option<&'static str>,
}

/// 一個畫面看到的流量狀態。每秒呼叫一次 `refresh`。
#[derive(Default)]
pub struct Traffic {
    pub phase: Phase,
    /// 目前清單（依狀態是有速度的，或只有連線數的）。
    pub programs: Vec<Program>,
    /// 引擎給的流量（運作中時）。
    measured: Vec<Program>,
    /// 還沒開始監看時讀到的連線清單；None 是還在讀。
    connected: Option<Vec<Program>>,
    reading: bool,
    ticks: u32,
    pub rules: Rules,
    meter: Meter,
    /// 整台電腦的速度。
    pub total: Option<Speed>,
}

impl Traffic {
    pub fn new(rules: Rules) -> Self {
        Self {
            rules,
            ..Self::default()
        }
    }

    /// 讀最新的流量（都在記憶體裡）。回傳 true 時，呼叫端要在背景執行緒跑
    /// `netcontrol::connected_programs()`，再把結果交給 `set_connected`。
    pub fn refresh(&mut self, list: &ListHold) -> bool {
        if let Some(speed) = self.meter.sample() {
            self.total = Some(speed);
        }
        let state = netcontrol::state();
        self.phase = state.phase;
        self.measured = state.programs;
        let mut read = false;
        if self.is_running() {
            self.ticks = 0;
        } else {
            if self.ticks.is_multiple_of(CONNECTED_INTERVAL) && !self.reading {
                self.reading = true;
                read = true;
            }
            self.ticks = self.ticks.wrapping_add(1);
        }
        self.update_list(list);
        read
    }

    pub fn set_connected(&mut self, programs: Vec<Program>, list: &ListHold) {
        self.reading = false;
        self.connected = Some(programs);
        self.update_list(list);
    }

    /// 很久沒更新之後再開始：不要把中間的流量算成一秒內的速度，連線清單也馬上重讀。
    pub fn restart(&mut self) {
        self.meter.reset();
        self.total = None;
        self.reread();
    }

    /// 下一次更新時就重讀連線清單，不等 `CONNECTED_INTERVAL`。
    pub fn reread(&mut self) {
        self.ticks = 0;
    }

    pub fn is_running(&self) -> bool {
        self.phase == Phase::On
    }

    /// 還沒讀到任何清單（跟「沒有軟體在用網路」不一樣）。
    pub fn is_loading(&self) -> bool {
        !self.is_running() && self.connected.is_none()
    }

    pub fn update_list(&mut self, hold: &ListHold) {
        let mut programs = if self.is_running() {
            self.measured.clone()
        } else {
            self.connected.clone().unwrap_or_default()
        };
        // 正在看的軟體剛好關掉連線：留在清單上，數字歸零。
        for old in &self.programs {
            if hold.pinned.contains(&old.key) && !programs.iter().any(|p| p.key == old.key) {
                programs.push(Program {
                    key: old.key.clone(),
                    path: old.path.clone(),
                    ..Program::default()
                });
            }
        }
        let mut programs = merge(programs, &self.rules);
        sort_programs(&mut programs);
        self.programs = if hold.keep_order {
            keep_order(&self.programs, programs)
        } else {
            programs
        };
    }

    pub fn program(&self, key: &str) -> Option<&Program> {
        self.programs.iter().find(|p| p.key == key)
    }

    pub fn rule(&self, key: &str) -> Rule {
        self.rules.get(key).cloned().unwrap_or_default()
    }

    /// 改一個軟體的限制並立刻套用；存設定檔由呼叫端負責（拖曳中先不存）。
    pub fn change(&mut self, key: &str, change: impl FnOnce(&mut Rule)) {
        let mut rule = self.rule(key);
        change(&mut rule);
        if let Some(program) = self.program(key) {
            rule.path = program.path.clone();
        }
        if rule.is_active() {
            self.rules.insert(key.to_string(), rule);
        } else {
            self.rules.remove(key);
        }
        netcontrol::set_rules(self.rules.clone());
    }

    pub fn set_limit(&mut self, key: &str, which: Limit, limit: Option<u64>) {
        self.change(key, |rule| match which {
            Limit::Down => rule.down = limit,
            Limit::Up => rule.up = limit,
        });
    }

    /// 滾輪調一格之後的限制。
    pub fn step_limit(&self, key: &str, which: Limit, direction: i32) -> Option<u64> {
        let index = limit_index(which.of(&self.rule(key))) as i32 + direction;
        limit_at(index.clamp(0, LIMITS.len() as i32) as usize)
    }

    // ---------- 文字 ----------

    pub fn notice(&self) -> Option<Notice> {
        let pending = self.rules.values().filter(|rule| rule.is_active()).count();
        let (text, button) = match &self.phase {
            Phase::On => return None,
            Phase::Starting(step) => (step.to_string(), None),
            Phase::Failed(reason) => (reason.clone(), Some("再試一次")),
            Phase::Off if pending > 0 => (
                format!("{pending} 個軟體的限制還沒生效。按「開始」並允許系統管理員權限後套用。"),
                Some("開始"),
            ),
            Phase::Off => (
                "看各軟體的速度、限速和斷網，需要系統管理員權限；第一次會下載 WinDivert 驅動（約 0.4 MB）。"
                    .to_string(),
                Some("開始"),
            ),
        };
        Some(Notice { text, button })
    }

    /// 清單第二行：速度、連線數或「已斷網」。
    pub fn detail(&self, program: &Program) -> String {
        if !self.is_running() {
            match program.connections {
                0 => "目前沒有連線".to_string(),
                n => format!("{n} 個連線"),
            }
        } else if self.rule(&program.key).blocked {
            "已斷網".to_string()
        } else {
            format!(
                "↓ {}　↑ {}",
                format_rate(program.down),
                format_rate(program.up)
            )
        }
    }

    /// 清單右邊的限制摘要；沒有限制時是空的。
    pub fn limits(&self, key: &str) -> Vec<String> {
        let rule = self.rule(key);
        if rule.blocked {
            // 生效中時第二行已經寫「已斷網」。
            return if self.is_running() {
                Vec::new()
            } else {
                vec!["斷網".to_string()]
            };
        }
        [("↓", rule.down), ("↑", rule.up)]
            .into_iter()
            .filter(|(_, limit)| limit.is_some())
            .map(|(arrow, limit)| {
                let text = limit_text(limit);
                let short = text.split('（').next().unwrap_or(&text);
                format!("{arrow} 限 {short}")
            })
            .collect()
    }
}

/// 更新清單時要維持不動的部分。
#[derive(Default)]
pub struct ListHold {
    /// 滑鼠在清單上：不重新排序，免得要點的那一列跑掉。
    pub keep_order: bool,
    /// 正在看的軟體（key）：就算剛好沒有連線也留著。
    pub pinned: Vec<String>,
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
        assert_eq!(limit_from_fraction(-1.0), Some(LIMITS[0]));
        assert_eq!(limit_from_fraction(1.0), None);
        for index in 0..=LIMITS.len() {
            let limit = limit_at(index);
            assert_eq!(limit_index(limit), index);
            assert_eq!(limit_from_fraction(limit_fraction(limit)), limit);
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

    #[test]
    fn an_open_program_stays_listed_when_its_connections_end() {
        let mut traffic = Traffic {
            connected: Some(vec![program("a.exe", 0.0, 0), program("b.exe", 0.0, 0)]),
            ..Traffic::default()
        };
        let hold = ListHold {
            keep_order: false,
            pinned: vec!["b.exe".to_string()],
        };
        traffic.update_list(&hold);
        traffic.set_connected(vec![program("a.exe", 0.0, 0)], &hold);
        assert_eq!(keys(&traffic.programs), ["a.exe", "b.exe"]);
        // 收起來之後就跟著消失。
        traffic.update_list(&ListHold::default());
        assert_eq!(keys(&traffic.programs), ["a.exe"]);
    }

    #[test]
    fn changing_a_limit_updates_the_summary() {
        let mut traffic = Traffic {
            programs: vec![Program {
                path: "A.exe".into(),
                ..program("a.exe", 0.0, 0)
            }],
            ..Traffic::default()
        };
        assert!(traffic.limits("a.exe").is_empty());
        traffic.set_limit("a.exe", Limit::Down, Some(MB));
        assert_eq!(traffic.limits("a.exe"), ["↓ 限 1 MB/s"]);
        assert_eq!(traffic.rules["a.exe"].path, "A.exe");
        assert_eq!(
            traffic.step_limit("a.exe", Limit::Down, 1),
            Some(3 * MB / 2)
        );
        assert_eq!(traffic.step_limit("a.exe", Limit::Up, 1), None);
        assert!(traffic.notice().unwrap().text.starts_with("1 個軟體"));
        traffic.change("a.exe", |rule| rule.blocked = true);
        assert_eq!(traffic.limits("a.exe"), ["斷網"]);
        traffic.change("a.exe", |rule| *rule = Rule::default());
        assert!(traffic.rules.is_empty());
    }
}
