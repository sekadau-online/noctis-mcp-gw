use crate::helpers::auth::CallerContext;
use crate::helpers::text_budget::truncate_utf8;
use crate::mcp::protocol::{ToolDef, ToolResult};
use crate::mcp::registry::{AppContext, BoxFuture, Tool};
use crate::memory::schema::{MemoryRecord, VALID_KINDS};
use serde::Deserialize;
use serde_json::{Value, json};

#[derive(Deserialize)]
struct MemRecallArgs {
    project: Option<String>,
    kind: Option<String>,
    query: Option<String>,
    limit: Option<usize>,
    #[serde(default)]
    summary_only: bool,
}

pub struct MemRecallTool;

impl Tool for MemRecallTool {
    fn def(&self) -> ToolDef {
        ToolDef {
            name: "mem_recall".into(),
            description: "Cari memori konteks aktif lewat SQLite FTS5 (BM25) atau ambil checkpoint/keputusan terbaru per proyek untuk mencegah halusinasi saat konteks terbatas.".into(),
            input_schema: json!({
                "type": "object",
                "properties": {
                    "project": { "type": "string", "description": "Filter nama proyek (opsional)" },
                    "kind": { "type": "string", "enum": VALID_KINDS, "description": "Filter jenis memori (opsional)" },
                    "query": { "type": "string", "description": "Kata kunci pencarian FTS5; kosongkan untuk mengambil entri terbaru" },
                    "limit": { "type": "integer", "minimum": 1, "maximum": 30 },
                    "summary_only": { "type": "boolean", "default": false, "description": "Mode hemat token: kembalikan daftar key + cuplikan singkat (160 byte) tanpa konten penuh" }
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
            let limit = input
                .limit
                .unwrap_or(ctx.policy.max_memory_results)
                .min(ctx.policy.max_memory_results);
            let records = match ctx.memory.recall(
                project.as_deref(),
                input.kind.as_deref(),
                input.query.as_deref(),
                limit,
            ) {
                Ok(r) => r,
                Err(e) => return ToolResult::error(e),
            };
            let payload = pack_records_within_budget(
                &records,
                input.summary_only,
                ctx.policy.max_text_bytes.saturating_sub(128).max(512),
            );
            ToolResult::text(serde_json::to_string(&payload).unwrap_or_default())
        })
    }
}

fn pack_records_within_budget(records: &[MemoryRecord], summary_only: bool, max_bytes: usize) -> Value {
    let mut kept = Vec::new();
    let mut used = 64usize;
    let mut omitted = 0usize;
    for rec in records {
        let item = if summary_only {
            json!({
                "project": rec.project, "key": rec.key, "kind": rec.kind,
                "version": rec.version, "updated_by": rec.updated_by, "updated_at": rec.updated_at,
                "expires_at": rec.expires_at, "preview": truncate_utf8(&rec.content, 160)
            })
        } else {
            serde_json::to_value(rec).unwrap_or(Value::Null)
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
        json!({ "count": kept.len(), "truncated": true, "omitted": omitted, "records": kept })
    } else {
        json!({ "count": kept.len(), "records": kept })
    }
}
