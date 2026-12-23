//! 攔截引擎（只在提權的 helper 裡跑）：WinDivert ＋ `core::Core`。
//!
//! 沒有任何限制時只「複製」封包來計算流量（SNIFF），原封包完全不經過我們；
//! 有限制時才真的攔下來，決定放行、排隊或丟掉。所以只是看流量不會影響網路。
//!
//! 安全網：攔截中的 handle 只要關閉，系統網路就立刻恢復。helper 結束或當掉時
//! Windows 會關掉它；收封包的執行緒出錯時直接結束整個程序，不會留下一個
//! 「攔著封包卻沒人處理」的狀態。

use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use windows::Win32::System::Threading::{
    GetCurrentThread, SetThreadPriority, THREAD_PRIORITY_HIGHEST,
};

use super::core::{Core, Verdict};
use super::driver;
use super::helper::Engine;
use super::packet;
use super::windivert::{
    Address, Divert, ERROR_NO_DATA, EVENT_FLOW_DELETED, EVENT_SOCKET_CLOSE, EVENT_SOCKET_LISTEN,
    Library, MAX_PACKET, Mode,
};
use super::{Program, Rules, sockets};

/// 多久重讀一次系統連線表。
const TABLE_INTERVAL: Duration = Duration::from_secs(2);
/// 有封包在排隊時，多久看一次輪到誰。
const DRAIN_INTERVAL: Duration = Duration::from_millis(5);
/// 新連線的第一個封包查不到主人時，最多等驅動通知多久。
const OWNER_WAIT: Duration = Duration::from_millis(3);

struct Packet {
    data: Vec<u8>,
    address: Address,
}

struct Shared {
    core: Mutex<Core<Packet>>,
    /// 有新的連線通知。
    learned: Condvar,
    /// 有封包開始排隊。
    queued: Condvar,
    stopping: AtomicBool,
}

impl Shared {
    fn core(&self) -> MutexGuard<'_, Core<Packet>> {
        self.core.lock().unwrap_or_else(|e| e.into_inner())
    }
}

/// 一組攔截（或觀看）中的 handle 與它的執行緒。
struct Capture {
    divert: Arc<Divert>,
    /// 停止放行執行緒（`Watch` 沒有這條執行緒）。
    done: Arc<AtomicBool>,
    threads: Vec<JoinHandle<()>>,
    diverting: bool,
}

pub struct DivertEngine {
    library: Arc<Library>,
    shared: Arc<Shared>,
    capture: Option<Capture>,
    events: Vec<(Arc<Divert>, JoinHandle<()>)>,
}

/// 出了不能繼續的錯：馬上結束程序，讓 Windows 關掉 handle、網路恢復正常。
fn abort(reason: &str) -> ! {
    eprintln!("{reason}");
    std::process::exit(3);
}

impl DivertEngine {
    pub fn start(dll: &Path) -> Result<Self, String> {
        let library = Library::load(dll)?;
        let shared = Arc::new(Shared {
            core: Mutex::new(Core::new(Instant::now())),
            learned: Condvar::new(),
            queued: Condvar::new(),
            stopping: AtomicBool::new(false),
        });
        // 先開通知再讀連線表：中間新開的連線兩邊至少有一邊會看到。
        let mut engine = Self {
            library: library.clone(),
            shared: shared.clone(),
            capture: None,
            events: Vec::new(),
        };
        for mode in [Mode::Flows, Mode::Sockets] {
            let divert =
                Arc::new(Divert::open(&library, mode).map_err(driver::explain_open_error)?);
            let thread = {
                let (divert, shared) = (divert.clone(), shared.clone());
                spawn("net-events", move || follow_connections(&divert, &shared))?
            };
            engine.events.push((divert, thread));
        }
        if let Some(rows) = sockets::read() {
            shared.core().replace_table(&rows);
        }
        spawn("net-table", {
            let shared = shared.clone();
            move || {
                while !shared.stopping.load(Ordering::Relaxed) {
                    std::thread::sleep(TABLE_INTERVAL);
                    if let Some(rows) = sockets::read() {
                        shared.core().replace_table(&rows);
                    }
                }
            }
        })?;
        engine.capture = Some(engine.open_capture(false)?);
        Ok(engine)
    }

    fn open_capture(&self, diverting: bool) -> Result<Capture, String> {
        let mode = if diverting { Mode::Divert } else { Mode::Watch };
        let divert =
            Arc::new(Divert::open(&self.library, mode).map_err(driver::explain_open_error)?);
        let done = Arc::new(AtomicBool::new(false));
        let mut threads = Vec::new();
        let (handle, shared) = (divert.clone(), self.shared.clone());
        if diverting {
            threads.push(spawn("net-divert", move || {
                divert_packets(&handle, &shared)
            })?);
            let (handle, shared, done) = (divert.clone(), self.shared.clone(), done.clone());
            threads.push(spawn("net-release", move || {
                release_packets(&handle, &shared, &done)
            })?);
        } else {
            threads.push(spawn("net-watch", move || watch_packets(&handle, &shared))?);
        }
        Ok(Capture {
            divert,
            done,
            threads,
            diverting,
        })
    }

    /// 收掉目前的攔截：已經在驅動佇列裡的封包會先處理完，才關 handle。
    fn close_capture(&mut self) {
        let Some(capture) = self.capture.take() else {
            return;
        };
        capture.divert.stop_receiving();
        capture.done.store(true, Ordering::Relaxed);
        self.shared.queued.notify_all();
        for thread in capture.threads {
            let _ = thread.join();
        }
    }
}

impl Engine for DivertEngine {
    fn set_rules(&mut self, rules: Rules) -> Result<(), String> {
        let (released, wanted) = {
            let mut core = self.shared.core();
            let released = core.set_rules(rules);
            (released, core.has_active_rules())
        };
        // 被取消限速的程式：排隊中的封包馬上送出去。這時還是舊的攔截 handle。
        if let Some(capture) = &self.capture {
            for mut packet in released {
                capture.divert.send(&mut packet.data, &mut packet.address);
            }
        }
        if self.capture.as_ref().map(|c| c.diverting) != Some(wanted) {
            self.close_capture();
            self.capture = Some(self.open_capture(wanted)?);
        }
        Ok(())
    }

    fn snapshot(&mut self) -> Vec<Program> {
        self.shared.core().snapshot(Instant::now())
    }
}

impl Drop for DivertEngine {
    fn drop(&mut self) {
        self.shared.stopping.store(true, Ordering::Relaxed);
        let _ = self.set_rules(Rules::new());
        self.close_capture();
        for (divert, thread) in self.events.drain(..) {
            divert.stop_receiving();
            let _ = thread.join();
        }
    }
}

fn spawn(name: &str, run: impl FnOnce() + Send + 'static) -> Result<JoinHandle<()>, String> {
    std::thread::Builder::new()
        .name(name.into())
        .spawn(run)
        .map_err(|e| format!("無法建立執行緒：{e}"))
}

/// 跟著驅動的連線通知更新「哪個連線是哪個程式的」。
fn follow_connections(divert: &Divert, shared: &Shared) {
    let mut address = Address::EMPTY;
    loop {
        match divert.recv(&mut [], &mut address) {
            Ok(_) => {}
            Err(ERROR_NO_DATA) => return,
            // 少了通知還有連線表可以查，不用整個停掉。
            Err(_) => {
                std::thread::sleep(Duration::from_millis(50));
                if shared.stopping.load(Ordering::Relaxed) {
                    return;
                }
                continue;
            }
        }
        let connection = address.connection();
        match address.event() {
            EVENT_FLOW_DELETED => {
                shared
                    .core()
                    .closed(connection.protocol, connection.local, connection.remote)
            }
            // 監聽與關閉不影響封包的歸屬（關掉的埠下次換表就會消失）。
            EVENT_SOCKET_LISTEN | EVENT_SOCKET_CLOSE => {}
            _ => {
                // 查路徑要開程序 handle，不要在鎖裡面做。
                let Some(path) = sockets::process_path(connection.pid) else {
                    continue;
                };
                let remote = (connection.remote.port() != 0).then_some(connection.remote);
                shared
                    .core()
                    .opened(connection.protocol, connection.local, remote, &path);
                shared.learned.notify_all();
            }
        }
    }
}

/// 只看不攔：記流量。
fn watch_packets(divert: &Divert, shared: &Shared) {
    let mut buffer = vec![0u8; MAX_PACKET];
    let mut address = Address::EMPTY;
    loop {
        match divert.recv(&mut buffer, &mut address) {
            Ok(length) => {
                shared
                    .core()
                    .observe(packet::parse(&buffer[..length]), address.outbound(), length)
            }
            Err(ERROR_NO_DATA) => return,
            Err(code) => abort(&format!("讀取封包失敗（{code}）")),
        }
    }
}

/// 攔下每個封包：放行的馬上送回去，要排隊的交給 `release_packets`。
fn divert_packets(divert: &Divert, shared: &Shared) {
    unsafe {
        let _ = SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_HIGHEST);
    }
    let mut buffer = vec![0u8; MAX_PACKET];
    let mut address = Address::EMPTY;
    loop {
        let length = match divert.recv(&mut buffer, &mut address) {
            Ok(length) => length,
            Err(ERROR_NO_DATA) => return,
            Err(code) => abort(&format!("讀取封包失敗（{code}）")),
        };
        let outbound = address.outbound();
        let endpoints = packet::parse(&buffer[..length]);
        let packet = Packet {
            data: buffer[..length].to_vec(),
            address,
        };
        let mut core = shared.core();
        if let Some(endpoints) = &endpoints
            && core.worth_waiting(endpoints, outbound)
        {
            // 新連線的第一個封包可能比通知早到一點點：等一下，免得被斷網的程式漏出去。
            core = match shared.learned.wait_timeout(core, OWNER_WAIT) {
                Ok((core, _)) => core,
                Err(e) => e.into_inner().0,
            };
        }
        let verdict = core.handle(endpoints, outbound, length, packet, Instant::now());
        drop(core);
        match verdict {
            // 送不出去的（例如部分收到的 ICMP）照 WinDivert 文件說明可以忽略。
            Verdict::Send(mut packet) => {
                divert.send(&mut packet.data, &mut packet.address);
            }
            Verdict::Held => shared.queued.notify_one(),
            Verdict::Dropped => {}
        }
    }
}

/// 有封包在排隊時每 5 毫秒放出輪到的；沒有就睡著。
fn release_packets(divert: &Divert, shared: &Shared, done: &AtomicBool) {
    while !done.load(Ordering::Relaxed) {
        let released = {
            let mut core = shared.core();
            if !core.has_queued() {
                core = match shared.queued.wait_timeout(core, Duration::from_millis(500)) {
                    Ok((core, _)) => core,
                    Err(e) => e.into_inner().0,
                };
            }
            core.drain(Instant::now())
        };
        for mut packet in released {
            divert.send(&mut packet.data, &mut packet.address);
        }
        std::thread::sleep(DRAIN_INTERVAL);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::netcontrol::Rule;

    /// 用真的 WinDivert 驅動限制 Windows 內建的 curl。要系統管理員權限、網路，
    /// 並先下載官方 zip：`WINDIVERT_ZIP=C:\…\WinDivert-2.2.2-A.zip cargo test -- --ignored real_driver`。
    #[test]
    #[ignore]
    fn real_driver_limits_and_blocks_curl() {
        const CURL: &str = r"C:\Windows\System32\curl.exe";
        const MB: u64 = 1024 * 1024;
        let zip = std::env::var_os("WINDIVERT_ZIP").expect("要設 WINDIVERT_ZIP");
        let dir = driver::install_dir().unwrap();
        driver::install(Some(Path::new(&zip)), &dir).unwrap();
        let mut engine = DivertEngine::start(&dir.join(driver::DLL_NAME)).unwrap();
        // 下載幾個 MB，回傳平均速度（位元組／秒）；失敗回傳 None。
        let download = |megabytes: u64| -> Option<f64> {
            let url = format!(
                "https://speed.cloudflare.com/__down?bytes={}",
                megabytes * MB
            );
            let output = std::process::Command::new(CURL)
                .args(["-sf", "--max-time", "40", "--connect-timeout", "6"])
                .args(["-o", "NUL", "-w", "%{speed_download}", &url])
                .output()
                .unwrap();
            let speed = String::from_utf8_lossy(&output.stdout).trim().parse().ok();
            speed.filter(|_| output.status.success())
        };
        let rules = |rule: Rule| Rules::from([(CURL.to_lowercase(), rule)]);
        let key = CURL.to_lowercase();

        // 監看在另一條執行緒，高速下載結束時可能還沒算完：等一下再看。
        let counted = |engine: &mut DivertEngine| {
            std::thread::sleep(Duration::from_secs(1));
            let list = engine.snapshot();
            let total = |key: &str| {
                list.iter()
                    .find(|p| p.key == key)
                    .map_or(0, |p| p.down_total)
            };
            (total(&key), total(crate::netcontrol::UNKNOWN))
        };

        let free = download(20).expect("沒有限制時下載失敗");
        let (curl, unknown) = counted(&mut engine);
        println!(
            "不限：{:.0} KB/s，curl 記到 {} KB，無法辨識 {} KB",
            free / 1024.0,
            curl / 1024,
            unknown / 1024
        );

        engine
            .set_rules(rules(Rule {
                down: Some(MB),
                ..Rule::default()
            }))
            .unwrap();
        let limited = download(8).expect("限速時下載失敗");
        println!("限 1 MB/s：{:.0} KB/s", limited / 1024.0);
        assert!(curl >= 19 * MB, "有流量沒有算到 curl");
        assert!((0.6..1.3).contains(&(limited / MB as f64)));

        engine
            .set_rules(rules(Rule {
                blocked: true,
                ..Rule::default()
            }))
            .unwrap();
        assert_eq!(download(1), None, "斷網後還能下載");

        engine.set_rules(Rules::new()).unwrap();
        let after = download(20).expect("解除後下載失敗");
        println!("解除後：{:.0} KB/s", after / 1024.0);
        assert!(after > limited * 2.0);
        drop(engine);
        assert!(download(1).is_some(), "引擎結束後網路沒有恢復");
    }
}
