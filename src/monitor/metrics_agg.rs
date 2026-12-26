use crate::helpers::auth::MonitorCaller;
use crate::mcp::registry::AppContext;
use crate::monitor::audit_read::AuditEvent;
use crate::monitor::metrics::{CountMetric, TimeBucket, ToolMetric};
use std::collections::BTreeMap;

pub(crate) fn count_scoped_mem(ctx: &AppContext, caller: &MonitorCaller) -> usize {
    caller
        .allowed_projects
        .iter()
        .map(|p| {
            ctx.memory
                .recall(Some(p), None, None, 30)
                .map(|v| v.len())
                .unwrap_or(0)
        })
        .sum()
}

pub(crate) fn build_buckets(events: &[AuditEvent], now_ms: u64, range_mins: u64) -> Vec<TimeBucket> {
    let n: u64 = 24;
    let (start, span) = if range_mins > 0 {
        let sp = range_mins * 60_000;
        (now_ms.saturating_sub(sp), sp.max(n))
    } else if let (Some(f), Some(l)) = (events.first(), events.last()) {
        (f.ts_ms, l.ts_ms.saturating_sub(f.ts_ms).max(60_000))
    } else {
        return Vec::new();
    };
    let step = (span / n).max(1);
    let mut agg: Vec<(usize, usize, u64)> = vec![(0, 0, 0); n as usize];
    for e in events {
        let idx = ((e.ts_ms.saturating_sub(start)) / step).min(n - 1) as usize;
        if e.ok {
            agg[idx].0 += 1;
        } else {
            agg[idx].1 += 1;
        }
        agg[idx].2 = agg[idx].2.saturating_add(e.duration_ms);
    }
    agg.into_iter()
        .enumerate()
        .map(|(i, (ok, err, dur))| {
            let tot = (ok + err) as u64;
            TimeBucket {
                ts_ms: start + (i as u64) * step,
                ok,
                err,
                avg_ms: dur.checked_div(tot).unwrap_or(0),
            }
        })
        .collect()
}

pub(crate) fn build_tool_metrics(events: &[AuditEvent]) -> Vec<ToolMetric> {
    let mut map: BTreeMap<String, (usize, usize, usize, Vec<u64>)> = BTreeMap::new();
    for e in events {
        let entry = map.entry(e.tool.clone()).or_insert((0, 0, 0, Vec::new()));
        if e.ok {
            entry.0 += 1;
        } else {
            entry.1 += 1;
        }
        entry.2 = entry.2.saturating_add(e.response_bytes);
        entry.3.push(e.duration_ms);
    }
    let mut out: Vec<ToolMetric> = map
        .into_iter()
        .map(|(tool, (ok, err, bytes, mut durs))| {
            let max_ms = durs.iter().copied().max().unwrap_or(0);
            let (avg_ms, p95_ms) = latency_stats(&mut durs);
            ToolMetric {
                tool,
                total: ok + err,
                ok,
                err,
                avg_ms,
                p95_ms,
                max_ms,
                response_bytes: bytes,
                est_tokens: bytes / 4,
            }
        })
        .collect();
    out.sort_by_key(|a| std::cmp::Reverse(a.total));
    out
}

pub(crate) fn build_counts<F>(events: &[AuditEvent], key_fn: F) -> Vec<CountMetric>
where
    F: Fn(&AuditEvent) -> String,
{
    let mut map: BTreeMap<String, (usize, usize)> = BTreeMap::new();
    for e in events {
        let entry = map.entry(key_fn(e)).or_insert((0, 0));
        if e.ok {
            entry.0 += 1;
        } else {
            entry.1 += 1;
        }
    }
    let mut out: Vec<CountMetric> = map
        .into_iter()
        .map(|(name, (ok, err))| CountMetric {
            name,
            total: ok + err,
            ok,
            err,
        })
        .collect();
    out.sort_by_key(|a| std::cmp::Reverse(a.total));
    out
}

pub(crate) fn latency_stats(durs: &mut [u64]) -> (u64, u64) {
    if durs.is_empty() {
        return (0, 0);
    }
    durs.sort_unstable();
    let sum: u64 = durs.iter().copied().sum();
    let p95_idx = ((durs.len() * 95).div_ceil(100))
        .saturating_sub(1)
        .min(durs.len() - 1);
    (sum / (durs.len() as u64), durs[p95_idx])
}
