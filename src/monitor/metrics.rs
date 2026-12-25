use crate::helpers::auth::MonitorCaller;
use crate::mcp::registry::AppContext;
use crate::monitor::audit_read::{
    AuditEvent, MonitorFilter, event_visible_to, read_audit_events,
};
use serde::Serialize;
use std::collections::{BTreeMap, BTreeSet};
use std::time::{SystemTime, UNIX_EPOCH};

#[derive(Debug, Serialize)]
pub struct TimeBucket {
    pub ts_ms: u64,
    pub ok: usize,
    pub err: usize,
    pub avg_ms: u64,
}

#[derive(Debug, Serialize)]
pub struct ToolMetric {
    pub tool: String,
    pub total: usize,
    pub ok: usize,
    pub err: usize,
    pub avg_ms: u64,
    pub p95_ms: u64,
    pub max_ms: u64,
    pub response_bytes: usize,
    pub est_tokens: usize,
}

#[derive(Debug, Serialize)]
pub struct CountMetric {
    pub name: String,
    pub total: usize,
    pub ok: usize,
    pub err: usize,
}

#[derive(Debug, Serialize)]
pub struct OverviewPayload {
    pub gateway: String,
    pub version: String,
    pub generated_at_ms: u64,
    pub browser_running: bool,
    pub available_page_slots: usize,
    pub max_concurrent_pages: usize,
    pub update_enabled: bool,
    pub total_calls: usize,
    pub ok_calls: usize,
    pub err_calls: usize,
    pub error_rate_pct: f64,
    pub avg_ms: u64,
    pub p95_ms: u64,
    pub total_response_bytes: usize,
    pub est_tokens: usize,
    pub truncated_calls: usize,
    pub active_memories: usize,
    pub archived_memories: usize,
    pub active_claims: usize,
    pub buckets: Vec<TimeBucket>,
    pub tools: Vec<ToolMetric>,
    pub agents: Vec<CountMetric>,
    pub projects: Vec<CountMetric>,
    pub recent: Vec<AuditEvent>,
    pub filter_projects: Vec<String>,
    pub filter_agents: Vec<String>,
    pub filter_tools: Vec<String>,
}

/// Bangun snapshot metrik lengkap yang terisolasi ketat berdasarkan `caller.allowed_projects`.
pub fn build_overview(
    ctx: &AppContext,
    caller: &MonitorCaller,
    filter: &MonitorFilter,
    browser_running: bool,
) -> OverviewPayload {
    let now_ms = now_ms();
    let cutoff = if filter.range_mins > 0 {
        now_ms.saturating_sub(filter.range_mins * 60_000)
    } else {
        0
    };
    let all_visible: Vec<AuditEvent> = read_audit_events(ctx.audit.path())
        .into_iter()
        .filter(|e| event_visible_to(e, caller))
        .collect();

    let (mut f_projs, mut f_agents, mut f_tools) = (BTreeSet::new(), BTreeSet::new(), BTreeSet::new());
    for e in &all_visible {
        if let Some(ref p) = e.project { f_projs.insert(p.clone()); }
        f_agents.insert(e.agent.clone());
        f_tools.insert(e.tool.clone());
    }
    let mem_stats = ctx.memory.stats_if_exists();
    for p in &mem_stats.projects {
        if caller.allows_project(p) { f_projs.insert(p.clone()); }
    }
    let claims_cnt = ctx
        .memory
        .claim_list_all()
        .map(|v| v.into_iter().filter(|c| caller.allows_project(&c.project)).count())
        .unwrap_or(0);

    let filtered: Vec<AuditEvent> = all_visible
        .into_iter()
        .filter(|e| e.ts_ms >= cutoff)
        .filter(|e| filter.project.as_deref().is_none_or(|p| e.project.as_deref() == Some(p)))
        .filter(|e| filter.agent.as_deref().is_none_or(|a| e.agent == a))
        .filter(|e| filter.tool.as_deref().is_none_or(|t| e.tool == t))
        .filter(|e| match filter.status.as_deref() {
            Some("ok") => e.ok,
            Some("err") => !e.ok,
            _ => true,
        })
        .collect();

    let total_calls = filtered.len();
    let ok_calls = filtered.iter().filter(|e| e.ok).count();
    let err_calls = total_calls.saturating_sub(ok_calls);
    let error_rate_pct = if total_calls > 0 {
        ((err_calls as f64) * 1000.0 / (total_calls as f64)).round() / 10.0
    } else {
        0.0
    };
    let total_response_bytes: usize = filtered.iter().map(|e| e.response_bytes).sum();
    let truncated_calls = filtered.iter().filter(|e| e.truncated).count();
    let mut durs: Vec<u64> = filtered.iter().map(|e| e.duration_ms).collect();
    let (avg_ms, p95_ms) = latency_stats(&mut durs);

    let buckets = build_buckets(&filtered, now_ms, filter.range_mins);
    let tools = build_tool_metrics(&filtered);
    let agents = build_counts(&filtered, |e| e.agent.clone());
    let projects = build_counts(&filtered, |e| e.project.clone().unwrap_or_else(|| "(global)".into()));
    let recent: Vec<AuditEvent> = filtered.into_iter().rev().take(150).collect();

    OverviewPayload {
        gateway: env!("CARGO_PKG_NAME").into(),
        version: env!("CARGO_PKG_VERSION").into(),
        generated_at_ms: now_ms,
        browser_running,
        available_page_slots: ctx.browser.available_slots(),
        max_concurrent_pages: ctx.policy.max_concurrent_pages,
        update_enabled: ctx.policy.update_enabled,
        total_calls,
        ok_calls,
        err_calls,
        error_rate_pct,
        avg_ms,
        p95_ms,
        total_response_bytes,
        est_tokens: total_response_bytes / 4,
        truncated_calls,
        active_memories: if caller.allows_all_projects() { mem_stats.active } else { count_scoped_mem(ctx, caller) },
        archived_memories: if caller.allows_all_projects() { mem_stats.archived } else { 0 },
        active_claims: claims_cnt,
        buckets,
        tools,
        agents,
        projects,
        recent,
        filter_projects: f_projs.into_iter().collect(),
        filter_agents: f_agents.into_iter().collect(),
        filter_tools: f_tools.into_iter().collect(),
    }
}

fn count_scoped_mem(ctx: &AppContext, caller: &MonitorCaller) -> usize {
    caller.allowed_projects.iter().map(|p| ctx.memory.recall(Some(p), None, None, 30).map(|v| v.len()).unwrap_or(0)).sum()
}

fn build_buckets(events: &[AuditEvent], now_ms: u64, range_mins: u64) -> Vec<TimeBucket> {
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
        if e.ok { agg[idx].0 += 1; } else { agg[idx].1 += 1; }
        agg[idx].2 = agg[idx].2.saturating_add(e.duration_ms);
    }
    agg.into_iter()
        .enumerate()
        .map(|(i, (ok, err, dur))| {
            let tot = (ok + err) as u64;
            TimeBucket { ts_ms: start + (i as u64) * step, ok, err, avg_ms: dur.checked_div(tot).unwrap_or(0) }
        })
        .collect()
}

fn build_tool_metrics(events: &[AuditEvent]) -> Vec<ToolMetric> {
    let mut map: BTreeMap<String, (usize, usize, usize, Vec<u64>)> = BTreeMap::new();
    for e in events {
        let entry = map.entry(e.tool.clone()).or_insert((0, 0, 0, Vec::new()));
        if e.ok { entry.0 += 1; } else { entry.1 += 1; }
        entry.2 = entry.2.saturating_add(e.response_bytes);
        entry.3.push(e.duration_ms);
    }
    let mut out: Vec<ToolMetric> = map
        .into_iter()
        .map(|(tool, (ok, err, bytes, mut durs))| {
            let max_ms = durs.iter().copied().max().unwrap_or(0);
            let (avg_ms, p95_ms) = latency_stats(&mut durs);
            ToolMetric { tool, total: ok + err, ok, err, avg_ms, p95_ms, max_ms, response_bytes: bytes, est_tokens: bytes / 4 }
        })
        .collect();
    out.sort_by_key(|a| std::cmp::Reverse(a.total));
    out
}

fn build_counts<F: Fn(&AuditEvent) -> String>(events: &[AuditEvent], key_fn: F) -> Vec<CountMetric> {
    let mut map: BTreeMap<String, (usize, usize)> = BTreeMap::new();
    for e in events {
        let entry = map.entry(key_fn(e)).or_insert((0, 0));
        if e.ok { entry.0 += 1; } else { entry.1 += 1; }
    }
    let mut out: Vec<CountMetric> = map.into_iter().map(|(name, (ok, err))| CountMetric { name, total: ok + err, ok, err }).collect();
    out.sort_by_key(|a| std::cmp::Reverse(a.total));
    out
}

fn latency_stats(durs: &mut [u64]) -> (u64, u64) {
    if durs.is_empty() { return (0, 0); }
    durs.sort_unstable();
    let sum: u64 = durs.iter().copied().sum();
    let p95_idx = ((durs.len() * 95).div_ceil(100)).saturating_sub(1).min(durs.len() - 1);
    (sum / (durs.len() as u64), durs[p95_idx])
}

fn now_ms() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or(0)
}
