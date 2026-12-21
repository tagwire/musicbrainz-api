use super::Config;

#[derive(Default)]
pub(super) struct World {
    last: Option<u64>,
    n: u64,
}
pub(super) struct Reply {
    pub status: u16,
    pub delay: u64,
    pub retry: u64,
}
pub(super) fn sample(seed: u64, n: u64) -> u64 {
    let x = seed.wrapping_add(n.wrapping_mul(0x9e3779b97f4a7c15));
    let x = (x ^ (x >> 30)).wrapping_mul(0xbf58476d1ce4e5b9);
    let x = (x ^ (x >> 27)).wrapping_mul(0x94d049bb133111eb);
    x ^ (x >> 31)
}
pub(super) fn zone(c: &Config) -> &'static str {
    match c.scenario.as_str() {
        "search-overload" => "search",
        "shared-ip" | "strict-rate" => "ip",
        _ => "global",
    }
}

impl World {
    pub fn respond(&mut self, c: &Config, t: u64, search: bool) -> Reply {
        self.n += 1;
        let n = self.n;
        let x = sample(c.seed, n);
        let mut delay = 50 + x % 100;
        let mut retry = 0;
        let status = match c.scenario.as_str() {
            "global-refusal" if n % 12 == 1 => {
                retry = 1;
                503
            }
            "strict-rate" if self.last.is_some_and(|s| t.saturating_sub(s) < 1000) => 503,
            "shared-ip" if t % 3700 < 1000 => 503,
            "random-refusals" if x % 100 < c.refusal_percent => 503,
            "temporary-ban" if t >= 5000 && t - 5000 < c.ban_ms => 503,
            "recovery" if t < c.ban_ms => 503,
            "unstable" if t % 90000 >= 60000 => 503,
            "overloaded" => {
                delay += t % 60000 / 10;
                if t % 60000 > 45000 { 503 } else { 200 }
            }
            "slow-server" => {
                delay = 2000 + x % 28001;
                200
            }
            "retry-after" if n % 12 == 1 => {
                retry = [5, 15, 30][(n / 12 % 3) as usize];
                429
            }
            "search-overload" if search && t % 60000 < 20000 => 503,
            "gateway" if n % 5 == 1 => {
                if n % 2 == 1 {
                    502
                } else {
                    504
                }
            }
            "disconnect" if n % 5 == 1 => 0,
            "timeout" if n % 5 == 1 => {
                delay = 31000;
                200
            }
            _ => 200,
        };
        if status == 200 {
            self.last = Some(t)
        }
        Reply {
            status,
            delay,
            retry,
        }
    }
}

// Experimental controllers only run on the virtual transport.
#[derive(Default)]
pub(super) struct Gate {
    pub next: u64,
    pub gap: u64,
    streak: u32,
    refused: u32,
    changed: u64,
    n: u64,
}
impl Gate {
    pub fn claim(&mut self, c: &Config, t: u64) -> u64 {
        if self.next > t {
            return self.next - t;
        }
        self.n += 1;
        self.gap = self.gap.max(c.interval_ms);
        self.next = t + self.gap + sample(c.seed, self.n) % (c.jitter_ms + 1);
        0
    }
    pub fn observe(&mut self, c: &Config, t: u64, r: &Reply) {
        let name = c.strategy.as_str();
        let refused = matches!(r.status, 429 | 503);
        let slow = r.delay >= 2000 && matches!(name, "latency-aware" | "hybrid");
        let circuit = matches!(name, "circuit-breaker" | "hybrid");
        if refused {
            self.refused += 1
        } else {
            self.refused = 0
        }
        if refused || slow {
            self.changed = t;
            self.streak = 0;
            if !matches!(name, "fixed" | "circuit-breaker") {
                self.gap = ((self.gap as f64 * c.factor) as u64)
                    .min(c.cap_ms)
                    .max(c.interval_ms)
            }
            if circuit && self.refused >= c.threshold {
                self.next = self.next.max(t + c.quiet_ms.min(600000))
            }
            self.next = self.next.max(t + r.retry * 1000).max(t + self.gap)
        } else if r.status == 200 {
            self.streak += 1;
            if self.streak >= c.recovery || t - self.changed >= c.quiet_ms {
                self.gap = if matches!(name, "aimd" | "hybrid") {
                    // Add 0.05 requests/s.
                    (20_000 * self.gap) / (20_000 + self.gap)
                } else {
                    self.gap / 2
                }
                .max(c.interval_ms);
                self.streak = 0;
                self.changed = t;
            }
        }
    }
}
