//! 各軟體的網路流量與限制：每個程式的上傳／下載速度、最大速度、斷網。
//!
//! 參考 Throttle（MIT，<https://github.com/FrancescoCoding/Throttle>）：用 WinDivert 在
//! 網路層攔封包，對應到程式後依規則放行、延後或丟掉。引擎是照它的做法重寫的，
//! 授權聲明見 `THIRD_PARTY_NOTICES.md`。
//!
//! Throttle 整個程式都要用系統管理員執行；我們的主程式維持一般權限，另外用 UAC 啟動
//! 一個沒有視窗的 helper（同一個 exe 加 `--netctl`）來做這件事：
//!
//! ```text
//! 主程式（面板、設定檔） ──具名管道──▶ helper（系統管理員） ──▶ WinDivert 驅動
//! ```
//!
//! - 使用者在面板按「開始」才會跳 UAC、下載驅動；不按就跟以前一樣，只列出連線中的程式。
//! - 限制存在 `settings.json`，但只有 helper 在跑的時候有效。主程式結束或當掉、
//!   helper 結束或當掉，限制都會自動解除，不會有人被留在沒有網路的狀態。
//!
//! 模組：`packet` 解析標頭、`shaper` 限速、`core` 歸屬與判斷（這三個是純邏輯）、
//! `helper` 協定與 helper 進入點、`driver` 驅動檔、`windivert`／`engine`／`sockets`／
//! `pipe`／`http` 是 Windows 實作。

#[cfg(windows)]
mod engine;
#[cfg(windows)]
mod http;
#[cfg(windows)]
mod pipe;
#[cfg(windows)]
mod sockets;
#[cfg(windows)]
mod windivert;

// 非 Windows 平台這些只有單元測試會用到。
#[cfg_attr(not(windows), allow(dead_code))]
mod core;
#[cfg_attr(not(windows), allow(dead_code))]
mod driver;
#[cfg_attr(not(windows), allow(dead_code))]
mod helper;
#[cfg_attr(not(windows), allow(dead_code))]
mod packet;
#[cfg_attr(not(windows), allow(dead_code))]
mod shaper;

use std::collections::BTreeMap;
use std::sync::{Mutex, MutexGuard, mpsc};

use serde::{Deserialize, Serialize};

/// 對應不到程式的流量。
pub const UNKNOWN: &str = "<unknown>";
/// Windows 核心自己的連線（檔案分享、VPN…）。
pub const SYSTEM: &str = "system";

/// 一個程式的限制。速度是位元組／秒，None 是不限。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Rule {
    /// 執行檔路徑（原本的大小寫，顯示用；比對用的是小寫的 key）。
    #[serde(default)]
    pub path: String,
    #[serde(default)]
    pub down: Option<u64>,
    #[serde(default)]
    pub up: Option<u64>,
    #[serde(default)]
    pub blocked: bool,
}

impl Rule {
    pub fn is_active(&self) -> bool {
        self.blocked || self.down.is_some() || self.up.is_some()
    }
}

/// 所有限制；key 是小寫的執行檔路徑。
pub type Rules = BTreeMap<String, Rule>;

/// 一個程式目前的流量。
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Program {
    pub key: String,
    pub path: String,
    /// 位元組／秒。
    pub down: f64,
    pub up: f64,
    /// 開始監看後的累計。
    pub down_total: u64,
    pub up_total: u64,
    pub connections: usize,
}

/// 可不可以限速：對應不到程式的流量是一堆不同來源混在一起，限了沒有意義。
pub fn can_limit(key: &str) -> bool {
    !key.is_empty() && key != UNKNOWN
}

/// 可不可以斷網：Windows 核心與 svchost（DNS、DHCP、時間同步…）斷了，
/// 其他程式也會跟著不能上網，所以只給限速。
pub fn can_block(key: &str) -> bool {
    can_limit(key) && key != SYSTEM && !is_service_host(key)
}

/// Windows 的服務主程式；很多系統功能共用同一個執行檔。
pub fn is_service_host(key: &str) -> bool {
    key.to_lowercase()
        .ends_with(r"\windows\system32\svchost.exe")
}

/// 限速的下限（1 KB/s）：再低連線會直接逾時，等於斷網，那應該用斷網。
fn clamp_limit(limit: u64) -> u64 {
    limit.max(1024)
}

/// 從路徑取出顯示用的名稱（去掉資料夾與 `.exe`）。
pub fn display_name(path: &str) -> String {
    match path {
        UNKNOWN => return "無法辨識的流量".to_string(),
        SYSTEM => return "Windows 系統".to_string(),
        _ => {}
    }
    let file = path.rsplit(['\\', '/']).next().unwrap_or(path);
    let name = match file
        .len()
        .checked_sub(4)
        .and_then(|at| file.split_at_checked(at))
    {
        Some((stem, ext)) if ext.eq_ignore_ascii_case(".exe") && !stem.is_empty() => stem,
        _ => file,
    };
    if is_service_host(path) {
        format!("{name}（Windows 服務）")
    } else {
        name.to_string()
    }
}

// ---------- 主程式這一端 ----------

/// 監看與控制目前的狀態。
#[derive(Debug, Clone, Default, PartialEq)]
pub enum Phase {
    /// 沒有啟動（預設）。
    #[default]
    Off,
    /// 啟動中：正在做什麼。
    Starting(&'static str),
    /// 運作中，限制有效。
    On,
    /// 啟動失敗或中途停掉：原因。
    Failed(String),
}

#[derive(Debug, Clone, Default)]
pub struct State {
    pub phase: Phase,
    /// 運作中時的各程式流量。
    pub programs: Vec<Program>,
}

enum Command {
    Rules(Rules),
    Stop,
}

struct Shared {
    state: State,
    commands: Option<mpsc::Sender<Command>>,
}

static SHARED: Mutex<Shared> = Mutex::new(Shared {
    state: State {
        phase: Phase::Off,
        programs: Vec::new(),
    },
    commands: None,
});

fn shared() -> MutexGuard<'static, Shared> {
    SHARED.lock().unwrap_or_else(|e| e.into_inner())
}

fn set_phase(phase: Phase) {
    let mut shared = shared();
    if phase != Phase::On {
        shared.state.programs.clear();
    }
    shared.state.phase = phase;
}

/// 目前狀態（只讀記憶體，可以在畫面執行緒呼叫）。
pub fn state() -> State {
    shared().state.clone()
}

/// 啟動監看與控制：需要時下載驅動、跳 UAC。已經在跑就不動。
/// `on_settled` 在成功或失敗後呼叫一次（UAC 會讓面板收起來，要重新打開讓使用者看到結果）。
pub fn start(rules: Rules, on_settled: impl FnOnce() + Send + 'static) {
    let receiver = {
        let mut shared = shared();
        if shared.commands.is_some() {
            return;
        }
        let (sender, receiver) = mpsc::channel();
        shared.commands = Some(sender);
        shared.state = State {
            phase: Phase::Starting("準備中…"),
            programs: Vec::new(),
        };
        receiver
    };
    let spawned = std::thread::Builder::new()
        .name("net-control".into())
        .spawn(move || {
            let mut on_settled = Some(on_settled);
            let result = client::run(rules, &receiver, &mut || {
                set_phase(Phase::On);
                if let Some(notify) = on_settled.take() {
                    notify();
                }
            });
            shared().commands = None;
            set_phase(match result {
                Ok(()) => Phase::Off,
                Err(reason) => Phase::Failed(reason),
            });
            if let Some(notify) = on_settled.take() {
                notify();
            }
        });
    if spawned.is_err() {
        shared().commands = None;
        set_phase(Phase::Failed("無法建立執行緒。".to_string()));
    }
}

/// 停止監看與控制；所有限制立刻解除（設定還留著，下次開始會再套用）。
pub fn stop() {
    if let Some(commands) = &shared().commands {
        let _ = commands.send(Command::Stop);
    }
}

/// 限制改了：運作中就立刻套用（沒在運作時只要存設定，下次開始才套用）。
pub fn set_rules(rules: Rules) {
    if let Some(commands) = &shared().commands {
        let _ = commands.send(Command::Rules(rules));
    }
}

/// 不用系統管理員權限就能知道的：目前有 TCP 連線的程式與連線數（沒有速度）。
/// 要查每個程序的路徑，請在背景執行緒呼叫。
pub fn connected_programs() -> Vec<Program> {
    #[cfg(windows)]
    {
        let mut programs: BTreeMap<String, Program> = BTreeMap::new();
        for row in sockets::read().unwrap_or_default() {
            if row.remote.is_none() {
                continue;
            }
            let key = row.path.to_lowercase();
            let program = programs.entry(key.clone()).or_insert_with(|| Program {
                key,
                path: row.path,
                ..Program::default()
            });
            program.connections += 1;
        }
        programs.into_values().collect()
    }
    #[cfg(not(windows))]
    {
        client::sample_programs(0.0)
            .into_iter()
            .map(|program| Program {
                down: 0.0,
                up: 0.0,
                down_total: 0,
                up_total: 0,
                ..program
            })
            .filter(|program| program.connections > 0)
            .collect()
    }
}

/// `--netctl` 的進入點。
#[cfg(windows)]
pub fn run_helper(args: &[String]) -> i32 {
    helper::run(args)
}

#[cfg(windows)]
mod client {
    use super::helper::{Reply, Request, receive, send};
    use super::{Command, Phase, Rules, driver, pipe, set_phase, shared};
    use crate::elevate;
    use std::sync::mpsc::{Receiver, RecvTimeoutError};
    use std::time::Duration;

    /// 啟動 helper 並一直跟它要流量，直到停止（Ok）或出錯（Err）。
    pub fn run(
        rules: Rules,
        commands: &Receiver<Command>,
        on_ready: &mut dyn FnMut(),
    ) -> Result<(), String> {
        let installed = driver::install_dir().is_some_and(|dir| driver::installed_in(&dir));
        let mut zip = None;
        if !installed {
            zip = driver::find_zip();
            if zip.is_none() {
                set_phase(Phase::Starting("正在下載 WinDivert 驅動…"));
                zip = Some(driver::download()?);
            }
        }
        set_phase(Phase::Starting("請在 UAC 視窗按「是」…"));
        let server = pipe::Server::create()?;
        let zip = zip.map(|path| path.to_string_lossy().into_owned());
        let mut args = vec!["--netctl", server.name.as_str()];
        args.extend(zip.as_deref());
        let helper = elevate::launch_elevated(&args)?;
        set_phase(Phase::Starting("正在啟動 WinDivert 驅動…"));
        let mut connection = server.accept(helper.pid(), || helper.is_running())?;
        let lost = |_| "控制程式意外結束，所有限制已經解除。".to_string();
        match receive(&mut connection.reader).map_err(lost)? {
            Some(Reply::Ready) => {}
            Some(Reply::Failed(reason)) => return Err(reason),
            _ => return Err("控制程式沒有正常啟動。".to_string()),
        }

        let mut pending = Some(rules);
        let mut ready = false;
        loop {
            send(&mut connection.writer, &Request::Sync(pending.take())).map_err(lost)?;
            match receive(&mut connection.reader).map_err(lost)? {
                Some(Reply::Programs(programs)) => shared().state.programs = programs,
                Some(Reply::Failed(reason)) => {
                    return Err(format!("{reason}所有限制已經解除。"));
                }
                _ => return Err("控制程式意外結束，所有限制已經解除。".to_string()),
            }
            if !ready {
                ready = true;
                on_ready();
            }
            match commands.recv_timeout(Duration::from_secs(1)) {
                Ok(Command::Stop) | Err(RecvTimeoutError::Disconnected) => return Ok(()),
                Ok(Command::Rules(rules)) => pending = Some(rules),
                Err(RecvTimeoutError::Timeout) => {}
            }
            // 拖曳滑桿時會連續送很多次，只套用最後一次。
            while let Ok(command) = commands.try_recv() {
                match command {
                    Command::Stop => return Ok(()),
                    Command::Rules(rules) => pending = Some(rules),
                }
            }
        }
    }
}

/// 非 Windows（開發預覽）：假的程式與會動的數字，限制照樣反映在速度上。
#[cfg(not(windows))]
mod client {
    use super::{Command, Program, Rules, shared};
    use std::sync::mpsc::{Receiver, RecvTimeoutError};
    use std::time::{Duration, Instant};

    pub fn sample_programs(seconds: f64) -> Vec<Program> {
        // 加起來跟 `netspeed` 的範例總速度（下載 1.2 MB/s、上傳 80 KB/s）差不多。
        const SAMPLES: [(&str, f64, f64, usize); 8] = [
            (r"C:\Program Files (x86)\Steam\steam.exe", 760.0, 9.0, 14),
            (
                r"C:\Program Files\Google\Chrome\Application\chrome.exe",
                240.0,
                14.0,
                37,
            ),
            (r"C:\Windows\System32\svchost.exe", 96.0, 2.0, 11),
            (
                r"C:\Program Files\Microsoft OneDrive\OneDrive.exe",
                3.0,
                44.0,
                6,
            ),
            (
                r"C:\Users\user\AppData\Local\Discord\Discord.exe",
                21.0,
                8.0,
                5,
            ),
            (
                r"C:\Users\user\AppData\Roaming\Spotify\Spotify.exe",
                40.0,
                1.0,
                4,
            ),
            ("system", 0.4, 0.2, 2),
            (super::UNKNOWN, 1.5, 0.3, 0),
        ];
        SAMPLES
            .iter()
            .enumerate()
            .map(|(index, &(path, down, up, connections))| {
                let wave = 1.0 + 0.12 * (seconds * 0.9 + index as f64).sin();
                Program {
                    key: path.to_lowercase(),
                    path: path.to_string(),
                    down: down * 1024.0 * wave,
                    up: up * 1024.0 * wave,
                    down_total: (down * 1024.0 * (300.0 + seconds)) as u64,
                    up_total: (up * 1024.0 * (300.0 + seconds)) as u64,
                    connections,
                }
            })
            .collect()
    }

    pub fn run(
        mut rules: Rules,
        commands: &Receiver<Command>,
        on_ready: &mut dyn FnMut(),
    ) -> Result<(), String> {
        let start = Instant::now();
        let mut ready = false;
        loop {
            let mut programs = sample_programs(start.elapsed().as_secs_f64());
            for program in &mut programs {
                if let Some(rule) = rules.get(&program.key) {
                    let cap = |value: f64, limit: Option<u64>| match limit {
                        _ if rule.blocked => 0.0,
                        Some(limit) => value.min(limit as f64),
                        None => value,
                    };
                    program.down = cap(program.down, rule.down);
                    program.up = cap(program.up, rule.up);
                }
            }
            shared().state.programs = programs;
            if !ready {
                ready = true;
                on_ready();
            }
            match commands.recv_timeout(Duration::from_secs(1)) {
                Ok(Command::Stop) | Err(RecvTimeoutError::Disconnected) => return Ok(()),
                Ok(Command::Rules(new)) => rules = new,
                Err(RecvTimeoutError::Timeout) => {}
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_are_readable() {
        assert_eq!(display_name(r"C:\Apps\Chrome.EXE"), "Chrome");
        assert_eq!(display_name("/usr/bin/curl"), "curl");
        assert_eq!(display_name(".exe"), ".exe");
        assert_eq!(display_name("軟體"), "軟體");
        assert_eq!(display_name(r"C:\下載\音樂.exe"), "音樂");
        assert_eq!(display_name(SYSTEM), "Windows 系統");
        assert_eq!(
            display_name(r"C:\Windows\System32\svchost.exe"),
            "svchost（Windows 服務）"
        );
    }

    #[test]
    fn windows_itself_cannot_be_cut_off() {
        assert!(can_block(r"c:\apps\chrome.exe"));
        assert!(!can_block(SYSTEM));
        assert!(can_limit(SYSTEM));
        assert!(!can_block(r"c:\windows\system32\svchost.exe"));
        assert!(can_limit(r"c:\windows\system32\svchost.exe"));
        // 名字一樣但不是系統那一個。
        assert!(can_block(r"c:\temp\svchost.exe"));
        assert!(!can_limit(UNKNOWN));
    }

    #[test]
    fn rules_survive_a_round_trip_and_missing_fields() {
        let rules: Rules = serde_json::from_str(r#"{"a.exe": {"down": 2048}}"#).unwrap();
        assert_eq!(rules["a.exe"].down, Some(2048));
        assert!(!rules["a.exe"].blocked);
        let text = serde_json::to_string(&rules).unwrap();
        assert_eq!(serde_json::from_str::<Rules>(&text).unwrap(), rules);
    }
}
