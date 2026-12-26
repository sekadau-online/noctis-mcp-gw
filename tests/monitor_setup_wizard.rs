use noctis_mcp_gw::mcp::registry::AppContext;
use noctis_mcp_gw::monitor::server::{run_dashboard, serve_dashboard_runtime};
use noctis_mcp_gw::monitor::state::MonitorRuntime;
use noctis_mcp_gw::policy::Policy;
use serde_json::{Value, json};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

async fn send_req(
    addr: &str,
    method: &str,
    path: &str,
    headers: &[(&str, &str)],
    body: &str,
) -> (u16, String, String) {
    let mut stream = TcpStream::connect(addr).await.unwrap();
    let mut extra = String::new();
    for (k, v) in headers {
        extra.push_str(&format!("{k}: {v}\r\n"));
    }
    let raw_req = format!(
        "{method} {path} HTTP/1.1\r\nHost: {addr}\r\n{extra}Content-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    );
    stream.write_all(raw_req.as_bytes()).await.unwrap();
    let mut buf = Vec::new();
    stream.read_to_end(&mut buf).await.unwrap();
    let text = String::from_utf8_lossy(&buf).to_string();
    let status: u16 = text
        .lines()
        .next()
        .and_then(|l| l.split_whitespace().nth(1))
        .and_then(|s| s.parse().ok())
        .unwrap_or(0);
    let (hdrs, body_out) = text
        .split_once("\r\n\r\n")
        .map(|(h, b)| (h.to_string(), b.to_string()))
        .unwrap_or_default();
    (status, hdrs, body_out)
}

#[tokio::test]
async fn setup_mode_rejects_non_loopback_and_supports_code_and_admin_retrigger() {
    let base = std::env::temp_dir().join(format!("noctis_setup_code_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&base);
    let policy_path = base.join("data/policy.json");
    let mcp_cfg = base.join("mcp_config.json");

    // 1. Non-loopback tanpa monitor_tokens wajib ditolak fail-closed!
    let err = run_dashboard("0.0.0.0:0", AppContext::new(Policy::default()), Some(policy_path.clone()), true)
        .await
        .unwrap_err();
    assert!(err.contains("non-loopback"));

    // 2. Mode aman (dengan Kode Setup 1x pakai)
    let ctx = AppContext::new(Policy::default());
    let (rt, setup_code) = MonitorRuntime::from_context(ctx, Some(policy_path.clone()), false);
    let code_str = setup_code.expect("kode setup wajib dibuat saat quick_setup=false");
    assert!(code_str.starts_with("SETUP-"));

    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap().to_string();
    let srv = tokio::spawn(async move {
        let _ = serve_dashboard_runtime(listener, rt).await;
    });

    let (code, _, body) = send_req(&addr, "GET", "/api/monitor/setup/info", &[], "").await;
    assert_eq!(code, 200);
    let info: Value = serde_json::from_str(&body).unwrap();
    assert_eq!(info["setup_required"], json!(true));
    assert_eq!(info["requires_code"], json!(true));

    // Kode salah -> 401
    let bad = json!({
        "setup_code": "SETUP-0000-0000",
        "admin_id": "ops-admin",
        "admin_token": "super-secret-admin-123",
        "init_data": true,
        "register_agy": true,
        "agy_agent_id": "agy-ui",
        "mcp_config_path": mcp_cfg.to_string_lossy(),
        "update_enabled": true
    }).to_string();
    let (code, _, _) = send_req(&addr, "POST", "/api/monitor/setup/complete", &[], &bad).await;
    assert_eq!(code, 401);

    // Kode benar -> 200 + auto-login cookie + buat policy.json & mcp_config.json
    let good = json!({
        "setup_code": code_str,
        "admin_id": "ops-admin",
        "admin_token": "super-secret-admin-123",
        "init_data": true,
        "register_agy": true,
        "agy_agent_id": "agy-ui",
        "mcp_config_path": mcp_cfg.to_string_lossy(),
        "update_enabled": true
    }).to_string();
    let (code, hdrs, _) = send_req(&addr, "POST", "/api/monitor/setup/complete", &[], &good).await;
    assert_eq!(code, 200);
    let cookie = hdrs
        .lines()
        .find_map(|l| l.strip_prefix("Set-Cookie: "))
        .expect("setup selesai wajib beri cookie admin")
        .split(';')
        .next()
        .unwrap()
        .to_string();
    assert!(policy_path.exists());
    assert!(mcp_cfg.exists());

    // Setup ulang ditolak (409 Conflict) & setup/info hanya balas setup_required=false
    let (code, _, _) = send_req(&addr, "POST", "/api/monitor/setup/complete", &[], &good).await;
    assert_eq!(code, 409);
    let (code, _, body) = send_req(&addr, "GET", "/api/monitor/setup/info", &[], "").await;
    assert_eq!(code, 200);
    assert_eq!(serde_json::from_str::<Value>(&body).unwrap(), json!({ "setup_required": false }));

    // Admin bisa kelola token & hot-reload langsung aktif
    let add_ro = json!({
        "agent_id": "team-viewer",
        "token": "viewer-token-1234",
        "role": "read",
        "allowed_projects": ["proj-x"]
    }).to_string();
    let (code, _, _) = send_req(&addr, "POST", "/api/monitor/setup/tokens/add", &[("Cookie", &cookie)], &add_ro).await;
    assert_eq!(code, 200);

    let (code, _, _) = send_req(&addr, "GET", "/api/monitor/me", &[("Authorization", "Bearer viewer-token-1234")], "").await;
    assert_eq!(code, 200, "token baru harus langsung aktif via hot-reload");

    // Tidak boleh menghapus satu-satunya admin
    let (code, _, _) = send_req(&addr, "POST", "/api/monitor/setup/tokens/delete", &[("Cookie", &cookie)], &json!({"agent_id":"ops-admin"}).to_string()).await;
    assert_eq!(code, 400);

    // Toggle update_enabled dari UI
    let (code, _, body) = send_req(&addr, "POST", "/api/monitor/setup/update-toggle", &[("Cookie", &cookie)], &json!({"enabled":false}).to_string()).await;
    assert_eq!(code, 200);
    assert_eq!(serde_json::from_str::<Value>(&body).unwrap()["update_enabled"], json!(false));

    // Kelola MCP auth_tokens dari UI (add + verify status + delete)
    let add_mcp = json!({
        "agent_id": "ci-agent",
        "token": "mcp-secret-token-88",
        "role": "write",
        "allowed_projects": ["proj-x"]
    }).to_string();
    let (code, _, _) = send_req(&addr, "POST", "/api/monitor/setup/mcp-tokens/add", &[("Cookie", &cookie)], &add_mcp).await;
    assert_eq!(code, 200);
    let (code, _, body) = send_req(&addr, "GET", "/api/monitor/setup/status", &[("Cookie", &cookie)], "").await;
    assert_eq!(code, 200);
    let st: Value = serde_json::from_str(&body).unwrap();
    assert_eq!(st["auth_tokens"].as_array().unwrap().len(), 1);
    let (code, _, _) = send_req(&addr, "POST", "/api/monitor/setup/mcp-tokens/delete", &[("Cookie", &cookie)], &json!({"agent_id":"ci-agent"}).to_string()).await;
    assert_eq!(code, 200);

    // Token terlalu pendek (< 16 karakter) wajib ditolak
    let weak_tok = json!({
        "agent_id": "weak-viewer",
        "token": "short123",
        "role": "read"
    }).to_string();
    let (code, _, _) = send_req(&addr, "POST", "/api/monitor/setup/tokens/add", &[("Cookie", &cookie)], &weak_tok).await;
    assert_eq!(code, 400, "token < 16 karakter wajib ditolak");

    // Injeksi bind_addr pada service install wajib ditolak
    let bad_bind = json!({
        "bind_addr": "127.0.0.1:8788\nExecStartPost=/bin/sh"
    }).to_string();
    let (code, _, _) = send_req(&addr, "POST", "/api/monitor/service/install", &[("Cookie", &cookie)], &bad_bind).await;
    assert_eq!(code, 400, "bind_addr mengandung newline wajib ditolak");

    // Webhook SSRF (IP metadata & localhost default tanpa opt-in) wajib ditolak
    let ssrf_meta = json!({
        "webhook_url": "https://169.254.169.254/latest/meta-data/",
        "error_threshold": 3
    }).to_string();
    let (code, _, _) = send_req(&addr, "POST", "/api/monitor/alerts/config", &[("Cookie", &cookie)], &ssrf_meta).await;
    assert_eq!(code, 400, "webhook ke IP metadata 169.254.169.254 wajib ditolak");

    // Webhook alert config + live delivery ke mock localhost listener (saat opt-in allow_local_webhook)
    let hook_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let hook_addr = hook_listener.local_addr().unwrap().to_string();
    let alert_cfg = json!({
        "webhook_url": format!("http://{hook_addr}/hook"),
        "error_threshold": 3
    }).to_string();
    let (code, _, _) = send_req(&addr, "POST", "/api/monitor/alerts/config", &[("Cookie", &cookie)], &alert_cfg).await;
    assert_eq!(code, 400, "webhook localhost default tanpa allow_local_webhook wajib ditolak");

    // Aktifkan allow_local_webhook secara eksplisit di policy lalu reload via toggle
    let mut pol_json: Value = serde_json::from_str(&std::fs::read_to_string(&policy_path).unwrap()).unwrap();
    pol_json["allow_local_webhook"] = json!(true);
    std::fs::write(&policy_path, serde_json::to_string_pretty(&pol_json).unwrap()).unwrap();
    let (code, _, _) = send_req(&addr, "POST", "/api/monitor/setup/update-toggle", &[("Cookie", &cookie)], &json!({"enabled":false}).to_string()).await;
    assert_eq!(code, 200);

    let hook_task = tokio::spawn(async move {
        let (mut s, _) = hook_listener.accept().await.unwrap();
        let mut req_buf = [0u8; 2048];
        let n = s.read(&mut req_buf).await.unwrap();
        let _ = s.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\nok").await;
        String::from_utf8_lossy(&req_buf[..n]).to_string()
    });
    let (code, _, _) = send_req(&addr, "POST", "/api/monitor/alerts/config", &[("Cookie", &cookie)], &alert_cfg).await;
    assert_eq!(code, 200);
    let (code, _, _) = send_req(&addr, "POST", "/api/monitor/alerts/test", &[("Cookie", &cookie)], "").await;
    assert_eq!(code, 200);
    let hook_received = hook_task.await.unwrap();
    assert!(hook_received.contains("test_alert"));

    srv.abort();
    let _ = std::fs::remove_dir_all(&base);
}

#[tokio::test]
async fn quick_setup_mode_completes_without_code_then_locks() {
    let base = std::env::temp_dir().join(format!("noctis_setup_quick_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&base);
    let policy_path = base.join("data/policy.json");

    let (rt, code_opt) = MonitorRuntime::from_context(AppContext::new(Policy::default()), Some(policy_path.clone()), true);
    assert!(code_opt.is_none());

    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap().to_string();
    let srv = tokio::spawn(async move {
        let _ = serve_dashboard_runtime(listener, rt).await;
    });

    let payload = json!({
        "admin_id": "pemilik",
        "admin_token": "quick-admin-token-99",
        "init_data": true,
        "register_agy": false,
        "update_enabled": true
    }).to_string();
    let (code, _, _) = send_req(&addr, "POST", "/api/monitor/setup/complete", &[], &payload).await;
    assert_eq!(code, 200);

    // Setelah selesai, terkunci permanen
    let (code, _, _) = send_req(&addr, "POST", "/api/monitor/setup/complete", &[], &payload).await;
    assert_eq!(code, 409);

    srv.abort();
    let _ = std::fs::remove_dir_all(&base);
}
