//! 限速：權杖桶（token bucket）＋等候佇列。
//!
//! 做法參考 Throttle（MIT，<https://github.com/FrancescoCoding/Throttle>）的
//! `backend/engine.rs`：每個程式的每個方向一個桶，權杖不夠時封包先排隊，
//! 排不下就丟掉，讓 TCP 自己慢下來。
//!
//! 跟 Throttle 不同的地方：權杖可以「欠帳」。網卡卸載（LSO）會讓一個封包大到 64 KB，
//! 限速很低時這種封包永遠等不到足夠的權杖；Throttle 是等桶滿就放行、只扣到 0，
//! 實際速度會超過設定值。這裡放行後扣成負數，下一個封包要等還清，長時間平均才準。

use std::collections::VecDeque;
use std::time::Instant;

/// 桶子最多存多少秒的權杖（可以瞬間衝多快）。
const BURST_SECONDS: f64 = 0.25;
/// 桶子容量下限：至少放得下兩個一般大小的封包。
const MIN_BURST: f64 = 3_000.0;
/// 佇列最多排多少秒的量；排太久延遲會很高，不如丟掉讓對方慢下來。
const QUEUE_SECONDS: f64 = 0.5;
/// 佇列容量下限（位元組）。
const MIN_QUEUE: usize = 16 * 1024;

#[derive(Debug)]
pub struct TokenBucket {
    rate: u64,
    tokens: f64,
    last: Instant,
}

impl TokenBucket {
    pub fn new(rate: u64, now: Instant) -> Self {
        Self {
            rate,
            tokens: Self::burst(rate),
            last: now,
        }
    }

    fn burst(rate: u64) -> f64 {
        (rate as f64 * BURST_SECONDS).max(MIN_BURST)
    }

    pub fn set_rate(&mut self, rate: u64) {
        if rate != self.rate {
            self.rate = rate;
            // 只夾上限；欠的帳留著，但不超過新速度的一秒，免得調高限速後還要等舊帳。
            self.tokens = self.tokens.clamp(-(rate as f64), Self::burst(rate));
        }
    }

    pub fn refill(&mut self, now: Instant) {
        let elapsed = now.saturating_duration_since(self.last).as_secs_f64();
        self.tokens = (self.tokens + elapsed * self.rate as f64).min(Self::burst(self.rate));
        self.last = now;
    }

    /// 還有權杖就放行並扣掉整個封包（可以扣成負的）。
    pub fn try_take(&mut self, bytes: usize) -> bool {
        if self.tokens > 0.0 {
            self.tokens -= bytes as f64;
            true
        } else {
            false
        }
    }
}

/// 一個程式、一個方向的限速器。`P` 是封包（測試時用假的）。
pub struct Shaper<P> {
    bucket: TokenBucket,
    queue: VecDeque<(usize, P)>,
    queued: usize,
}

/// 封包送進限速器的結果。
#[derive(Debug, PartialEq, Eq)]
pub enum Admit<P> {
    /// 馬上送。
    Pass(P),
    /// 先排隊，之後由 `drain` 放出來。
    Queued,
    /// 佇列滿了，丟掉。
    Dropped,
}

impl<P> Shaper<P> {
    pub fn new(rate: u64, now: Instant) -> Self {
        Self {
            bucket: TokenBucket::new(rate, now),
            queue: VecDeque::new(),
            queued: 0,
        }
    }

    pub fn set_rate(&mut self, rate: u64) {
        self.bucket.set_rate(rate);
    }

    pub fn admit(&mut self, bytes: usize, packet: P, now: Instant) -> Admit<P> {
        self.bucket.refill(now);
        // 前面還有人在排就不能插隊，否則封包順序會亂掉，TCP 會以為掉包。
        if self.queue.is_empty() && self.bucket.try_take(bytes) {
            return Admit::Pass(packet);
        }
        let limit = ((self.bucket.rate as f64 * QUEUE_SECONDS) as usize).max(MIN_QUEUE);
        // 佇列是空的一定收：不然比佇列還大的封包會永遠送不出去。
        if self.queue.is_empty() || self.queued + bytes <= limit {
            self.queued += bytes;
            self.queue.push_back((bytes, packet));
            Admit::Queued
        } else {
            Admit::Dropped
        }
    }

    /// 依照累積的權杖放出排隊中的封包，依序交給 `release`。
    pub fn drain(&mut self, now: Instant, mut release: impl FnMut(usize, P)) {
        self.bucket.refill(now);
        while let Some(&(bytes, _)) = self.queue.front() {
            if !self.bucket.try_take(bytes) {
                break;
            }
            let (bytes, packet) = self.queue.pop_front().expect("剛看過有東西");
            self.queued -= bytes;
            release(bytes, packet);
        }
    }

    /// 取消限速：把排隊中的封包全部放出來。
    pub fn into_queue(self) -> impl Iterator<Item = (usize, P)> {
        self.queue.into_iter()
    }

    pub fn is_idle(&self) -> bool {
        self.queue.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    /// 用固定大小的封包灌 `seconds` 秒（每 5 毫秒 drain 一次），回傳通過的位元組數。
    fn pump(rate: u64, packet: usize, offered: u64, seconds: u64) -> u64 {
        let start = Instant::now();
        let mut shaper = Shaper::new(rate, start);
        let mut passed = 0u64;
        let mut owed = 0f64;
        for step in 0..seconds * 200 {
            let now = start + Duration::from_millis(step * 5);
            shaper.drain(now, |bytes, ()| passed += bytes as u64);
            owed += offered as f64 / 200.0;
            while owed >= packet as f64 {
                owed -= packet as f64;
                if let Admit::Pass(()) = shaper.admit(packet, (), now) {
                    passed += packet as u64;
                }
            }
        }
        passed
    }

    #[test]
    fn long_run_average_matches_the_limit() {
        for (rate, packet) in [
            (10 * 1024, 1500),
            (100 * 1024, 1500),
            (10 * 1024 * 1024, 1500),
            // LSO 大封包：比桶子還大，平均也不能超過。
            (50 * 1024, 64 * 1024),
            (1024 * 1024, 64 * 1024),
        ] {
            let passed = pump(rate, packet, rate * 4, 60) as f64 / 60.0;
            let ratio = passed / rate as f64;
            assert!(
                (0.95..1.06).contains(&ratio),
                "rate={rate} packet={packet} ratio={ratio}"
            );
        }
    }

    #[test]
    fn traffic_below_the_limit_is_untouched() {
        let offered = 100 * 1024;
        let passed = pump(1024 * 1024, 1500, offered, 20);
        assert!(passed as f64 >= offered as f64 * 20.0 * 0.99);
    }

    #[test]
    fn queued_packets_keep_their_order() {
        let start = Instant::now();
        let mut shaper = Shaper::new(10_000, start);
        let mut out = Vec::new();
        for n in 0..8 {
            if let Admit::Pass(n) = shaper.admit(1500, n, start) {
                out.push(n);
            }
        }
        assert!(!shaper.is_idle());
        // 有權杖了，但前面還有人排隊：新的封包不能插隊。
        let later = start + Duration::from_secs(1);
        assert_eq!(shaper.admit(1500, 8, later), Admit::Queued);
        for second in 1..30 {
            shaper.drain(start + Duration::from_secs(second), |_, n| out.push(n));
        }
        assert_eq!(out, (0..=8).collect::<Vec<_>>());
        assert!(shaper.is_idle());
    }

    #[test]
    fn full_queue_drops_but_an_empty_one_always_accepts() {
        let start = Instant::now();
        let mut shaper = Shaper::new(1_000, start);
        assert!(matches!(shaper.admit(60_000, 1, start), Admit::Pass(1)));
        assert_eq!(shaper.admit(60_000, 2, start), Admit::Queued);
        assert_eq!(shaper.admit(60_000, 3, start), Admit::Dropped);
        assert_eq!(shaper.into_queue().map(|(_, n)| n).collect::<Vec<_>>(), [2]);
    }

    #[test]
    fn raising_the_limit_takes_effect_quickly() {
        let start = Instant::now();
        let mut shaper = Shaper::new(10_000, start);
        assert!(matches!(shaper.admit(64_000, 1, start), Admit::Pass(1)));
        shaper.set_rate(1_000_000);
        let soon = start + Duration::from_millis(200);
        assert!(matches!(shaper.admit(1_500, 2, soon), Admit::Pass(2)));
    }
}
