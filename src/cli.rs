use crate::helpers::audit_verify::verify_audit_chain;
use crate::helpers::text_budget::truncate_utf8;
use crate::mcp::registry::AppContext;
use crate::memory::lint::{is_record_stale, lint_memories};
use crate::memory::schema::MemoryRecord;
use crate::monitor::audit_read::read_audit_events;
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::time::{SystemTime, UNIX_EPOCH};

/// Jalankan CLI `--lint-memory`: validasi seluruh entri aktif terhadap standar v1.0.
/// Mengembalikan `true` jika lolos (exit 0) atau `false` bila ada pelanggaran (exit 2).
pub fn run_lint_memory(ctx: &AppContext, project: Option<&str>) -> Result<bool, String> {
    let report = lint_memories(&ctx.memory, project, ctx.policy.max_memory_content_bytes)?;
    println!("{}", serde_json::to_string_pretty(&report).unwrap_or_default());
    Ok(report.ok)
}

/// Jalankan CLI `--recall <PROJECT> [--summary|--full] [--kind K] [--query Q] [--keys k1,k2] [--limit N]`.
pub fn run_cli_recall(
    ctx: &AppContext,
    args: &[String],
    project_arg: &str,
) -> Result<(), String> {
    let project = project_arg.trim();
    if project.is_empty() {
        return Err("--recall membutuhkan nama proyek".into());
    }
    let kind = flag_val(args, "--kind");
    let query = flag_val(args, "--query");
    let keys: Vec<String> = flag_val(args, "--keys")
        .map(|raw| {
            raw.split(',')
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default();
    let force_summary = args.iter().any(|a| a == "--summary");
    let force_full = args.iter().any(|a| a == "--full");
    let summary_only = if force_summary {
        true
    } else if force_full {
        false
    } else {
        query.as_deref().map(str::trim).unwrap_or("").is_empty() && keys.is_empty()
    };
    let limit = flag_val(args, "--limit")
        .and_then(|s| s.parse::<usize>().ok())
        .unwrap_or_else(|| if keys.is_empty() { ctx.policy.max_memory_results } else { keys.len().min(30) })
        .clamp(1, 30);

    let records = if !keys.is_empty() {
        ctx.memory.recall_by_keys(Some(project), kind.as_deref(), &keys, limit)?
    } else {
        ctx.memory.recall(Some(project), kind.as_deref(), query.as_deref(), limit)?
    };
    let max_bytes = if summary_only { 2_048 } else { ctx.policy.max_text_bytes };
    let payload = pack_cli_records(&records, summary_only, max_bytes);
    println!("{}", serde_json::to_string(&payload).unwrap_or_default());
    Ok(())
}

/// Jalankan CLI `--audit-summary [--project P] [--agent A]`: ringkasan `audit.jsonl` tanpa Python.
pub fn run_audit_summary(
    ctx: &AppContext,
    args: &[String],
    cli_project: Option<&str>,
) -> Result<(), String> {
    let proj_filter = cli_project.map(str::trim).filter(|s| !s.is_empty());
    let agent_filter = flag_val(args, "--agent");
    let events = read_audit_events(ctx.audit.path());

    let mut total = 0usize;
    let mut ok = 0usize;
    let mut err = 0usize;
    let mut truncated = 0usize;
    let mut by_agent: BTreeMap<String, (usize, usize)> = BTreeMap::new();
    let mut by_tool: BTreeMap<String, (usize, usize)> = BTreeMap::new();
    let mut by_project: BTreeMap<String, usize> = BTreeMap::new();

    for ev in events {
        if let Some(p) = proj_filter
            && ev.project.as_deref() != Some(p)
        {
            continue;
        }
        if let Some(ref a) = agent_filter
            && &ev.agent != a
        {
            continue;
        }
        total += 1;
        if ev.ok { ok += 1; } else { err += 1; }
        if ev.truncated { truncated += 1; }

        let ae = by_agent.entry(ev.agent).or_insert((0, 0));
        if ev.ok { ae.0 += 1; } else { ae.1 += 1; }
        let te = by_tool.entry(ev.tool).or_insert((0, 0));
        if ev.ok { te.0 += 1; } else { te.1 += 1; }
        if let Some(p) = ev.project {
            *by_project.entry(p).or_insert(0) += 1;
        }
    }

    let agent_map: BTreeMap<_, _> = by_agent
        .into_iter()
        .map(|(k, (o, e))| (k, json!({ "total": o + e, "ok": o, "err": e })))
        .collect();
    let tool_map: BTreeMap<_, _> = by_tool
        .into_iter()
        .map(|(k, (o, e))| (k, json!({ "total": o + e, "ok": o, "err": e })))
        .collect();

    let out = json!({
        "audit_path": ctx.audit.path(),
        "total": total,
        "ok": ok,
        "err": err,
        "truncated": truncated,
        "by_agent": agent_map,
        "by_tool": tool_map,
        "by_project": by_project
    });
    println!("{}", serde_json::to_string_pretty(&out).unwrap_or_default());
    Ok(())
}

/// Jalankan CLI `--verify-audit`: verifikasi rantai SHA-256 tamper-evident pada `audit.jsonl`.
/// Mengembalikan `true` jika rantai utuh (exit 0) atau `false` jika ada tamper/kerusakan (exit 2).
pub fn run_verify_audit(ctx: &AppContext) -> Result<bool, String> {
    let report = verify_audit_chain(ctx.audit.path())?;
    println!("{}", serde_json::to_string_pretty(&report).unwrap_or_default());
    Ok(report.ok)
}

/// Jalankan CLI `--check-claims <RES...>`: cek konflik claim aktif agen lain.
pub fn run_check_claims(
    ctx: &AppContext,
    args: &[String],
    pos: usize,
    cli_project: Option<&str>,
) -> Result<bool, String> {
    let project = cli_project
        .or(ctx.policy.locked_project.as_deref())
        .ok_or("--check-claims membutuhkan --project <NAME> (atau NOCTIS_PROJECT)")?;
    let agent = flag_val(args, "--agent")
        .or_else(|| std::env::var("NOCTIS_AGENT").ok())
        .unwrap_or_default();
    let targets: Vec<String> = args[pos + 1..]
        .iter()
        .take_while(|a| !a.starts_with("--"))
        .cloned()
        .collect();
    if targets.is_empty() {
        return Err("--check-claims membutuhkan minimal 1 path/resource setelah flag".into());
    }
    let conflicts = ctx.memory.check_claim_conflicts(project, &agent, &targets)?;
    let ok = conflicts.is_empty();
    let out = json!({ "ok": ok, "project": project, "conflicts": conflicts });
    println!("{}", serde_json::to_string(&out).unwrap_or_default());
    Ok(ok)
}

fn pack_cli_records(records: &[MemoryRecord], summary_only: bool, max_bytes: usize) -> Value {
    let now = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0);
    let mut kept = Vec::new();
    let mut used = 64usize;
    let mut omitted = 0usize;
    for rec in records {
        let (stale, age_days) = is_record_stale(rec, now);
        let item = if summary_only {
            json!({
                "key": rec.key, "kind": rec.kind, "version": rec.version,
                "updated_by": rec.updated_by, "age_days": age_days, "stale": stale,
                "preview": truncate_utf8(&rec.content, 120)
            })
        } else {
            let mut val = serde_json::to_value(rec).unwrap_or(Value::Null);
            if let Some(obj) = val.as_object_mut() {
                obj.insert("age_days".into(), json!(age_days));
                obj.insert("stale".into(), json!(stale));
            }
            val
        };
        let sz = serde_json::to_string(&item).map(|s| s.len() + 1).unwrap_or(0);
        if !kept.is_empty() && used + sz > max_bytes {
            omitted += 1;
            continue;
        }
        used += sz;
        kept.push(item);
    }
    if omitted > 0 {
        json!({ "count": kept.len(), "summary_only": summary_only, "truncated": true, "omitted": omitted, "records": kept })
    } else {
        json!({ "count": kept.len(), "summary_only": summary_only, "records": kept })
    }
}

fn flag_val(args: &[String], flag: &str) -> Option<String> {
    args.windows(2).find(|w| w[0] == flag).map(|w| w[1].clone())
}
