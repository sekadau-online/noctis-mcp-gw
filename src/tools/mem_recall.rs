use crate::helpers::auth::CallerContext;
use crate::mcp::protocol::{ToolDef, ToolResult};
use crate::mcp::registry::{AppContext, BoxFuture, Tool};
use crate::memory::schema::VALID_KINDS;
use serde::Deserialize;
use serde_json::{Value, json};

#[derive(Deserialize)]
struct MemRecallArgs {
    project: Option<String>,
    kind: Option<String>,
    query: Option<String>,
    limit: Option<usize>,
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
                    "limit": { "type": "integer", "minimum": 1, "maximum": 30 }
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
            ToolResult::text(
                serde_json::to_string_pretty(&json!({
                    "count": records.len(),
                    "records": records
                }))
                .unwrap_or_default(),
            )
        })
    }
}
