use crate::helpers::auth::MonitorCaller;
use crate::mcp::http_codec::{
    ParsedHttpRequest, send_bytes_with_headers, send_json, send_json_with_headers,
};
use crate::monitor::alerts::notify_alert_async;
use crate::monitor::assets::SECURITY_HEADERS;
use crate::monitor::audit_read::{filter_from_params, parse_query_params, render_prometheus};
use crate::monitor::auth_routes::{send_api, send_err, send_parsed};
use crate::monitor::data::{
    ArchiveMemoryReq, DrainClaimReq, ReleaseClaimReq, UpsertMemoryReq, archive_memory, drain_claim,
    export_memories, force_release_claim, list_claims, search_memories, upsert_memory,
};
use crate::monitor::metrics::build_overview;
use crate::monitor::outputs::{list_outputs, read_output_file};
use crate::monitor::sse::serve_sse_stream;
use crate::monitor::state::MonitorRuntime;
use serde_json::json;
use tokio::net::TcpStream;

/// Router endpoint terautentikasi untuk dashboard monitor (`/api/monitor/*` & `/metrics`).
pub async fn handle_monitor_api_route(
    stream: &mut TcpStream,
    req: &ParsedHttpRequest,
    clean_path: &str,
    rt: &MonitorRuntime,
    caller: &MonitorCaller,
) -> Result<bool, String> {
    let ctx = rt.current_ctx();
    let params = parse_query_params(&req.path);
    match (req.method.as_str(), clean_path) {
        ("GET", "/api/monitor/me") => {
            let body = json!({
                "caller": caller,
                "gateway": env!("CARGO_PKG_NAME"),
                "version": env!("CARGO_PKG_VERSION"),
                "update_enabled": ctx.policy.update_enabled,
            });
            send_json_with_headers(stream, 200, "OK", SECURITY_HEADERS, &body.to_string()).await?;
        }
        ("GET", "/api/monitor/overview") => {
            let running = ctx.browser.is_running().await;
            let filter = filter_from_params(&params);
            let ctx_bg = ctx.clone();
            let caller_bg = caller.clone();
            let ov = tokio::task::spawn_blocking(move || {
                build_overview(&ctx_bg, &caller_bg, &filter, running)
            })
            .await
            .map_err(|e| format!("task overview gagal: {e}"))?;

            if ov.err_calls >= ctx.policy.alert_error_threshold {
                notify_alert_async(
                    ctx.policy.alert_webhook_url.as_deref(),
                    ctx.policy.allow_local_webhook,
                    "error_spike",
                    format!(
                        "Terdeteksi {} error ({:.1}%) pada jendela monitor aktif",
                        ov.err_calls, ov.error_rate_pct
                    ),
                    json!({ "err_calls": ov.err_calls, "total_calls": ov.total_calls }),
                );
            }
            let payload = serde_json::to_string(&ov).unwrap_or_default();
            send_json_with_headers(stream, 200, "OK", SECURITY_HEADERS, &payload).await?;
        }
        ("GET", "/api/monitor/stream") => {
            serve_sse_stream(stream, rt, caller, filter_from_params(&params)).await?;
        }
        ("GET", "/metrics") => {
            let running = ctx.browser.is_running().await;
            let filter = filter_from_params(&params);
            let ctx_bg = ctx.clone();
            let caller_bg = caller.clone();
            let prom = tokio::task::spawn_blocking(move || {
                let ov = build_overview(&ctx_bg, &caller_bg, &filter, running);
                render_prometheus(&ov)
            })
            .await
            .map_err(|e| format!("task metrics gagal: {e}"))?;
            send_bytes_with_headers(
                stream,
                200,
                "OK",
                "text/plain; version=0.0.4; charset=utf-8",
                SECURITY_HEADERS,
                prom.as_bytes(),
            )
            .await?;
        }
        ("GET", "/api/monitor/claims") => {
            let proj = params.get("project").map(String::as_str);
            send_api(stream, list_claims(&ctx, caller, proj)).await?;
        }
        ("POST", "/api/monitor/claims/release") | ("POST", "/api/monitor/claims/break") => {
            send_parsed::<ReleaseClaimReq, _>(stream, &req.body, |r| {
                force_release_claim(&ctx, caller, r)
            })
            .await?;
        }
        ("POST", "/api/monitor/claims/drain") => {
            send_parsed::<DrainClaimReq, _>(stream, &req.body, |r| {
                drain_claim(&ctx, caller, r)
            })
            .await?;
        }
        ("GET", "/api/monitor/memories") => {
            send_api(stream, search_memories(&ctx, caller, &params)).await?;
        }
        ("POST", "/api/monitor/memories/upsert") => {
            send_parsed::<UpsertMemoryReq, _>(stream, &req.body, |r| {
                upsert_memory(&ctx, caller, r)
            })
            .await?;
        }
        ("POST", "/api/monitor/memories/archive") => {
            send_parsed::<ArchiveMemoryReq, _>(stream, &req.body, |r| {
                archive_memory(&ctx, caller, r)
            })
            .await?;
        }
        ("GET", "/api/monitor/export") => {
            let proj = params.get("project").map(String::as_str);
            match export_memories(&ctx, caller, proj) {
                Ok(txt) => {
                    send_bytes_with_headers(
                        stream,
                        200,
                        "OK",
                        "application/json",
                        &[
                            (
                                "Content-Disposition",
                                "attachment; filename=\"noctis-memory-export.json\"",
                            ),
                            ("Cache-Control", "no-store"),
                        ],
                        txt.as_bytes(),
                    )
                    .await?;
                }
                Err(e) => send_err(stream, e).await?,
            }
        }
        ("GET", "/api/monitor/outputs") => {
            let proj = params.get("project").map(String::as_str);
            send_api(stream, list_outputs(&ctx, caller, proj)).await?;
        }
        ("GET", "/api/monitor/outputs/file") => {
            let proj = params.get("project").map(String::as_str).unwrap_or("");
            let rel = params.get("path").map(String::as_str).unwrap_or("");
            match read_output_file(&ctx, caller, proj, rel) {
                Ok((bytes, mime)) => {
                    send_bytes_with_headers(
                        stream,
                        200,
                        "OK",
                        mime,
                        &[
                            ("X-Content-Type-Options", "nosniff"),
                            ("Cache-Control", "no-store"),
                        ],
                        &bytes,
                    )
                    .await?;
                }
                Err(e) => send_err(stream, e).await?,
            }
        }
        ("POST", "/api/monitor/vacuum") => {
            let res = match caller.require_admin("vacuum") {
                Ok(()) => {
                    let mem = ctx.memory.clone();
                    tokio::task::spawn_blocking(move || mem.vacuum())
                        .await
                        .map_err(|e| format!("task vacuum gagal: {e}"))
                        .and_then(|inner| inner)
                        .map(|(m, c)| json!({ "expired_memories": m, "expired_claims": c }))
                }
                Err(e) => Err(e),
            };
            send_api(stream, res).await?;
        }
        ("POST", "/api/monitor/browser/shutdown") => {
            match caller.require_admin("browser_shutdown") {
                Ok(()) => {
                    ctx.browser.shutdown().await;
                    send_json(stream, 200, "OK", r#"{"ok":true}"#).await?;
                }
                Err(e) => {
                    send_json(stream, 403, "Forbidden", &json!({ "error": e }).to_string()).await?;
                }
            }
        }
        _ => return Ok(false),
    }
    Ok(true)
}
