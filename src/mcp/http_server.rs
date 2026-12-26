use crate::helpers::auth::{authenticate_bearer, sha256_hex};
use crate::mcp::http_codec::{
    read_http_request, send_empty, send_json, send_json_with_headers, send_rate_limited,
};
use crate::mcp::protocol::JsonRpcRequest;
use crate::mcp::registry::{AppContext, ToolRegistry};
use crate::mcp::server::handle_request;
use crate::monitor::routes::handle_monitor_request;
use crate::monitor::state::MonitorRuntime;
use serde_json::json;
use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use tokio::net::{TcpListener, TcpStream};
use url::Url;

static SESSION_SEQ: AtomicU64 = AtomicU64::new(1);
const SESSION_IDLE_TTL: Duration = Duration::from_secs(3_600);

type SessionMap = HashMap<String, (String, Instant)>;

/// Jalankan Streamable HTTP daemon (`/mcp` + `/health`) dengan Bearer auth wajib,
/// proteksi DNS-rebinding (`Origin`), `Mcp-Session-Id`, rate-limit, & graceful shutdown.
pub async fn run_http(
    bind_addr: &str,
    registry: Arc<ToolRegistry>,
    ctx: AppContext,
) -> Result<(), String> {
    if ctx.policy.auth_tokens.is_empty() {
        return Err(
            "mode --http ditolak (fail-closed): isi minimal 1 entri 'auth_tokens' pada policy.json"
                .into(),
        );
    }
    let listener = TcpListener::bind(bind_addr)
        .await
        .map_err(|e| format!("gagal bind HTTP daemon di {bind_addr}: {e}"))?;
    eprintln!(
        "noctis-mcp-gw HTTP daemon aktif di http://{bind_addr}/mcp (tokens={})",
        ctx.policy.auth_tokens.len()
    );

    ctx.memory.spawn_auto_purge(ctx.policy.auto_purge_interval_secs);
    let browser = ctx.browser.clone();
    tokio::select! {
        res = serve_listener(listener, registry, ctx) => res?,
        _ = shutdown_signal() => {
            eprintln!("menerima sinyal berhenti, mematikan Chromium pool dengan bersih...");
        }
    }
    browser.shutdown().await;
    Ok(())
}

/// Loop accept koneksi (dipisah supaya dapat diuji langsung dengan `TcpListener::bind("127.0.0.1:0")`).
pub async fn serve_listener(
    listener: TcpListener,
    registry: Arc<ToolRegistry>,
    ctx: AppContext,
) -> Result<(), String> {
    let sessions: Arc<Mutex<SessionMap>> = Arc::new(Mutex::new(HashMap::new()));
    let (mon_rt, _) = MonitorRuntime::from_context(ctx.clone(), None, false);
    loop {
        let (stream, _) = listener
            .accept()
            .await
            .map_err(|e| format!("accept error: {e}"))?;
        let reg = Arc::clone(&registry);
        let app = ctx.clone();
        let sess = Arc::clone(&sessions);
        let mrt = mon_rt.clone();
        tokio::spawn(async move {
            let _ = handle_connection(stream, &reg, &app, &sess, &mrt).await;
        });
    }
}

async fn handle_connection(
    mut stream: TcpStream,
    registry: &ToolRegistry,
    ctx: &AppContext,
    sessions: &Mutex<SessionMap>,
    mon_rt: &MonitorRuntime,
) -> Result<(), String> {
    let Some(req) = read_http_request(&mut stream).await? else {
        return Ok(());
    };
    let clean_path = req.path.split('?').next().unwrap_or(&req.path);

    // Proteksi DNS-rebinding: bila header Origin hadir, wajib localhost/127.0.0.1/[::1].
    if let Some(ref orig) = req.origin_header
        && !is_allowed_origin(orig, &ctx.policy.allowed_hosts) {
            ctx.audit.record("http_origin", &json!({"origin": orig}), false, 0, "origin ditolak");
            return send_json(&mut stream, 403, "Forbidden", r#"{"error":"Origin tidak diizinkan"}"#).await;
        }

    if req.method == "GET" && clean_path == "/health" {
        let payload = json!({ "ok": true, "gateway": env!("CARGO_PKG_NAME"), "version": env!("CARGO_PKG_VERSION") });
        return send_json(&mut stream, 200, "OK", &payload.to_string()).await;
    }

    if !ctx.policy.monitor_tokens.is_empty()
        && handle_monitor_request(&mut stream, &req, clean_path, mon_rt).await?
    {
        return Ok(());
    }

    if clean_path != "/mcp" {
        return send_json(&mut stream, 404, "Not Found", r#"{"error":"endpoint tidak ditemukan"}"#).await;
    }
    if req.method != "POST" && req.method != "DELETE" {
        return send_json(&mut stream, 405, "Method Not Allowed", r#"{"error":"gunakan POST atau DELETE /mcp"}"#).await;
    }

    let caller = match authenticate_bearer(req.auth_header.as_deref(), &ctx.policy.auth_tokens) {
        Ok(c) => c,
        Err(msg) => {
            ctx.audit.record("http_auth", &json!({"path": "/mcp"}), false, 0, &msg);
            let err = json!({ "error": msg });
            return send_json(&mut stream, 401, "Unauthorized", &err.to_string()).await;
        }
    };

    if let Err(retry_after) = ctx.rate_limiter.check(&caller.agent_id) {
        ctx.audit.record("http_rate_limit", &json!({"agent": caller.agent_id, "retry_after": retry_after}), false, 0, "rate limit terlampaui");
        return send_rate_limited(&mut stream, retry_after).await;
    }

    if req.method == "DELETE" {
        if let Some(sid) = req.session_id.as_deref() {
            if let Ok(mut map) = sessions.lock() {
                map.remove(sid);
            }
            let _ = ctx.memory.claim_release_by_session(&caller.agent_id, sid);
        }
        return send_empty(&mut stream, 204, "No Content").await;
    }

    let rpc: JsonRpcRequest = match serde_json::from_slice(&req.body) {
        Ok(r) => r,
        Err(e) => {
            let err = json!({ "jsonrpc": "2.0", "id": null, "error": { "code": -32700, "message": format!("JSON tidak valid: {e}") } });
            return send_json(&mut stream, 400, "Bad Request", &err.to_string()).await;
        }
    };

    let is_init = rpc.method == "initialize";
    let caller = if !is_init && let Some(sid) = req.session_id.as_deref() {
        let valid = sessions.lock().ok().is_some_and(|mut map| {
            prune_stale_sessions(&mut map);
            if let Some((owner, seen)) = map.get_mut(sid)
                && owner == &caller.agent_id
            {
                *seen = Instant::now();
                true
            } else {
                false
            }
        });
        if !valid {
            return send_json(&mut stream, 404, "Not Found", r#"{"error":"Mcp-Session-Id tidak valid atau sudah kadaluwarsa"}"#).await;
        }
        caller.with_session(Some(sid.to_string()))
    } else {
        caller
    };

    match handle_request(rpc, registry, ctx, &caller).await {
        Some(resp) => {
            let txt = serde_json::to_string(&resp).unwrap_or_default();
            if is_init {
                let sid = new_session_id(&caller.agent_id);
                if let Ok(mut map) = sessions.lock() {
                    prune_stale_sessions(&mut map);
                    if map.len() >= 256
                        && let Some(oldest) = map.iter().min_by_key(|(_, (_, t))| *t).map(|(k, _)| k.clone())
                    {
                        map.remove(&oldest);
                    }
                    map.insert(sid.clone(), (caller.agent_id.clone(), Instant::now()));
                }
                send_json_with_headers(&mut stream, 200, "OK", &[("Mcp-Session-Id", &sid)], &txt).await
            } else {
                send_json(&mut stream, 200, "OK", &txt).await
            }
        }
        None => send_empty(&mut stream, 202, "Accepted").await,
    }
}

fn prune_stale_sessions(map: &mut SessionMap) {
    let now = Instant::now();
    map.retain(|_, (_, seen)| now.duration_since(*seen) <= SESSION_IDLE_TTL);
}

pub fn is_allowed_origin(origin: &str, allowed_hosts: &[String]) -> bool {
    let Ok(parsed) = Url::parse(origin) else { return false };
    let Some(host) = parsed.host_str().map(|h| h.to_ascii_lowercase()) else { return false };
    allowed_hosts
        .iter()
        .any(|h| h == &host || (h == "localhost" && host == "[::1]"))
}

fn new_session_id(agent_id: &str) -> String {
    let ts = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let seq = SESSION_SEQ.fetch_add(1, Ordering::Relaxed);
    let hash = sha256_hex(&format!("{agent_id}:{ts}:{seq}:{}", std::process::id()));
    hash[..32].to_string()
}

async fn shutdown_signal() {
    #[cfg(unix)]
    {
        use tokio::signal::unix::{SignalKind, signal};
        let mut sigterm = signal(SignalKind::terminate()).ok();
        tokio::select! {
            _ = tokio::signal::ctrl_c() => {}
            _ = async {
                if let Some(ref mut s) = sigterm {
                    s.recv().await;
                } else {
                    std::future::pending::<()>().await;
                }
            } => {}
        }
    }
    #[cfg(not(unix))]
    {
        let _ = tokio::signal::ctrl_c().await;
    }
}
