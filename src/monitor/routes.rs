use crate::mcp::http_codec::{ParsedHttpRequest, send_json, send_json_with_headers};
use crate::monitor::admin_routes::handle_admin_system_route;
use crate::monitor::api_routes::handle_monitor_api_route;
use crate::monitor::assets::{SECURITY_HEADERS, serve_dashboard_asset};
use crate::monitor::auth_routes::{handle_first_run, handle_login};
use crate::monitor::sessions::{
    MONITOR_COOKIE_NAME, build_session_cookie, extract_cookie, has_forbidden_query_token,
    is_https_forwarded, resolve_monitor_caller,
};
use crate::monitor::setup_flow::public_setup_info;
use crate::monitor::state::MonitorRuntime;
use serde_json::json;
use tokio::net::TcpStream;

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
        let msg = r#"{"error":"token di URL query dilarang; gunakan form login atau Bearer header"}"#;
        send_json(stream, 400, "Bad Request", msg).await?;
        return Ok(true);
    }
    if req.method == "GET" && serve_dashboard_asset(stream, clean_path).await? {
        return Ok(true);
    }
    if req.method == "GET" && clean_path == "/api/monitor/setup/info" {
        let payload = public_setup_info(rt).to_string();
        send_json_with_headers(stream, 200, "OK", SECURITY_HEADERS, &payload).await?;
        return Ok(true);
    }
    if req.method == "POST" && clean_path == "/api/monitor/setup/complete" {
        handle_first_run(stream, req, rt).await?;
        return Ok(true);
    }

    let ctx = rt.current_ctx();
    if ctx.policy.monitor_tokens.is_empty() {
        let msg = r#"{"error":"setup pertama kali diperlukan; buka /monitor untuk menyelesaikan wizard"}"#;
        send_json(stream, 503, "Service Unavailable", msg).await?;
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
        send_json_with_headers(
            stream,
            200,
            "OK",
            &[("Set-Cookie", &c), ("Cache-Control", "no-store")],
            r#"{"ok":true}"#,
        )
        .await?;
        return Ok(true);
    }

    let caller = match resolve_monitor_caller(req, &ctx, &rt.sessions) {
        Ok(c) => c,
        Err((code, msg)) => {
            let reason = if code == 400 {
                "Bad Request"
            } else {
                "Unauthorized"
            };
            send_json(stream, code, reason, &json!({ "error": msg }).to_string()).await?;
            return Ok(true);
        }
    };

    if handle_admin_system_route(stream, req, clean_path, rt, &caller).await? {
        return Ok(true);
    }
    handle_monitor_api_route(stream, req, clean_path, rt, &caller).await
}
