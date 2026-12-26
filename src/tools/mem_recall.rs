use crate::helpers::auth::CallerContext;
use crate::helpers::text_budget::truncate_utf8;
use crate::mcp::protocol::{ToolDef, ToolResult};
use crate::mcp::registry::{AppContext, BoxFuture, Tool};
use crate::memory::lint::is_record_stale;
use crate::memory::schema::{MemoryRecord, VALID_KINDS};
use serde::Deserialize;
use serde_json::{Value, json};
use std::time::{SystemTime, UNIX_EPOCH};

#[derive(Deserialize)]
struct MemRecallArgs {
    project: Option<String>,
    kind: Option<String>,
    query: Option<String>,
    #[serde(default)]
    keys: Vec<String>,
    limit: Option<usize>,
    summary_only: Option<bool>,
}

pub struct MemRecallTool;

impl Tool for MemRecallTool {
    fn def(&self) -> ToolDef {
        ToolDef {
            name: "mem_recall".into(),
            description: "Cari memori konteks aktif lewat SQLite FTS5 (BM25), ambil kunci presisi (keys=[...]), atau sapu ringkasan terbaru per proyek dengan indikator kesegaran (stale/age_days).".into(),
            input_schema: json!({
                "type": "object",
                "properties": {
                    "project": { "type": "string", "description": "Filter nama proyek (opsional)" },
                    "kind": { "type": "string", "enum": VALID_KINDS, "description": "Filter jenis memori (opsional)" },
                    "query": { "type": "string", "description": "Kata kunci pencarian FTS5; kosongkan untuk mengambil entri terbaru" },
                    "keys": { "type": "array", "items": { "type": "string" }, "description": "Daftar kunci exact yang ingin dibaca langsung tanpa tebakan FTS5 (maks 30)" },
                    "limit": { "type": "integer", "minimum": 1, "maximum": 30 },
                    "summary_only": { "type": "boolean", "description": "Mode hemat token (cuplikan 160 byte). Default true bila query & keys kosong; false bila query atau keys diisi" }
                }
            }),
        }
    }

    fn run<'a>(
        &'a self,
        args: Value,
        ctx: &'a AppContext,
        caller: &'a CallerContext,
    ) -> BoxFuture<'a, ToolResult> {
        Box::pin(async move {
            let input: MemRecallArgs = match serde_json::from_value(args) {
                Ok(v) => v,
                Err(e) => return ToolResult::error(format!("argumen mem_recall tidak valid: {e}")),
            };
            let project = match ctx.policy.resolve_project(input.project.as_deref(), caller) {
                Ok(p) => p,
                Err(e) => return ToolResult::error(e),
            };
            let clean_keys: Vec<String> = input
                .keys
                .into_iter()
                .map(|k| k.trim().to_string())
                .filter(|k| !k.is_empty())
                .collect();
            let has_query = input.query.as_deref().map(str::trim).is_some_and(|s| !s.is_empty());
            let has_keys = !clean_keys.is_empty();
            let summary_only = input.summary_only.unwrap_or(!has_query && !has_keys);

            let records = if has_keys {
                let lim = input.limit.unwrap_or(clean_keys.len()).clamp(1, 30);
                match ctx.memory.recall_by_keys(
                    project.as_deref(),
                    input.kind.as_deref(),
                    &clean_keys,
                    lim,
                ) {
                    Ok(r) => r,
                    Err(e) => return ToolResult::error(e),
                }
            } else {
                let lim = input
                    .limit
                    .unwrap_or(ctx.policy.max_memory_results)
                    .min(ctx.policy.max_memory_results);
                match ctx.memory.recall(
                    project.as_deref(),
                    input.kind.as_deref(),
                    input.query.as_deref(),
                    lim,
                ) {
                    Ok(r) => r,
                    Err(e) => return ToolResult::error(e),
                }
            };

            let payload = pack_records_within_budget(
                &records,
                summary_only,
                ctx.policy.max_text_bytes.saturating_sub(128).max(512),
            );
            ToolResult::text(serde_json::to_string(&payload).unwrap_or_default())
        })
    }
}

fn pack_records_within_budget(records: &[MemoryRecord], summary_only: bool, max_bytes: usize) -> Value {
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0);
    let mut kept = Vec::new();
    let mut used = 64usize;
    let mut omitted = 0usize;
    for rec in records {
        let (stale, age_days) = is_record_stale(rec, now);
        let item = if summary_only {
            json!({
                "project": rec.project, "key": rec.key, "kind": rec.kind,
                "version": rec.version, "updated_by": rec.updated_by, "updated_at": rec.updated_at,
                "expires_at": rec.expires_at, "age_days": age_days, "stale": stale,
                "preview": truncate_utf8(&rec.content, 160)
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
