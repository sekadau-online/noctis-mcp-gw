use crate::helpers::auth::CallerContext;
use crate::helpers::text_budget::truncate_utf8;
use crate::mcp::protocol::{
    ContentBlock, JsonRpcRequest, JsonRpcResponse, PROTOCOL_VERSION, ToolResult,
};
use crate::mcp::registry::{AppContext, ToolRegistry};
use serde_json::{Value, json};
use std::time::Instant;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};

/// Jalankan server MCP newline-delimited JSON-RPC 2.0 di atas `stdin`/`stdout`.
pub async fn run_stdio(
    registry: &ToolRegistry,
    ctx: &AppContext,
    caller: &CallerContext,
) -> Result<(), String> {
    let mut lines = BufReader::new(tokio::io::stdin()).lines();
    let mut stdout = tokio::io::stdout();

    while let Some(line) = lines
        .next_line()
        .await
        .map_err(|e| format!("gagal baca stdin: {e}"))?
    {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let req: JsonRpcRequest = match serde_json::from_str(trimmed) {
            Ok(r) => r,
            Err(e) => {
                let err = JsonRpcResponse::err(Value::Null, -32700, format!("JSON tidak valid: {e}"));
                write_response(&mut stdout, &err).await?;
                continue;
            }
        };
        if let Some(resp) = handle_request(req, registry, ctx, caller).await {
            write_response(&mut stdout, &resp).await?;
        }
    }
    if let Some(ref sid) = caller.session_id {
        let _ = ctx.memory.claim_release_by_session(&caller.agent_id, sid);
    }
    ctx.browser.shutdown().await;
    Ok(())
}

/// Router 1 request JSON-RPC (dipakai bersama oleh transport `stdio` dan Streamable HTTP `/mcp`).
pub async fn handle_request(
    req: JsonRpcRequest,
    registry: &ToolRegistry,
    ctx: &AppContext,
    caller: &CallerContext,
) -> Option<JsonRpcResponse> {
    let id = req.id?;
    let resp = match req.method.as_str() {
        "initialize" => JsonRpcResponse::ok(
            id,
            json!({
                "protocolVersion": PROTOCOL_VERSION,
                "capabilities": { "tools": {} },
                "serverInfo": {
                    "name": env!("CARGO_PKG_NAME"),
                    "version": env!("CARGO_PKG_VERSION")
                }
            }),
        ),
        "ping" => JsonRpcResponse::ok(id, json!({})),
        "tools/list" => JsonRpcResponse::ok(id, json!({ "tools": registry.definitions() })),
        "tools/call" => {
            let name = req.params.get("name").and_then(Value::as_str).unwrap_or("");
            let args = req.params.get("arguments").cloned().unwrap_or_else(|| json!({}));
            let started = Instant::now();
            match registry.call(name, args.clone(), ctx, caller).await {
                Some(mut result) => {
                    let (resp_bytes, truncated) = enforce_text_budget(&mut result, ctx.policy.max_text_bytes);
                    let summary = format!("[{}] {}", caller.agent_id, first_text_preview(&result));
                    let project = args
                        .get("project")
                        .and_then(Value::as_str)
                        .or(ctx.policy.locked_project.as_deref());
                    ctx.audit.record_full(
                        name,
                        Some(&caller.agent_id),
                        project,
                        &args,
                        !result.is_error,
                        started.elapsed().as_millis(),
                        Some(resp_bytes),
                        Some(truncated),
                        &summary,
                    );
                    JsonRpcResponse::ok(id, serde_json::to_value(result).unwrap_or(Value::Null))
                }
                None => JsonRpcResponse::err(id, -32601, format!("tool '{name}' tidak dikenal")),
            }
        }
        other => JsonRpcResponse::err(id, -32601, format!("metode '{other}' tidak didukung")),
    };
    Some(resp)
}

fn enforce_text_budget(res: &mut ToolResult, max_bytes: usize) -> (usize, bool) {
    let mut total_bytes = 0usize;
    let mut truncated = false;
    for block in &mut res.content {
        match block {
            ContentBlock::Text { text } => {
                if text.len() > max_bytes {
                    *text = truncate_utf8(text, max_bytes);
                    truncated = true;
                }
                total_bytes = total_bytes.saturating_add(text.len());
            }
            ContentBlock::Image { data, .. } => {
                total_bytes = total_bytes.saturating_add(data.len());
            }
        }
    }
    (total_bytes, truncated)
}

fn first_text_preview(res: &ToolResult) -> String {
    res.content
        .iter()
        .find_map(|c| match c {
            ContentBlock::Text { text } => {
                Some(text.lines().next().unwrap_or("").chars().take(120).collect())
            }
            ContentBlock::Image { .. } => None,
        })
        .unwrap_or_default()
}

async fn write_response(
    stdout: &mut tokio::io::Stdout,
    resp: &JsonRpcResponse,
) -> Result<(), String> {
    let line = serde_json::to_string(resp).map_err(|e| format!("gagal serialize JSON: {e}"))?;
    stdout
        .write_all(format!("{line}\n").as_bytes())
        .await
        .map_err(|e| format!("gagal tulis stdout: {e}"))?;
    stdout.flush().await.map_err(|e| format!("gagal flush stdout: {e}"))
}
