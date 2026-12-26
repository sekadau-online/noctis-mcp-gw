use crate::helpers::auth::authenticate_monitor_token;
use crate::mcp::http_codec::{
    ParsedHttpRequest, send_json, send_json_with_headers, send_rate_limited,
};
use crate::monitor::alerts::notify_alert_async;
use crate::monitor::assets::SECURITY_HEADERS;
use crate::monitor::sessions::{build_session_cookie, is_https_forwarded};
use crate::monitor::setup_flow::{FirstRunSetupReq, complete_first_run};
use crate::monitor::state::MonitorRuntime;
use serde::Deserialize;
use serde_json::json;
use tokio::net::TcpStream;

#[derive(Deserialize)]
struct LoginReq {
    token: String,
}

/// Tangani `POST /api/monitor/setup/complete` dengan rate-limit per IP.
pub async fn handle_first_run(
    stream: &mut TcpStream,
    req: &ParsedHttpRequest,
    rt: &MonitorRuntime,
) -> Result<(), String> {
    let peer_key = format!("setup:{}", req.peer_ip.as_deref().unwrap_or("unknown"));
    if let Err(retry) = rt.login_limiter.check(&peer_key) {
        return send_rate_limited(stream, retry).await;
    }
    let body: FirstRunSetupReq = match serde_json::from_slice(&req.body) {
        Ok(b) => b,
        Err(e) => {
            let err = json!({ "error": format!("JSON tidak valid: {e}") });
            return send_json(stream, 400, "Bad Request", &err.to_string()).await;
        }
    };
    match complete_first_run(rt, body) {
        Ok((caller, payload)) => {
            let sid = match rt.sessions.create(caller) {
                Ok(s) => s,
                Err(e) => {
                    return send_json(stream, 503, "Service Unavailable", &json!({ "error": e }).to_string()).await;
                }
            };
            let cookie = build_session_cookie(&sid, is_https_forwarded(req), false);
            send_json_with_headers(
                stream,
                200,
                "OK",
                &[("Set-Cookie", &cookie), ("Cache-Control", "no-store")],
                &payload.to_string(),
            )
            .await
        }
        Err(e) => {
            let (code, reason) = if e.contains("kode setup") {
                (401, "Unauthorized")
            } else if e.contains("terkunci") {
                (409, "Conflict")
            } else {
                (400, "Bad Request")
            };
            send_json(stream, code, reason, &json!({ "error": e }).to_string()).await
        }
    }
}

/// Tangani `POST /monitor/login` dengan rate-limit ketat per IP & notifikasi alert bila gagal.
pub async fn handle_login(
    stream: &mut TcpStream,
    req: &ParsedHttpRequest,
    rt: &MonitorRuntime,
) -> Result<(), String> {
    let ctx = rt.current_ctx();
    let peer_key = format!("login:{}", req.peer_ip.as_deref().unwrap_or("unknown"));
    if let Err(retry) = rt.login_limiter.check(&peer_key) {
        return send_rate_limited(stream, retry).await;
    }
    let body: LoginReq = match serde_json::from_slice(&req.body) {
        Ok(b) => b,
        Err(_) => {
            return send_json(
                stream,
                400,
                "Bad Request",
                r#"{"error":"format body login harus {\"token\":\"...\"}"}"#,
            )
            .await;
        }
    };
    match authenticate_monitor_token(&body.token, &ctx.policy.monitor_tokens) {
        Ok(caller) => {
            let sid = match rt.sessions.create(caller.clone()) {
                Ok(s) => s,
                Err(e) => {
                    return send_json(stream, 503, "Service Unavailable", &json!({ "error": e }).to_string()).await;
                }
            };
            let cookie = build_session_cookie(&sid, is_https_forwarded(req), false);
            ctx.audit.record_ctx(
                "monitor_login",
                Some(&caller.agent_id),
                None,
                &json!({}),
                true,
                0,
                "login dashboard berhasil",
            );
            let body = json!({ "ok": true, "caller": caller });
            send_json_with_headers(
                stream,
                200,
                "OK",
                &[("Set-Cookie", &cookie), ("Cache-Control", "no-store")],
                &body.to_string(),
            )
            .await
        }
        Err(msg) => {
            ctx.audit.record_ctx(
                "monitor_login",
                None,
                None,
                &json!({}),
                false,
                0,
                &msg,
            );
            notify_alert_async(
                ctx.policy.alert_webhook_url.as_deref(),
                ctx.policy.allow_local_webhook,
                "monitor_login_failed",
                msg.clone(),
                json!({ "path": "/monitor/login" }),
            );
            send_json(stream, 401, "Unauthorized", &json!({ "error": msg }).to_string()).await
        }
    }
}

/// Parse body JSON request monitor lalu jalankan handler API.
pub async fn send_parsed<T, F>(stream: &mut TcpStream, body: &[u8], f: F) -> Result<(), String>
where
    T: serde::de::DeserializeOwned,
    F: FnOnce(T) -> Result<serde_json::Value, String>,
{
    match serde_json::from_slice::<T>(body) {
        Ok(r) => send_api(stream, f(r)).await,
        Err(e) => {
            let err = json!({ "error": format!("JSON tidak valid: {e}") });
            send_json(stream, 400, "Bad Request", &err.to_string()).await
        }
    }
}

/// Kirim hasil JSON API dengan header keamanan standar monitor.
pub async fn send_api(
    stream: &mut TcpStream,
    res: Result<serde_json::Value, String>,
) -> Result<(), String> {
    match res {
        Ok(v) => send_json_with_headers(stream, 200, "OK", SECURITY_HEADERS, &v.to_string()).await,
        Err(e) => send_err(stream, e).await,
    }
}

/// Petakan pesan error domain menjadi HTTP status code yang sesuai (`403`/`404`/`409`/`400`).
pub async fn send_err(stream: &mut TcpStream, err: String) -> Result<(), String> {
    let (code, reason) = if err.contains("akses") && err.contains("ditolak") {
        (403, "Forbidden")
    } else if err.contains("CAS_CONFLICT")
        || err.contains("409")
        || err.contains("konflik versi")
    {
        (409, "Conflict")
    } else if err.contains("tidak ditemukan") {
        (404, "Not Found")
    } else {
        (400, "Bad Request")
    };
    send_json(stream, code, reason, &json!({ "error": err }).to_string()).await
}
