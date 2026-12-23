//! 流量控制的核心：哪個封包屬於哪個程式、要放行／排隊／丟掉、每個程式用了多少。
//!
//! 純邏輯，不碰 Windows API，封包型別是泛型，所以在 Linux 上也能測。
//! 對應方式（先查完整的五元組，查不到再用本機連接埠）參考 Throttle（MIT，
//! <https://github.com/FrancescoCoding/Throttle>）的 `backend/flows.rs`。

use std::collections::{HashMap, HashSet};
use std::net::SocketAddr;
use std::sync::Arc;
use std::time::Instant;

use super::packet::{Endpoints, TCP, UDP};
use super::shaper::{Admit, Shaper};
use super::{Program, Rules, UNKNOWN, can_block, can_limit, clamp_limit};

/// 程式的識別：小寫的執行檔路徑（或 `system`、`<unknown>`）。
pub type Owner = Arc<str>;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Direction {
    Down,
    Up,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
struct FlowKey {
    protocol: u8,
    local: SocketAddr,
    remote: SocketAddr,
}

/// （協定、是不是 IPv6、本機連接埠）。同一個埠在 v4／v6 可能是不同程式。
type PortKey = (u8, bool, u16);

fn port_key(protocol: u8, local: SocketAddr) -> PortKey {
    (protocol, local.is_ipv6(), local.port())
}

/// 系統連線表的一列；UDP 沒有遠端位址。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SocketRow {
    pub protocol: u8,
    pub local: SocketAddr,
    pub remote: Option<SocketAddr>,
    /// 執行檔完整路徑（原本的大小寫）。
    pub path: String,
}

#[derive(Debug, Default)]
struct Counter {
    path: String,
    down: u64,
    up: u64,
    down_total: u64,
    up_total: u64,
    connections: usize,
}

/// 封包的處置。
#[derive(Debug, PartialEq, Eq)]
pub enum Verdict<P> {
    Send(P),
    Held,
    Dropped,
}

pub struct Core<P> {
    rules: Rules,
    /// 驅動即時通知的連線（結束時會收到刪除通知）。
    live: HashMap<FlowKey, Owner>,
    /// 最近一次系統連線表；每次整份換掉，關掉的連線不會留下來。
    table: HashMap<FlowKey, Owner>,
    ports: HashMap<PortKey, Owner>,
    /// 上次換表之後才從即時通知學到的埠；比表新，換表時要蓋回去。
    recent_ports: HashMap<PortKey, Owner>,
    /// 已經等過一次還是查不到主人的埠，不要每個封包都再等。
    given_up: HashSet<PortKey>,
    shapers: HashMap<(Owner, Direction), Shaper<P>>,
    counters: HashMap<Owner, Counter>,
    last_snapshot: Instant,
}

impl<P> Core<P> {
    pub fn new(now: Instant) -> Self {
        Self {
            rules: Rules::new(),
            live: HashMap::new(),
            table: HashMap::new(),
            ports: HashMap::new(),
            recent_ports: HashMap::new(),
            given_up: HashSet::new(),
            shapers: HashMap::new(),
            counters: HashMap::new(),
            last_snapshot: now,
        }
    }

    /// 有沒有任何生效中的限制；沒有的話就不需要攔截封包。
    pub fn has_active_rules(&self) -> bool {
        self.rules.values().any(|rule| rule.is_active())
    }

    /// 換上新的限制。被取消限速的程式，排隊中的封包會回傳，要立刻送出去；
    /// 剛被斷網的程式，排隊中的封包直接丟掉。
    pub fn set_rules(&mut self, rules: Rules) -> Vec<P> {
        self.rules = rules
            .into_iter()
            .map(|(key, mut rule)| {
                let key = key.to_lowercase();
                rule.blocked &= can_block(&key);
                rule.down = rule.down.map(clamp_limit);
                rule.up = rule.up.map(clamp_limit);
                (key, rule)
            })
            .filter(|(key, rule)| can_limit(key) && rule.is_active())
            .collect();
        let mut released = Vec::new();
        let keys: Vec<_> = self.shapers.keys().cloned().collect();
        for key in keys {
            let rule = self.rules.get(&*key.0);
            let limit = rule.and_then(|rule| match key.1 {
                Direction::Down => rule.down,
                Direction::Up => rule.up,
            });
            match (rule, limit) {
                (Some(rule), _) if rule.blocked => {
                    self.shapers.remove(&key);
                }
                (_, Some(limit)) => {
                    if let Some(shaper) = self.shapers.get_mut(&key) {
                        shaper.set_rate(limit);
                    }
                }
                _ => {
                    if let Some(shaper) = self.shapers.remove(&key) {
                        for (bytes, packet) in shaper.into_queue() {
                            self.count(&key.0, key.1, bytes);
                            released.push(packet);
                        }
                    }
                }
            }
        }
        released
    }

    fn owner(&mut self, path: &str) -> Owner {
        let key = path.to_lowercase();
        if let Some((owner, _)) = self.counters.get_key_value(key.as_str()) {
            return owner.clone();
        }
        let owner: Owner = key.into();
        self.counters.insert(
            owner.clone(),
            Counter {
                path: path.to_string(),
                ..Counter::default()
            },
        );
        owner
    }

    /// 驅動通知：某個程式建立連線（或開始用某個埠；沒有遠端時 `remote` 是 None）。
    pub fn opened(
        &mut self,
        protocol: u8,
        local: SocketAddr,
        remote: Option<SocketAddr>,
        path: &str,
    ) {
        let owner = self.owner(path);
        if local.port() != 0 {
            let key = port_key(protocol, local);
            self.given_up.remove(&key);
            self.ports.insert(key, owner.clone());
            self.recent_ports.insert(key, owner.clone());
        }
        if let Some(remote) = remote {
            // 刪除通知萬一漏收，清單也不會無限長大；清掉後還有連線表可以查。
            if self.live.len() > 100_000 {
                self.live.clear();
            }
            self.live.insert(
                FlowKey {
                    protocol,
                    local,
                    remote,
                },
                owner,
            );
        }
    }

    /// 驅動通知：連線結束。
    pub fn closed(&mut self, protocol: u8, local: SocketAddr, remote: SocketAddr) {
        self.live.remove(&FlowKey {
            protocol,
            local,
            remote,
        });
    }

    /// 換上一份完整的系統連線表。
    pub fn replace_table(&mut self, rows: &[SocketRow]) {
        for counter in self.counters.values_mut() {
            counter.connections = 0;
        }
        self.table.clear();
        self.ports.clear();
        self.given_up.clear();
        for row in rows {
            let owner = self.owner(&row.path);
            if let Some(counter) = self.counters.get_mut(&owner) {
                counter.connections += 1;
            }
            if row.local.port() != 0 {
                self.ports
                    .insert(port_key(row.protocol, row.local), owner.clone());
            }
            if let Some(remote) = row.remote {
                self.table.insert(
                    FlowKey {
                        protocol: row.protocol,
                        local: row.local,
                        remote,
                    },
                    owner,
                );
            }
        }
        self.ports.extend(self.recent_ports.drain());
    }

    fn find(&self, endpoints: &Endpoints, outbound: bool) -> Option<Owner> {
        let (local, remote) = endpoints.local_remote(outbound);
        let key = FlowKey {
            protocol: endpoints.protocol,
            local,
            remote,
        };
        self.live
            .get(&key)
            .or_else(|| self.table.get(&key))
            // 本機連接埠：接住綁在 0.0.0.0 的 UDP（QUIC）。絕對不能拿遠端埠來查，
            // 否則所有 HTTPS 封包都會算到剛好佔用本機 443 的程式。
            .or_else(|| self.ports.get(&port_key(endpoints.protocol, local)))
            .cloned()
    }

    /// 送出的封包查不到主人、而且有限制生效中：值得等一下驅動的通知再判斷。
    /// 同一個埠只等一次。
    pub fn worth_waiting(&mut self, endpoints: &Endpoints, outbound: bool) -> bool {
        let (local, _) = endpoints.local_remote(outbound);
        outbound
            && matches!(endpoints.protocol, TCP | UDP)
            && local.port() != 0
            && self.has_active_rules()
            && self.find(endpoints, outbound).is_none()
            && self.given_up.insert(port_key(endpoints.protocol, local))
    }

    fn count(&mut self, owner: &Owner, direction: Direction, bytes: usize) {
        if let Some(counter) = self.counters.get_mut(owner) {
            match direction {
                Direction::Down => counter.down += bytes as u64,
                Direction::Up => counter.up += bytes as u64,
            }
        }
    }

    /// 只看不攔（沒有任何限制時）：記流量。
    pub fn observe(&mut self, endpoints: Option<Endpoints>, outbound: bool, bytes: usize) {
        let owner = self.owner_or_unknown(endpoints, outbound);
        self.count(&owner, direction(outbound), bytes);
    }

    fn owner_or_unknown(&mut self, endpoints: Option<Endpoints>, outbound: bool) -> Owner {
        match endpoints.and_then(|e| self.find(&e, outbound)) {
            Some(owner) => owner,
            None => self.owner(UNKNOWN),
        }
    }

    /// 決定一個被攔下的封包怎麼處理。只有真的放行的才算進流量。
    pub fn handle(
        &mut self,
        endpoints: Option<Endpoints>,
        outbound: bool,
        bytes: usize,
        packet: P,
        now: Instant,
    ) -> Verdict<P> {
        let owner = self.owner_or_unknown(endpoints, outbound);
        let direction = direction(outbound);
        let limit = match self.rules.get(&*owner) {
            Some(rule) if rule.blocked => return Verdict::Dropped,
            Some(rule) => match direction {
                Direction::Down => rule.down,
                Direction::Up => rule.up,
            },
            None => None,
        };
        let Some(limit) = limit else {
            self.count(&owner, direction, bytes);
            return Verdict::Send(packet);
        };
        let shaper = self
            .shapers
            .entry((owner.clone(), direction))
            .or_insert_with(|| Shaper::new(limit, now));
        match shaper.admit(bytes, packet, now) {
            Admit::Pass(packet) => {
                self.count(&owner, direction, bytes);
                Verdict::Send(packet)
            }
            Admit::Queued => Verdict::Held,
            Admit::Dropped => Verdict::Dropped,
        }
    }

    /// 有沒有封包在排隊（沒有的話放行執行緒可以睡著）。
    pub fn has_queued(&self) -> bool {
        self.shapers.values().any(|shaper| !shaper.is_idle())
    }

    /// 放出輪到的封包。
    pub fn drain(&mut self, now: Instant) -> Vec<P> {
        let mut released = Vec::new();
        let mut counted = Vec::new();
        for ((owner, direction), shaper) in &mut self.shapers {
            let mut total = 0;
            shaper.drain(now, |bytes, packet| {
                total += bytes;
                released.push(packet);
            });
            if total > 0 {
                counted.push((owner.clone(), *direction, total));
            }
        }
        for (owner, direction, bytes) in counted {
            self.count(&owner, direction, bytes);
        }
        released
    }

    /// 每個程式從上次呼叫到現在的平均速度與累計量；沒有連線也沒用過網路的不列。
    pub fn snapshot(&mut self, now: Instant) -> Vec<Program> {
        let seconds = now
            .saturating_duration_since(self.last_snapshot)
            .as_secs_f64()
            .max(0.001);
        self.last_snapshot = now;
        let mut programs = Vec::new();
        for (owner, counter) in &mut self.counters {
            let (down, up) = (
                std::mem::take(&mut counter.down),
                std::mem::take(&mut counter.up),
            );
            counter.down_total += down;
            counter.up_total += up;
            if counter.connections == 0 && counter.down_total + counter.up_total == 0 {
                continue;
            }
            programs.push(Program {
                key: owner.to_string(),
                path: counter.path.clone(),
                down: down as f64 / seconds,
                up: up as f64 / seconds,
                down_total: counter.down_total,
                up_total: counter.up_total,
                connections: counter.connections,
            });
        }
        programs
    }
}

fn direction(outbound: bool) -> Direction {
    if outbound {
        Direction::Up
    } else {
        Direction::Down
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::netcontrol::Rule;
    use std::time::Duration;

    const CHROME: &str = r"C:\Apps\Chrome.exe";
    const STEAM: &str = r"C:\Apps\Steam.exe";

    fn at(text: &str) -> SocketAddr {
        text.parse().unwrap()
    }

    fn out(protocol: u8, local: &str, remote: &str) -> Option<Endpoints> {
        Some(Endpoints {
            protocol,
            source: at(local),
            destination: at(remote),
        })
    }

    fn rule(down: Option<u64>, up: Option<u64>, blocked: bool) -> Rule {
        Rule {
            path: String::new(),
            down,
            up,
            blocked,
        }
    }

    fn rules(items: &[(&str, Rule)]) -> Rules {
        items
            .iter()
            .map(|(path, rule)| (path.to_lowercase(), rule.clone()))
            .collect()
    }

    fn core(now: Instant) -> Core<u32> {
        let mut core = Core::new(now);
        core.opened(TCP, at("10.0.0.2:5000"), Some(at("1.1.1.1:443")), CHROME);
        core.opened(TCP, at("10.0.0.2:6000"), Some(at("2.2.2.2:80")), STEAM);
        core
    }

    fn program<'a>(list: &'a [Program], path: &str) -> &'a Program {
        list.iter()
            .find(|p| p.key == path.to_lowercase())
            .expect("找不到程式")
    }

    #[test]
    fn blocked_program_is_dropped_both_ways_and_others_pass() {
        let now = Instant::now();
        let mut core = core(now);
        core.set_rules(rules(&[(CHROME, rule(None, None, true))]));
        let packet = out(TCP, "10.0.0.2:5000", "1.1.1.1:443");
        assert_eq!(core.handle(packet, true, 100, 1, now), Verdict::Dropped);
        let reply = out(TCP, "1.1.1.1:443", "10.0.0.2:5000");
        assert_eq!(core.handle(reply, false, 100, 2, now), Verdict::Dropped);
        let other = out(TCP, "10.0.0.2:6000", "2.2.2.2:80");
        assert_eq!(core.handle(other, true, 100, 3, now), Verdict::Send(3));
        // 丟掉的不算流量。
        let list = core.snapshot(now + Duration::from_secs(1));
        assert!(list.iter().all(|p| p.key != CHROME.to_lowercase()));
        assert_eq!(program(&list, STEAM).up_total, 100);
    }

    #[test]
    fn unlimited_direction_is_not_shaped() {
        let now = Instant::now();
        let mut core = core(now);
        core.set_rules(rules(&[(CHROME, rule(Some(10_000), None, false))]));
        let up = out(TCP, "10.0.0.2:5000", "1.1.1.1:443");
        for n in 0..100 {
            assert_eq!(core.handle(up, true, 1500, n, now), Verdict::Send(n));
        }
        let down = out(TCP, "1.1.1.1:443", "10.0.0.2:5000");
        let sent = (0..100)
            .filter(|n| matches!(core.handle(down, false, 1500, *n, now), Verdict::Send(_)))
            .count();
        assert!(sent <= 3, "{sent}");
        assert!(core.has_queued());
    }

    #[test]
    fn removing_a_limit_releases_held_packets_and_blocking_discards_them() {
        let now = Instant::now();
        for (next, expected) in [
            (rule(None, None, false), true),
            (rule(None, None, true), false),
        ] {
            let mut core = core(now);
            core.set_rules(rules(&[(CHROME, rule(Some(2_000), None, false))]));
            let down = out(TCP, "1.1.1.1:443", "10.0.0.2:5000");
            for n in 0..10 {
                core.handle(down, false, 1500, n, now);
            }
            assert!(core.has_queued());
            let released = core.set_rules(rules(&[(CHROME, next)]));
            assert_eq!(!released.is_empty(), expected);
            assert!(!core.has_queued());
        }
    }

    #[test]
    fn wildcard_udp_is_found_by_local_port_only() {
        let now = Instant::now();
        let mut core: Core<u32> = Core::new(now);
        core.replace_table(&[SocketRow {
            protocol: UDP,
            local: at("0.0.0.0:51000"),
            remote: None,
            path: CHROME.into(),
        }]);
        core.set_rules(rules(&[(CHROME, rule(None, None, true))]));
        let quic = out(UDP, "10.0.0.2:51000", "8.8.8.8:443");
        assert_eq!(core.handle(quic, true, 10, 1, now), Verdict::Dropped);
        // 遠端剛好也是 51000：不是我們的程式。
        let other = out(UDP, "10.0.0.2:1234", "8.8.8.8:51000");
        assert_eq!(core.handle(other, true, 10, 2, now), Verdict::Send(2));
        // 同一個埠的 IPv6／TCP 不算。
        let v6 = out(UDP, "[fe80::1]:51000", "[fe80::2]:443");
        assert_eq!(core.handle(v6, true, 10, 3, now), Verdict::Send(3));
        let tcp = out(TCP, "10.0.0.2:51000", "8.8.8.8:443");
        assert_eq!(core.handle(tcp, true, 10, 4, now), Verdict::Send(4));
    }

    #[test]
    fn reused_port_follows_the_new_owner() {
        let now = Instant::now();
        let mut core: Core<u32> = Core::new(now);
        let row = |path: &str| SocketRow {
            protocol: UDP,
            local: at("0.0.0.0:51000"),
            remote: None,
            path: path.into(),
        };
        core.replace_table(&[row(CHROME)]);
        core.replace_table(&[]);
        core.set_rules(rules(&[(CHROME, rule(None, None, true))]));
        let packet = out(UDP, "10.0.0.2:51000", "8.8.8.8:443");
        // Chrome 關掉後，那個埠不再算它的。
        assert_eq!(core.handle(packet, true, 10, 1, now), Verdict::Send(1));
        // 換表之後才學到的主人，下一次換表（表可能比較舊）要保留。
        core.opened(UDP, at("10.0.0.2:51000"), None, STEAM);
        core.replace_table(&[row(CHROME)]);
        assert_eq!(core.handle(packet, true, 10, 2, now), Verdict::Send(2));
        // 再下一次換表就以表為準。
        core.replace_table(&[row(CHROME)]);
        assert_eq!(core.handle(packet, true, 10, 3, now), Verdict::Dropped);
    }

    #[test]
    fn closed_connection_is_forgotten() {
        let now = Instant::now();
        let mut core = core(now);
        core.replace_table(&[]);
        core.replace_table(&[]);
        core.closed(TCP, at("10.0.0.2:5000"), at("1.1.1.1:443"));
        core.set_rules(rules(&[(CHROME, rule(None, None, true))]));
        let packet = out(TCP, "10.0.0.2:5000", "1.1.1.1:443");
        assert_eq!(core.handle(packet, true, 10, 1, now), Verdict::Send(1));
    }

    #[test]
    fn unknown_traffic_is_counted_but_never_limited() {
        let now = Instant::now();
        let mut core: Core<u32> = Core::new(now);
        core.set_rules(rules(&[(UNKNOWN, rule(Some(1), Some(1), true))]));
        assert!(!core.has_active_rules());
        assert_eq!(core.handle(None, true, 700, 1, now), Verdict::Send(1));
        core.observe(None, false, 300);
        let list = core.snapshot(now + Duration::from_secs(1));
        let unknown = program(&list, UNKNOWN);
        assert_eq!((unknown.down_total, unknown.up_total), (300, 700));
    }

    #[test]
    fn windows_services_are_never_cut_off() {
        let now = Instant::now();
        let mut core: Core<u32> = Core::new(now);
        let host = r"C:\Windows\System32\svchost.exe";
        core.opened(UDP, at("10.0.0.2:5353"), None, host);
        core.set_rules(rules(&[(host, rule(None, None, true))]));
        let dns = out(UDP, "10.0.0.2:5353", "8.8.8.8:53");
        assert_eq!(core.handle(dns, true, 60, 1, now), Verdict::Send(1));
        assert!(!core.has_active_rules());
    }

    #[test]
    fn waits_once_for_a_new_outgoing_connection() {
        let now = Instant::now();
        let mut core = core(now);
        let new = out(TCP, "10.0.0.2:7000", "3.3.3.3:443").unwrap();
        // 沒有任何限制：不用等。
        assert!(!core.worth_waiting(&new, true));
        core.set_rules(rules(&[(CHROME, rule(None, None, true))]));
        assert!(core.worth_waiting(&new, true));
        assert!(!core.worth_waiting(&new, true));
        // 已經知道主人的不用等；收到的封包也不等。
        let known = out(TCP, "10.0.0.2:5000", "1.1.1.1:443").unwrap();
        assert!(!core.worth_waiting(&known, true));
        let inbound = out(TCP, "9.9.9.9:443", "10.0.0.2:7001").unwrap();
        assert!(!core.worth_waiting(&inbound, false));
    }

    #[test]
    fn snapshot_reports_speed_totals_and_connections() {
        let now = Instant::now();
        let mut core = core(now);
        let down = out(TCP, "1.1.1.1:443", "10.0.0.2:5000");
        core.observe(down, false, 4_000);
        core.replace_table(&[SocketRow {
            protocol: TCP,
            local: at("10.0.0.2:5000"),
            remote: Some(at("1.1.1.1:443")),
            path: CHROME.into(),
        }]);
        let list = core.snapshot(now + Duration::from_secs(2));
        let chrome = program(&list, CHROME);
        assert_eq!(chrome.path, CHROME);
        assert_eq!(chrome.down.round(), 2_000.0);
        assert_eq!((chrome.down_total, chrome.connections), (4_000, 1));
        // 沒有連線、沒有流量的 Steam 不列。
        assert_eq!(list.len(), 1);
        let list = core.snapshot(now + Duration::from_secs(3));
        assert_eq!(program(&list, CHROME).down, 0.0);
        assert_eq!(program(&list, CHROME).down_total, 4_000);
    }
}
