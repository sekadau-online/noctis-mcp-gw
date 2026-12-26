use crate::helpers::auth::MonitorCaller;
pub use crate::monitor::alerts_guard::{
    is_allowed_webhook_url, is_allowed_webhook_url_with_opts, is_private_or_special_ip,
    verify_webhook_dns,
};
use crate::monitor::setup_flow::{resolved_policy_path, save_policy_file};
use crate::monitor::state::MonitorRuntime;
use crate::policy::Policy;
use serde::Deserialize;
use serde_json::{Value, json};
use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

const COOLDOWN: Duration = Duration::from_secs(300);

#[derive(Debug, Deserialize)]
pub struct AlertConfigReq {
    pub webhook_url: Option<String>,
    pub error_threshold: Option<usize>,
}

/// Kirim webhook alert dengan cooldown anti-spam (5 menit per `event_key`) secara non-blocking.
pub fn notify_alert_async(
    webhook_url: Option<&str>,
    allow_local: bool,
    event_key: &str,
    message: String,
    details: Value,
) {
    let Some(url) = webhook_url.map(str::trim).filter(|s| !s.is_empty()) else {
        return;
    };
    if !is_allowed_webhook_url_with_opts(url, allow_local) || !allow_cooldown(event_key) {
        return;
    }
    let url = url.to_string();
    let key = event_key.to_string();
    tokio::spawn(async move {
        let _ = send_webhook_now(&url, allow_local, &key, &message, details).await;
    });
}

/// Kirim webhook langsung dengan anti-SSRF (cek IP + DNS + nonaktifkan redirect otomatis).
pub async fn send_webhook_now(
    url: &str,
    allow_local: bool,
    event: &str,
    message: &str,
    details: Value,
) -> Result<(), String> {
    if !is_allowed_webhook_url_with_opts(url, allow_local) {
        return Err(
            "alert_webhook_url harus berupa URL HTTPS publik valid (IP privat/loopback ditolak)"
                .into(),
        );
    }
    verify_webhook_dns(url, allow_local).await?;

    let text = format!("[noctis-mcp-gw] {event}: {message}");
    let body = json!({
        "gateway": env!("CARGO_PKG_NAME"),
        "version": env!("CARGO_PKG_VERSION"),
        "event": event,
        "text": text,
        "content": text,
        "message": message,
        "details": details,
    });
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(8))
        .redirect(reqwest::redirect::Policy::none())
        .user_agent(format!("noctis-mcp-gw/{}", env!("CARGO_PKG_VERSION")))
        .build()
        .map_err(|e| format!("gagal init HTTP client alert: {e}"))?;
    let resp = client
        .post(url)
        .json(&body)
        .send()
        .await
        .map_err(|e| format!("gagal kirim webhook: {e}"))?;
    if !resp.status().is_success() {
        return Err(format!("webhook mengembalikan HTTP {}", resp.status()));
    }
    Ok(())
}

pub fn admin_save_alert_config(
    rt: &MonitorRuntime,
    caller: &MonitorCaller,
    req: AlertConfigReq,
) -> Result<Value, String> {
    caller.require_admin("alert_config")?;
    let allow_local = rt.current_ctx().policy.allow_local_webhook;
    let clean_url = req
        .webhook_url
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());
    if let Some(ref u) = clean_url
        && !is_allowed_webhook_url_with_opts(u, allow_local)
    {
        return Err(
            "alert_webhook_url harus HTTPS publik valid (IP privat/loopback ditolak)".into(),
        );
    }
    let policy_path = resolved_policy_path(rt);
    let mut pol = Policy::load(Some(&policy_path))
        .unwrap_or_else(|_| (*rt.current_ctx().policy).clone());
    pol.alert_webhook_url = clean_url.clone();
    if let Some(th) = req.error_threshold {
        pol.alert_error_threshold = th.clamp(1, 500);
    }
    save_policy_file(&policy_path, &pol)?;
    rt.reload_policy(Policy::load(Some(&policy_path))?);
    Ok(json!({
        "ok": true,
        "alert_webhook_url": clean_url,
        "alert_error_threshold": pol.alert_error_threshold,
    }))
}

pub async fn admin_test_alert(
    rt: &MonitorRuntime,
    caller: &MonitorCaller,
) -> Result<Value, String> {
    caller.require_admin("alert_test")?;
    let ctx = rt.current_ctx();
    let url = ctx
        .policy
        .alert_webhook_url
        .as_deref()
        .filter(|s| !s.trim().is_empty())
        .ok_or_else(|| {
            "simpan alert_webhook_url terlebih dulu sebelum mengirim tes".to_string()
        })?;
    send_webhook_now(
        url,
        ctx.policy.allow_local_webhook,
        "test_alert",
        &format!("Tes webhook dari dashboard oleh '{}'", caller.agent_id),
        json!({ "agent": caller.agent_id }),
    )
    .await?;
    Ok(json!({ "ok": true, "message": "Webhook tes berhasil dikirim." }))
}

fn allow_cooldown(key: &str) -> bool {
    static LAST: OnceLock<Mutex<HashMap<String, Instant>>> = OnceLock::new();
    let map = LAST.get_or_init(|| Mutex::new(HashMap::new()));
    let Ok(mut guard) = map.lock() else {
        return false;
    };
    let now = Instant::now();
    if let Some(&prev) = guard.get(key)
        && now.duration_since(prev) < COOLDOWN
    {
        return false;
    }
    guard.insert(key.to_string(), now);
    true
}
