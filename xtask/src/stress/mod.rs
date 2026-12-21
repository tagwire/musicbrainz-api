//! Endurance campaigns. Only the explicit live mode can contact MusicBrainz.
mod driver;
mod model;
mod report;
mod server;
use serde::{Deserialize, Serialize};
use std::{fs, path::PathBuf, time::Duration};
type Result<T> = std::result::Result<T, Box<dyn std::error::Error + Send + Sync>>;
const SCENARIOS: &[&str] = &[
    "nominal",
    "global-refusal",
    "strict-rate",
    "shared-ip",
    "random-refusals",
    "temporary-ban",
    "overloaded",
    "slow-server",
    "retry-after",
    "unstable",
    "burst",
    "recovery",
    "search-overload",
    "disconnect",
    "timeout",
    "gateway",
    "cancellation",
];
const STRATEGIES: &[&str] = &[
    "current",
    "fixed",
    "adaptive-conservative",
    "aimd",
    "latency-aware",
    "circuit-breaker",
    "hybrid",
];
#[derive(Clone, Debug, Serialize, Deserialize)]
struct Config {
    mode: String,
    scenario: String,
    strategy: String,
    transport: String,
    seed: u64,
    concurrency: usize,
    requests: usize,
    duration_ms: u64,
    interval_ms: u64,
    refusal_percent: u64,
    ban_ms: u64,
    recovery: u32,
    factor: f64,
    cap_ms: u64,
    threshold: u32,
    quiet_ms: u64,
    jitter_ms: u64,
    in_flight: usize,
}
fn millis(v: &str) -> Result<u64> {
    for (suffix, scale) in [("ms", 1), ("s", 1000), ("m", 60000), ("h", 3600000)] {
        if let Some(n) = v.strip_suffix(suffix) {
            return n
                .parse::<u64>()?
                .checked_mul(scale)
                .ok_or("duration overflow".into());
        }
    }
    Ok(v.parse()?)
}
fn parse(args: &[String]) -> Result<(PathBuf, Vec<Config>)> {
    let mode = args
        .first()
        .ok_or("expected simulate, compare, local, live or report")?
        .as_str();
    let live = mode == "live";
    let local = mode == "local";
    let sim = matches!(mode, "simulate" | "compare");
    if !sim && !live && !local {
        return Err("invalid mode".into());
    }
    let mut c = Config {
        mode: mode.into(),
        scenario: "nominal".into(),
        strategy: "current".into(),
        transport: if local {
            "all"
        } else if live {
            "ureq"
        } else {
            "virtual"
        }
        .into(),
        seed: 42,
        concurrency: 1,
        requests: if live {
            20
        } else if local {
            50
        } else {
            1000
        },
        duration_ms: if live { 60000 } else { 86400000 },
        interval_ms: if local { 20 } else { 2000 },
        refusal_percent: 10,
        ban_ms: 60000,
        recovery: 10,
        factor: 2.,
        cap_ms: 10000,
        threshold: 3,
        quiet_ms: 30000,
        jitter_ms: 0,
        in_flight: 100,
    };
    let mut dir = PathBuf::from("target/stress").join(
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)?
            .as_nanos()
            .to_string(),
    );
    let mut all = false;
    let mut strategies = if mode == "compare" {
        STRATEGIES.to_vec()
    } else {
        vec!["current"]
    };
    let mut intervals = vec![];
    let mut iter = args[1..].iter();
    while let Some(k) = iter.next() {
        if k == "--all" && sim {
            all = true;
            continue;
        }
        let v = iter.next().ok_or("missing option value")?;
        match k.as_str() {
            "--out" => dir = v.into(),
            "--duration" => {
                c.duration_ms = millis(v)?;
                if sim
                    && !args
                        .iter()
                        .any(|a| matches!(a.as_str(), "--requests" | "--max-requests"))
                {
                    c.requests = 1_000_000
                }
            }
            "--interval" => c.interval_ms = millis(v)?,
            "--intervals" if sim => intervals = v.split(',').map(millis).collect::<Result<_>>()?,
            "--max-requests" | "--requests" => c.requests = v.parse()?,
            "--scenario" if !live => c.scenario = v.clone(),
            "--transport" if local => c.transport = v.clone(),
            "--seed" if !live => c.seed = v.parse()?,
            "--concurrency" if !live => c.concurrency = v.parse()?,
            "--strategies" if mode == "compare" => strategies = v.split(',').collect(),
            "--refusal-percent" if !live => c.refusal_percent = v.parse()?,
            "--ban" if !live => c.ban_ms = millis(v)?,
            "--recover-after" if sim => c.recovery = v.parse()?,
            "--factor" if sim => c.factor = v.parse()?,
            "--cap" if sim => c.cap_ms = millis(v)?,
            "--threshold" if sim => c.threshold = v.parse()?,
            "--quiet" if sim => c.quiet_ms = millis(v)?,
            "--jitter" if sim => c.jitter_ms = millis(v)?,
            "--in-flight" if sim => c.in_flight = v.parse()?,
            _ => return Err(format!("invalid option for {mode}: {k}").into()),
        }
    }
    if !(1..=100).contains(&c.concurrency)
        || !(1..=1_000_000).contains(&c.requests)
        || !(1..=604800000).contains(&c.duration_ms)
        || c.refusal_percent > 100
        || !(1.0..=10.).contains(&c.factor)
        || c.in_flight == 0
        || c.in_flight > 100
        || c.threshold == 0
        || c.recovery == 0
        || c.jitter_ms > 60000
        || c.cap_ms > 600000
        || !SCENARIOS.contains(&c.scenario.as_str())
        || strategies.iter().any(|s| !STRATEGIES.contains(s))
        || local && !matches!(c.transport.as_str(), "all" | "ureq" | "reqwest")
    {
        return Err("invalid campaign parameters".into());
    }
    if live && (c.interval_ms < 1100 || c.requests > 1000 || c.duration_ms > 3600000) {
        return Err("live requires >=1100ms, <=1000 attempts and <=1h".into());
    }
    if intervals.is_empty() {
        intervals.push(c.interval_ms)
    }
    let mut runs = vec![];
    for interval in intervals {
        if !(1..=60000).contains(&interval) {
            return Err("interval outside 1..60000 ms".into());
        }
        for scenario in if all {
            SCENARIOS.to_vec()
        } else {
            vec![c.scenario.as_str()]
        } {
            for strategy in &strategies {
                for transport in if c.transport == "all" {
                    vec!["ureq", "reqwest"]
                } else {
                    vec![c.transport.as_str()]
                } {
                    let mut run = c.clone();
                    run.interval_ms = interval;
                    run.scenario = scenario.into();
                    run.strategy = (*strategy).into();
                    run.transport = transport.into();
                    if scenario == "cancellation" && transport == "ureq" {
                        continue;
                    }
                    if scenario == "burst" && c.concurrency == 1 {
                        run.concurrency = 100
                    }
                    runs.push(run)
                }
            }
        }
    }
    if runs.is_empty() {
        return Err("cancellation requires an async transport".into());
    }
    Ok((dir, runs))
}
const INTERVALS: [u64; 4] = [2000, 1500, 1250, 1100];

const THRESHOLD: [u64; 6] = [1100, 1600, 1800, 2000, 2200, 2500];

fn calibration(live: bool, targeted: bool, seed: u64) -> Result<(PathBuf, Vec<Config>)> {
    let mode = if live { "live" } else { "simulate" };
    let (intervals, rounds, duration, limit) = if targeted {
        (THRESHOLD.as_slice(), 3, "5m", "275")
    } else {
        (INTERVALS.as_slice(), 6, "10m", "550")
    };
    let (dir, mut configs) = parse(&[
        mode.into(),
        "--duration".into(),
        duration.into(),
        "--max-requests".into(),
        limit.into(),
    ])?;
    let mut template = configs.remove(0);
    template.seed = seed;
    if !live {
        template.scenario = "global-refusal".into();
    }
    let mut runs = Vec::new();
    for round in 0..rounds {
        let mut order = intervals.to_vec();
        // One independent permutation per block, fixed before the first send.
        order.sort_by_key(|ms| model::sample(seed, round * 10000 + ms));
        for interval_ms in order {
            runs.push(Config {
                interval_ms,
                ..template.clone()
            });
        }
    }
    Ok((dir, runs))
}

// Each window gets a fresh process-wide registry. Reuse the ordinary live
// command and its limits rather than opting out of host coordination.
fn isolated_window(path: &std::path::Path, c: &Config) -> Result<bool> {
    let staging = path.with_extension("worker");
    let mut child = std::process::Command::new(std::env::current_exe()?);
    child.args(["stress", &c.mode]);
    if c.mode == "simulate" {
        child.args(["--scenario", &c.scenario, "--seed", &c.seed.to_string()]);
    }
    let status = child
        .args([
            "--duration",
            &c.duration_ms.to_string(),
            "--interval",
            &c.interval_ms.to_string(),
            "--max-requests",
            &c.requests.to_string(),
            "--out",
        ])
        .arg(&staging)
        .status()?;
    if !status.success() {
        return Err(format!("Window worker failed: {status}").into());
    }
    fs::rename(staging.join("0000"), path)?;
    fs::write(path.join("config.json"), serde_json::to_vec_pretty(c)?)?;
    let summary: serde_json::Value = serde_json::from_slice(&fs::read(path.join("summary.json"))?)?;
    Ok(summary["halt"].as_bool().ok_or("missing safety decision")?)
}

fn run_window(path: &std::path::Path, c: &Config) -> Result<()> {
    fs::create_dir(path)?;
    fs::write(path.join("config.json"), serde_json::to_vec_pretty(c)?)?;
    let mut runtime = tokio::runtime::Builder::new_current_thread();
    runtime.enable_all().start_paused(c.transport == "virtual");
    let log = runtime.build()?.block_on(driver::execute(c.clone()))?;
    report::save(path, c, log)
}

pub(super) fn run(args: &[String]) -> Result<()> {
    if matches!(args, [mode, _] if mode == "report") {
        return report::render(&PathBuf::from(&args[1]));
    }
    if matches!(args, [mode] if mode=="--help" || mode=="help") || args.is_empty() {
        println!("cargo xtask stress simulate|compare|local|live [options] or report DIR
  --scenario NAME  --requests N  --concurrency N  --interval 1100ms  --duration 1h  --out DIR
  simulate/compare: --all --intervals 1100,1500 --seed 42 --in-flight N
  compare: --strategies current,aimd,hybrid --factor 2 --recover-after 10 --threshold 3 --quiet 30s --cap 10s --jitter 0
  local: --transport ureq|reqwest|all
  simulate --calibrate | live --calibrate: 24 hourly windows in shuffled blocks
  simulate --threshold-study | live --threshold-study [--seed N]: 18 five-minute windows
  live: public MusicBrainz, serial only, --max-requests 20 --duration 60s --interval 2s
Scenarios: {}
Strategies: {}",SCENARIOS.join(", "),STRATEGIES.join(", "));
        return Ok(());
    }
    let campaign = matches!(args,[mode,flag,..] if matches!(mode.as_str(),"live"|"simulate") && matches!(flag.as_str(),"--threshold-study"|"--calibrate"));
    let scheduled = campaign && args[0] == "live";
    let targeted = campaign && args[1] == "--threshold-study";
    let (dir, runs) = if campaign {
        let seed = match &args[2..] {
            [] => 42,
            [key, value] if key == "--seed" => value.parse()?,
            _ => return Err("expected only --seed N after the campaign flag".into()),
        };
        calibration(scheduled, targeted, seed)?
    } else {
        parse(args)?
    };
    fs::create_dir_all(&dir)?;
    println!("Results in {}", dir.display());
    if campaign {
        fs::write(dir.join("schedule.json"), serde_json::to_vec_pretty(&runs)?)?;
    }
    let epoch = std::time::Instant::now();
    for (i, c) in runs.iter().enumerate() {
        let path = dir.join(format!("{i:04}"));
        if !scheduled {
            if campaign {
                isolated_window(&path, c)?;
            } else {
                run_window(&path, c)?;
            }
            continue;
        }
        let due = Duration::from_secs(i as u64 * if targeted { 360 } else { 3600 });
        std::thread::sleep(due.saturating_sub(epoch.elapsed()));
        if !targeted && epoch.elapsed().saturating_sub(due) > Duration::from_secs(300) {
            eprintln!("Skipping missed window {}", i + 1);
            continue;
        }
        let started = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)?
            .as_secs();
        eprintln!(
            "Starting window {}/{} at UNIX time {started}, {} ms spacing",
            i + 1,
            runs.len(),
            c.interval_ms
        );
        let halt = isolated_window(&path, c)?;
        fs::write(path.join("started.txt"), started.to_string())?;
        report::render(&dir)?;
        eprintln!("Finished window {}", i + 1);
        if halt {
            return Err("Stopped calibration after an identity refusal, extended server delay, access denial or TLS error".into());
        }
        if targeted && i + 1 < runs.len() {
            std::thread::sleep(Duration::from_secs(60));
        }
    }
    if scheduled {
        eprintln!("Campaign complete");
        Ok(())
    } else {
        report::render(&dir)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn options(input: &str) -> Result<Vec<Config>> {
        parse(
            &input
                .split_whitespace()
                .map(str::to_owned)
                .collect::<Vec<_>>(),
        )
        .map(|(_, runs)| runs)
    }
    fn simulate(c: &Config) -> serde_json::Value {
        let log = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .start_paused(true)
            .build()
            .unwrap()
            .block_on(driver::execute(c.clone()))
            .unwrap();
        if matches!(c.scenario.as_str(), "global-refusal" | "disconnect") {
            assert!(!log.halt, "a window deadline must not halt calibration");
        }
        report::summarize(c, &log)
    }
    #[test]
    fn seeded_campaigns_are_independent() {
        let c =
            &options("simulate --scenario retry-after --requests 100 --concurrency 4").unwrap()[0];
        let result = simulate(c);
        assert_eq!(result, simulate(c));
        assert_eq!(result["success"], 100);
        assert_eq!(result["refusals"], 10);
        assert_eq!(result["early"], 0);
    }
    #[test]
    fn live_is_bounded_and_serial() {
        for args in [
            "live --interval 1s",
            "live --concurrency 2",
            "live --max-requests 1001",
            "live --duration 2h",
            "live --all",
            "live --transport all",
            "live --intervals 1ms",
            "live --requests 0",
        ] {
            assert!(options(args).is_err(), "{args}");
        }
        assert_eq!(
            options("live --interval 1500ms --duration 30m --max-requests 1000")
                .unwrap()
                .len(),
            1
        );
    }
    #[test]
    fn global_refusals_do_not_change_the_calibration_schedule() {
        let (_, live) = calibration(true, false, 42).unwrap();
        let (_, offline) = calibration(false, false, 42).unwrap();
        assert_eq!(live.len(), 24);
        for (a, b) in live.iter().zip(&offline) {
            assert!(INTERVALS.contains(&a.interval_ms));
            assert_eq!(a.interval_ms, b.interval_ms);
            assert_eq!(a.concurrency, 1);
        }
        for c in offline.iter().take(4) {
            let result = simulate(c);
            assert!(result["refusals"].as_u64().unwrap() > 1);
            assert_eq!(result["early"], 0);
            assert!(result["success"].as_u64().unwrap() > 200);
        }
    }

    #[test]
    fn threshold_is_balanced_and_reproducible() {
        let order = |live, seed| {
            calibration(live, true, seed)
                .unwrap()
                .1
                .into_iter()
                .map(|c| c.interval_ms)
                .collect::<Vec<_>>()
        };
        let runs = order(true, 42);
        assert_eq!(runs.len(), 18);
        assert_eq!(runs, order(false, 42));
        assert_ne!(runs, order(true, 43));
        for block in runs.chunks(THRESHOLD.len()) {
            let mut sorted = block.to_vec();
            sorted.sort_unstable();
            assert_eq!(sorted, THRESHOLD);
        }
    }

    #[test]
    fn network_failure_does_not_cancel_next_window() {
        let (_, mut runs) = calibration(false, false, 42).unwrap();
        runs[0].scenario = "disconnect".into();
        runs[0].requests = 1;
        let failure = simulate(&runs[0]);
        assert_eq!(failure["transport_errors"], 1);
        assert!(failure["http_success_pct"].is_null());
        assert_eq!(failure["application_success_pct"], 0.0);
        let next = simulate(&runs[1]);
        assert!(next["success"].as_u64().unwrap() > 0);
        assert!(
            next["application_success_pct"].as_f64().unwrap()
                > next["http_success_pct"].as_f64().unwrap()
        );
    }

    #[test]
    fn matrix_runs_each_policy_and_interval() {
        let configs = options("compare --intervals 1100,1500 --requests 5 --duration 1m").unwrap();
        assert_eq!(configs.len(), 2 * STRATEGIES.len());
        for c in configs {
            let result = simulate(&c);
            assert_eq!(result["success"], 5);
            assert!(result["min_gap_ms"].as_u64().unwrap() >= c.interval_ms);
        }
    }
}
