use super::{driver::Log, *};
use serde_json::{Value, json};
use std::{
    collections::BTreeMap,
    io::{BufWriter, Write},
    path::Path,
};

pub(super) fn save(path: &Path, c: &Config, log: Log) -> Result<()> {
    let mut out = BufWriter::new(fs::File::create(path.join("events.jsonl"))?);
    for call in &log.calls {
        serde_json::to_writer(&mut out, call)?;
        writeln!(out)?
    }
    out.flush()?;
    let summary = summarize(c, &log);
    println!(
        "{} {} {} {}ms: {} successes, {} attempts, {} early sends, p95 {}ms",
        c.scenario,
        c.strategy,
        c.transport,
        c.interval_ms,
        summary["success"],
        summary["attempts"],
        summary["early"],
        summary["p95"]
    );
    fs::write(
        path.join("summary.json"),
        serde_json::to_vec_pretty(&summary)?,
    )?;
    Ok(())
}
pub(super) fn summarize(c: &Config, log: &Log) -> Value {
    let calls = &log.calls;
    let mut attempts: Vec<_> = calls.iter().flat_map(|x| &x.attempts).collect();
    attempts.sort_by_key(|a| a.at);
    let mut limits: Vec<_> = attempts
        .iter()
        .filter_map(|a| {
            if !matches!(a.status, 429 | 503) {
                return None;
            }
            let end = a.at + a.ms;
            Some((
                end,
                end.saturating_add(a.retry.parse::<u64>().ok()?.saturating_mul(1000)),
            ))
        })
        .collect();
    limits.sort_unstable();
    let mut limits = limits.into_iter().peekable();
    let (mut floor, mut early, mut streak, mut longest) = (0, 0, 0, 0);
    let mut details = BTreeMap::new();
    let mut codes = BTreeMap::new();
    let mut http = 0;
    let mut min_gap = None;
    let mut last = None;
    for a in &attempts {
        while let Some((_, until)) = limits.next_if(|(end, _)| *end <= a.at) {
            floor = floor.max(until)
        }
        if a.at < floor {
            early += 1
        }
        if let Some(t) = last {
            min_gap = Some(min_gap.unwrap_or(u64::MAX).min(a.at - t))
        }
        last = Some(a.at);
        if matches!(a.status, 429 | 503) {
            streak += 1;
            longest = longest.max(streak)
        } else {
            streak = 0
        }
        *codes
            .entry(if a.status == 0 {
                a.error.clone()
            } else {
                a.status.to_string()
            })
            .or_insert(0usize) += 1;
        if !a.detail.is_empty() {
            *details.entry(&a.detail).or_insert(0usize) += 1;
        }
        http += a.ms;
    }
    let mut lat: Vec<_> = calls.iter().map(|x| x.ms).collect();
    lat.sort_unstable();
    let p = |n: usize| {
        lat.get((lat.len() * n).div_ceil(100).saturating_sub(1))
            .copied()
            .unwrap_or_default()
    };
    let total = lat.iter().sum::<u64>();
    let successes = calls.iter().filter(|x| x.outcome == "ok").count();
    let responses = attempts.iter().filter(|a| a.status != 0).count();
    let http_ok = attempts
        .iter()
        .filter(|a| (200..300).contains(&a.status))
        .count();
    let percentage = |n: usize, d: usize| (d > 0).then_some(100. * n as f64 / d as f64);
    let minutes = log.elapsed.max(1) as f64 / 60000.;
    let mut histogram = [0_u64; 9];
    for d in &lat {
        let bin = [100, 500, 1000, 2000, 5000, 10000, 30000, 60000].partition_point(|b| b < d);
        histogram[bin] += 1;
    }
    let mut since = None;
    let mut saturated = 0;
    let mut episodes = 0;
    let mut probes = 0;
    let mut recovery = None;
    let mut recoveries = vec![];
    for x in calls {
        let t = x.start + x.ms;
        if x.mode == "Saturated" {
            if since.is_none() {
                episodes += 1;
                since = Some(t)
            }
        } else if let Some(start) = since.take() {
            saturated += t.saturating_sub(start)
        }
        if x.mode != "Nominal" && x.mode != "Experimental" {
            recovery.get_or_insert(t);
        } else if let Some(start) = recovery.take() {
            recoveries.push(t.saturating_sub(start))
        }
        if since.is_some() {
            probes += x.attempts.len()
        }
    }
    if let Some(start) = since {
        saturated += log.elapsed.saturating_sub(start)
    }
    let mut summary = json!({
    "scenario":c.scenario,"strategy":c.strategy,"transport":c.transport,"base_ms":c.interval_ms,
    "latency_bins":histogram,
    "success_pct":100.*successes as f64/calls.len().max(1) as f64,
    "first_success_pct":100.*calls.iter().filter(|x|x.outcome=="ok"&&x.attempts.len()==1).count() as f64/calls.len().max(1) as f64,
    "elapsed_ms":log.elapsed,"calls":calls.len(),"success":successes,"success_min":successes as f64/minutes,"calls_min":calls.len() as f64/minutes,
    "first_success":calls.iter().filter(|x|x.outcome=="ok"&&x.attempts.len()==1).count(),
    "attempts":attempts.len(),"attempts_min":attempts.len() as f64/minutes,"attempts_per_success":if successes==0{None}else{Some(attempts.len() as f64/successes as f64)},
    "refusals":attempts.iter().filter(|x|matches!(x.status,429|503)).count(),"longest_refusal_streak":longest,
    "early":early,"min_gap_ms":min_gap,"deadlines":calls.iter().filter(|x|x.outcome=="deadline").count(),
    "cancelled":calls.iter().filter(|x|x.outcome=="cancelled").count(), "unsent":calls.iter().filter(|x|x.attempts.is_empty()).count(),"queue_peak_sample":calls.iter().map(|x|x.queued).max(),
    "http_ms":http,"outside_http_ms":total.saturating_sub(http),"mean_ms":total as f64/calls.len().max(1) as f64,
    "p50":p(50),"p90":p(90),"p95":p(95),"p99":p(99),"max_ms":p(100),
    "saturations_sample":episodes,"saturated_ms_sample":saturated,"probe_attempts_sample":probes,
    "recovery_ms_sample":recoveries,"codes":codes
    });
    summary["halt"] = json!(log.halt);
    summary["http_responses"] = json!(responses);
    summary["http_success"] = json!(http_ok);
    summary["http_success_pct"] = json!(percentage(http_ok, responses));
    summary["application_success_pct"] = json!(percentage(successes, calls.len()));
    summary["transport_errors"] = json!(attempts.len() - responses);
    summary["transport_details"] = json!(details);
    summary
}
pub(super) fn render(dir: &Path) -> Result<()> {
    let mut rows = vec![];
    let mut paths = fs::read_dir(dir)?
        .map(|x| x.map(|e| e.path()))
        .collect::<std::io::Result<Vec<_>>>()?;
    paths.sort();
    for path in paths {
        if !path.join("summary.json").exists() {
            continue;
        }
        let summary: Value = serde_json::from_slice(&fs::read(path.join("summary.json"))?)?;
        let mut points = vec![];
        let stride = summary["calls"]
            .as_u64()
            .unwrap_or_default()
            .div_ceil(3000)
            .max(1) as usize;
        use std::io::{BufRead, BufReader};
        let mut minute = std::collections::BTreeMap::new();
        for (i, line) in BufReader::new(fs::File::open(path.join("events.jsonl"))?)
            .lines()
            .enumerate()
        {
            let x: driver::Call = serde_json::from_str(&line?)?;
            if x.outcome == "ok" {
                *minute.entry((x.start + x.ms) / 60000).or_insert(0_u64) += 1;
            }
            if i % stride != 0 {
                continue;
            }
            points.push([
                x.start + x.ms,
                x.interval,
                x.ms,
                x.attempts.iter().map(|a| a.ms).sum(),
                x.queued as u64,
                x.attempts
                    .iter()
                    .filter(|a| matches!(a.status, 429 | 503))
                    .count() as u64,
                x.ms.saturating_sub(x.attempts.iter().map(|a| a.ms).sum()),
                u64::from(x.mode == "Saturated"),
            ]);
        }
        rows.push(json!({"summary":summary,"points":points,"minute":minute}))
    }
    let first = rows.first().ok_or("no completed campaigns")?;
    let keys: Vec<_> = first["summary"]
        .as_object()
        .ok_or("invalid summary")?
        .keys()
        .map(String::as_str)
        .collect();
    let mut csv = fs::File::create(dir.join("summary.csv"))?;
    writeln!(csv, "{}", keys.join(","))?;
    for row in &rows {
        writeln!(
            csv,
            "{}",
            keys.iter()
                .map(|k| {
                    let v = &row["summary"][k];
                    let s = v
                        .as_str()
                        .map(str::to_owned)
                        .unwrap_or_else(|| v.to_string());
                    format!("\"{}\"", s.replace('"', "\"\""))
                })
                .collect::<Vec<_>>()
                .join(",")
        )?
    }
    let data = serde_json::to_string(&rows)?.replace('<', "\\u003c");
    fs::write(
        dir.join("report.html"),
        include_str!("report.html").replace("/*DATA*/", &data),
    )?;
    Ok(())
}
