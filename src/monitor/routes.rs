use crate::helpers::auth::authenticate_monitor_token;
use crate::mcp::http_codec::{
    ParsedHttpRequest, send_bytes_with_headers, send_json, send_json_with_headers,
    send_rate_limited,
};
use crate::monitor::admin_routes::handle_admin_system_route;
use crate::monitor::alerts::notify_alert_async;
use crate::monitor::assets::{SECURITY_HEADERS, serve_dashboard_asset};
use crate::monitor::audit_read::{filter_from_params, parse_query_params, render_prometheus};
use crate::monitor::data::{
    ArchiveMemoryReq, DrainClaimReq, ReleaseClaimReq, UpsertMemoryReq, archive_memory, drain_claim,
    export_memories, force_release_claim, list_claims, search_memories, upsert_memory,
};
use crate::monitor::metrics::build_overview;
use crate::monitor::outputs::{list_outputs, read_output_file};
use crate::monitor::sessions::{
    MONITOR_COOKIE_NAME, build_session_cookie, extract_cookie, has_forbidden_query_token,
    is_https_forwarded, resolve_monitor_caller,
};
use crate::monitor::setup_flow::{FirstRunSetupReq, complete_first_run, public_setup_info};
use crate::monitor::sse::serve_sse_stream;
use crate::monitor::state::MonitorRuntime;
use serde::Deserialize;
use serde_json::json;
use tokio::net::TcpStream;

#[derive(Deserialize)]
struct LoginReq {
    token: String,
}

/// Tangani semua rute monitor (`/monitor`, `/monitor/login`, `/api/monitor/*`, `/metrics`).
pub async fn handle_monitor_request(
    stream: &mut TcpStream,
    req: &ParsedHttpRequest,
    clean_path: &str,
    rt: &MonitorRuntime,
) -> Result<bool, String> {
    let is_mon = clean_path == "/"
        || clean_path == "/favicon.ico"
        || clean_path == "/monitor"
        || clean_path.starts_with("/monitor/")
        || clean_path.starts_with("/assets/")
        || clean_path.starts_with("/api/monitor")
        || clean_path == "/metrics";
    if !is_mon {
        return Ok(false);
    }
    if has_forbidden_query_token(&req.path) {
        send_json(stream, 400, "Bad Request", r#"{"error":"token di URL query dilarang; gunakan form login atau Bearer header"}"#).await?;
        return Ok(true);
    }
    if req.method == "GET" && serve_dashboard_asset(stream, clean_path).await? {
        return Ok(true);
    }
    if req.method == "GET" && clean_path == "/api/monitor/setup/info" {
        send_json_with_headers(stream, 200, "OK", SECURITY_HEADERS, &public_setup_info(rt).to_string()).await?;
        return Ok(true);
    }
    if req.method == "POST" && clean_path == "/api/monitor/setup/complete" {
        handle_first_run(stream, req, rt).await?;
        return Ok(true);
    }

    let ctx = rt.current_ctx();
    if ctx.policy.monitor_tokens.is_empty() {
        send_json(stream, 503, "Service Unavailable", r#"{"error":"setup pertama kali diperlukan; buka /monitor untuk menyelesaikan wizard"}"#).await?;
        return Ok(true);
    }
    if req.method == "POST" && clean_path == "/monitor/login" {
        handle_login(stream, req, rt).await?;
        return Ok(true);
    }
    if req.method == "POST" && clean_path == "/monitor/logout" {
        if let Some(sid) = extract_cookie(req.cookie_header.as_deref(), MONITOR_COOKIE_NAME) {
            rt.sessions.revoke(sid);
        }
        let c = build_session_cookie("", is_https_forwarded(req), true);
        send_json_with_headers(stream, 200, "OK", &[("Set-Cookie", &c), ("Cache-Control", "no-store")], r#"{"ok":true}"#).await?;
        return Ok(true);
    }

    let caller = match resolve_monitor_caller(req, &ctx, &rt.sessions) {
        Ok(c) => c,
        Err((code, msg)) => {
            let reason = if code == 400 { "Bad Request" } else { "Unauthorized" };
            send_json(stream, code, reason, &json!({ "error": msg }).to_string()).await?;
            return Ok(true);
        }
    };

    if handle_admin_system_route(stream, req, clean_path, rt, &caller).await? {
        return Ok(true);
    }

    let params = parse_query_params(&req.path);
    match (req.method.as_str(), clean_path) {
        ("GET", "/api/monitor/me") => {
            let body = json!({ "caller": caller, "gateway": env!("CARGO_PKG_NAME"), "version": env!("CARGO_PKG_VERSION"), "update_enabled": ctx.policy.update_enabled });
            send_json_with_headers(stream, 200, "OK", SECURITY_HEADERS, &body.to_string()).await?;
        }
        ("GET", "/api/monitor/overview") => {
            let running = ctx.browser.is_running().await;
            let ov = build_overview(&ctx, &caller, &filter_from_params(&params), running);
            if ov.err_calls >= ctx.policy.alert_error_threshold {
                notify_alert_async(
                    ctx.policy.alert_webhook_url.as_deref(),
                    "error_spike",
                    format!("Terdeteksi {} error ({:.1}%) pada jendela monitor aktif", ov.err_calls, ov.error_rate_pct),
                    json!({ "err_calls": ov.err_calls, "total_calls": ov.total_calls }),
                );
            }
            send_json_with_headers(stream, 200, "OK", SECURITY_HEADERS, &serde_json::to_string(&ov).unwrap_or_default()).await?;
        }
        ("GET", "/api/monitor/stream") => {
            serve_sse_stream(stream, rt, &caller, filter_from_params(&params)).await?;
        }
        ("GET", "/metrics") => {
            let running = ctx.browser.is_running().await;
            let ov = build_overview(&ctx, &caller, &filter_from_params(&params), running);
            send_bytes_with_headers(stream, 200, "OK", "text/plain; version=0.0.4; charset=utf-8", SECURITY_HEADERS, render_prometheus(&ov).as_bytes()).await?;
        }
        ("GET", "/api/monitor/claims") => send_api(stream, list_claims(&ctx, &caller, params.get("project").map(String::as_str))).await?,
        ("POST", "/api/monitor/claims/release") | ("POST", "/api/monitor/claims/break") => {
            send_parsed::<ReleaseClaimReq, _>(stream, &req.body, |r| force_release_claim(&ctx, &caller, r)).await?
        }
        ("POST", "/api/monitor/claims/drain") => send_parsed::<DrainClaimReq, _>(stream, &req.body, |r| drain_claim(&ctx, &caller, r)).await?,
        ("GET", "/api/monitor/memories") => send_api(stream, search_memories(&ctx, &caller, &params)).await?,
        ("POST", "/api/monitor/memories/upsert") => send_parsed::<UpsertMemoryReq, _>(stream, &req.body, |r| upsert_memory(&ctx, &caller, r)).await?,
        ("POST", "/api/monitor/memories/archive") => send_parsed::<ArchiveMemoryReq, _>(stream, &req.body, |r| archive_memory(&ctx, &caller, r)).await?,
        ("GET", "/api/monitor/export") => match export_memories(&ctx, &caller, params.get("project").map(String::as_str)) {
            Ok(txt) => send_bytes_with_headers(stream, 200, "OK", "application/json", &[("Content-Disposition", "attachment; filename=\"noctis-memory-export.json\""), ("Cache-Control", "no-store")], txt.as_bytes()).await?,
            Err(e) => send_err(stream, e).await?,
        },
        ("GET", "/api/monitor/outputs") => send_api(stream, list_outputs(&ctx, &caller, params.get("project").map(String::as_str))).await?,
        ("GET", "/api/monitor/outputs/file") => {
            let proj = params.get("project").map(String::as_str).unwrap_or("");
            let rel = params.get("path").map(String::as_str).unwrap_or("");
            match read_output_file(&ctx, &caller, proj, rel) {
                Ok((bytes, mime)) => send_bytes_with_headers(stream, 200, "OK", mime, &[("X-Content-Type-Options", "nosniff"), ("Cache-Control", "no-store")], &bytes).await?,
                Err(e) => send_err(stream, e).await?,
            }
        }
        ("POST", "/api/monitor/vacuum") => send_api(stream, caller.require_admin("vacuum").and_then(|_| ctx.memory.vacuum().map(|(m, c)| json!({ "expired_memories": m, "expired_claims": c })))).await?,
        ("POST", "/api/monitor/browser/shutdown") => match caller.require_admin("browser_shutdown") {
            Ok(()) => { ctx.browser.shutdown().await; send_json(stream, 200, "OK", r#"{"ok":true}"#).await?; }
            Err(e) => send_json(stream, 403, "Forbidden", &json!({ "error": e }).to_string()).await?,
        },
        _ => return Ok(false),
    }
    Ok(true)
}

async fn handle_first_run(stream: &mut TcpStream, req: &ParsedHttpRequest, rt: &MonitorRuntime) -> Result<(), String> {
    let ctx = rt.current_ctx();
    if let Err(retry) = ctx.rate_limiter.check("__monitor_setup__") {
        return send_rate_limited(stream, retry).await;
    }
    let body: FirstRunSetupReq = match serde_json::from_slice(&req.body) {
        Ok(b) => b,
        Err(e) => return send_json(stream, 400, "Bad Request", &json!({ "error": format!("JSON tidak valid: {e}") }).to_string()).await,
    };
    match complete_first_run(rt, body) {
        Ok((caller, payload)) => {
            let sid = rt.sessions.create(caller);
            let cookie = build_session_cookie(&sid, is_https_forwarded(req), false);
            send_json_with_headers(stream, 200, "OK", &[("Set-Cookie", &cookie), ("Cache-Control", "no-store")], &payload.to_string()).await
        }
        Err(e) => {
            let (code, reason) = if e.contains("kode setup") { (401, "Unauthorized") } else if e.contains("terkunci") { (409, "Conflict") } else { (400, "Bad Request") };
            send_json(stream, code, reason, &json!({ "error": e }).to_string()).await
        }
    }
}

async fn handle_login(stream: &mut TcpStream, req: &ParsedHttpRequest, rt: &MonitorRuntime) -> Result<(), String> {
    let ctx = rt.current_ctx();
    if let Err(retry) = ctx.rate_limiter.check("__monitor_login__") {
        return send_rate_limited(stream, retry).await;
    }
    let body: LoginReq = match serde_json::from_slice(&req.body) {
        Ok(b) => b,
        Err(_) => return send_json(stream, 400, "Bad Request", r#"{"error":"format body login harus {\"token\":\"...\"}"}"#).await,
    };
    match authenticate_monitor_token(&body.token, &ctx.policy.monitor_tokens) {
        Ok(caller) => {
            let sid = rt.sessions.create(caller.clone());
            let cookie = build_session_cookie(&sid, is_https_forwarded(req), false);
            ctx.audit.record_ctx("monitor_login", Some(&caller.agent_id), None, &json!({}), true, 0, "login dashboard berhasil");
            send_json_with_headers(stream, 200, "OK", &[("Set-Cookie", &cookie), ("Cache-Control", "no-store")], &json!({ "ok": true, "caller": caller }).to_string()).await
        }
        Err(msg) => {
            ctx.audit.record_ctx("monitor_login", None, None, &json!({}), false, 0, &msg);
            notify_alert_async(ctx.policy.alert_webhook_url.as_deref(), "monitor_login_failed", msg.clone(), json!({ "path": "/monitor/login" }));
            send_json(stream, 401, "Unauthorized", &json!({ "error": msg }).to_string()).await
        }
    }
}

async fn send_parsed<T: serde::de::DeserializeOwned, F: FnOnce(T) -> Result<serde_json::Value, String>>(
    stream: &mut TcpStream,
    body: &[u8],
    f: F,
) -> Result<(), String> {
    match serde_json::from_slice::<T>(body) {
        Ok(r) => send_api(stream, f(r)).await,
        Err(e) => send_json(stream, 400, "Bad Request", &json!({ "error": format!("JSON tidak valid: {e}") }).to_string()).await,
    }
}

async fn send_api(stream: &mut TcpStream, res: Result<serde_json::Value, String>) -> Result<(), String> {
    match res {
        Ok(v) => send_json_with_headers(stream, 200, "OK", SECURITY_HEADERS, &v.to_string()).await,
        Err(e) => send_err(stream, e).await,
    }
}

async fn send_err(stream: &mut TcpStream, err: String) -> Result<(), String> {
    let (code, reason) = if err.contains("akses") && err.contains("ditolak") {
        (403, "Forbidden")
    } else if err.contains("CAS_CONFLICT") || err.contains("409") || err.contains("konflik versi") {
        (409, "Conflict")
    } else if err.contains("tidak ditemukan") {
        (404, "Not Found")
    } else {
        (400, "Bad Request")
    };
    send_json(stream, code, reason, &json!({ "error": err }).to_string()).await
}
