use noctis_mcp_gw::helpers::auth::{MonitorRole, MonitorTokenEntry, sha256_hex};
use noctis_mcp_gw::mcp::registry::AppContext;
use noctis_mcp_gw::monitor::server::serve_dashboard_listener;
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
async fn monitor_enforces_auth_cookies_project_scope_and_admin_roles() {
    let base = std::env::temp_dir().join(format!("noctis_mon_test_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&base);
    std::fs::create_dir_all(base.join("out/proj-1")).unwrap();
    std::fs::create_dir_all(base.join("out/proj-2")).unwrap();
    std::fs::write(base.join("out/proj-1/shot.txt"), b"ok-proj-1").unwrap();
    std::fs::write(base.join("out/proj-2/secret.txt"), b"secret-proj-2").unwrap();

    let tok_admin = "monitor-admin-secret";
    let tok_ro = "monitor-ro-proj1";
    let policy = Policy {
        output_dir: base.join("out"),
        memory_db: base.join("mem.db"),
        audit_log: Some(base.join("audit.jsonl")),
        monitor_tokens: vec![
            MonitorTokenEntry {
                agent_id: "ops-admin".into(),
                token_sha256: sha256_hex(tok_admin),
                role: MonitorRole::Admin,
                allowed_projects: vec!["*".into()],
            },
            MonitorTokenEntry {
                agent_id: "viewer-p1".into(),
                token_sha256: sha256_hex(tok_ro),
                role: MonitorRole::Read,
                allowed_projects: vec!["proj-1".into()],
            },
        ],
        ..Policy::default()
    };

    let ctx = AppContext::new(policy);
    ctx.audit.record_ctx("qa_inspect", Some("agent-a"), Some("proj-1"), &json!({"project":"proj-1"}), true, 120, "[agent-a] ok");
    ctx.audit.record_ctx("mem_write", Some("agent-b"), Some("proj-2"), &json!({"project":"proj-2"}), false, 40, "[agent-b] err");
    ctx.memory.claim_acquire("proj-1", "src/a.rs", "agent-a", "edit", 300).unwrap();
    ctx.memory.claim_acquire("proj-2", "src/b.rs", "agent-b", "edit", 300).unwrap();

    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap().to_string();
    let srv = tokio::spawn(async move {
        let _ = serve_dashboard_listener(listener, ctx).await;
    });

    // 1. Halaman shell /monitor punya security headers CSP & X-Frame-Options
    let (code, hdrs, _) = send_req(&addr, "GET", "/monitor", &[], "").await;
    assert_eq!(code, 200);
    assert!(hdrs.contains("Content-Security-Policy:"));
    assert!(hdrs.contains("X-Frame-Options: DENY"));

    // 2. Tanpa auth -> 401; token di query string -> 400 ditolak
    let (code, _, _) = send_req(&addr, "GET", "/api/monitor/overview", &[], "").await;
    assert_eq!(code, 401);
    let (code, _, _) = send_req(&addr, "GET", "/metrics", &[], "").await;
    assert_eq!(code, 401);
    let (code, _, _) = send_req(&addr, "GET", "/api/monitor/overview?token=abc", &[], "").await;
    assert_eq!(code, 400);

    // 3. Login viewer-p1 -> dapat HttpOnly; SameSite=Strict cookie
    let (code, hdrs, _) = send_req(
        &addr,
        "POST",
        "/monitor/login",
        &[],
        &json!({ "token": tok_ro }).to_string(),
    )
    .await;
    assert_eq!(code, 200);
    let set_cookie = hdrs
        .lines()
        .find_map(|l| l.strip_prefix("Set-Cookie: "))
        .expect("login wajib set cookie");
    assert!(set_cookie.contains("HttpOnly") && set_cookie.contains("SameSite=Strict"));
    let cookie_pair = set_cookie.split(';').next().unwrap().to_string();

    // 4. Viewer proj-1 hanya melihat event, claim, & output milik proj-1 (isolasi proyek ketat!)
    let (code, _, body) = send_req(&addr, "GET", "/api/monitor/overview?range_mins=0", &[("Cookie", &cookie_pair)], "").await;
    assert_eq!(code, 200);
    let ov: Value = serde_json::from_str(&body).unwrap();
    assert_eq!(ov["total_calls"], json!(1));
    assert_eq!(ov["active_claims"], json!(1));

    let (code, _, _) = send_req(&addr, "GET", "/api/monitor/outputs/file?project=proj-2&path=secret.txt", &[("Cookie", &cookie_pair)], "").await;
    assert_eq!(code, 403, "viewer proj-1 tidak boleh baca output proj-2");

    // 5. Viewer read-only ditolak (403) pada aksi admin (release claim, vacuum, update check)
    let (code, _, _) = send_req(
        &addr,
        "POST",
        "/api/monitor/claims/release",
        &[("Cookie", &cookie_pair)],
        &json!({ "project": "proj-1", "resource": "src/a.rs" }).to_string(),
    )
    .await;
    assert_eq!(code, 403);
    let (code, _, _) = send_req(&addr, "POST", "/api/monitor/vacuum", &[("Cookie", &cookie_pair)], "").await;
    assert_eq!(code, 403);
    let (code, _, _) = send_req(&addr, "GET", "/api/monitor/update/check", &[("Cookie", &cookie_pair)], "").await;
    assert_eq!(code, 403);

    // 6. Logout mencabut cookie sesi
    let (code, _, _) = send_req(&addr, "POST", "/monitor/logout", &[("Cookie", &cookie_pair)], "").await;
    assert_eq!(code, 200);
    let (code, _, _) = send_req(&addr, "GET", "/api/monitor/me", &[("Cookie", &cookie_pair)], "").await;
    assert_eq!(code, 401);

    // 7. Admin dengan Authorization Bearer melihat semua proyek, /metrics Prometheus, & bisa force-release + upsert memori
    let bearer = format!("Bearer {tok_admin}");
    let (code, _, prom) = send_req(&addr, "GET", "/metrics?range_mins=0", &[("Authorization", &bearer)], "").await;
    assert_eq!(code, 200);
    assert!(prom.contains("noctis_tool_calls_total{tool=\"qa_inspect\",status=\"ok\"} 1"));
    assert!(prom.contains("noctis_claims_active 2"));

    let (code, _, _) = send_req(
        &addr,
        "POST",
        "/api/monitor/claims/release",
        &[("Authorization", &bearer)],
        &json!({ "project": "proj-1", "resource": "src/a.rs" }).to_string(),
    )
    .await;
    assert_eq!(code, 200);

    let (code, _, _) = send_req(
        &addr,
        "POST",
        "/api/monitor/memories/upsert",
        &[("Authorization", &bearer)],
        &json!({ "project": "proj-1", "key": "k1", "kind": "decision", "content": "ok", "source": "monitor-test" }).to_string(),
    )
    .await;
    assert_eq!(code, 200);

    let (code, _, body) = send_req(&addr, "POST", "/api/monitor/update/apply", &[("Authorization", &bearer)], "").await;
    assert_eq!(code, 400);
    assert!(body.contains("update_enabled"));

    // 8. Request dengan > 48 header (mis. 60 header dari reverse proxy) wajib tetap diterima (batas 96)
    let many_hdrs: Vec<(String, String)> = (0..60)
        .map(|i| (format!("X-Proxy-Hdr-{i}"), format!("v{i}")))
        .collect();
    let mut hdr_refs: Vec<(&str, &str)> = many_hdrs
        .iter()
        .map(|(k, v)| (k.as_str(), v.as_str()))
        .collect();
    hdr_refs.push(("Authorization", &bearer));
    let (code, _, _) = send_req(&addr, "GET", "/api/monitor/me", &hdr_refs, "").await;
    assert_eq!(code, 200, "60 header HTTP harus diterima (MAX_HEADERS = 96)");

    // 9. Rate limiter login ketat per IP: percobaan ke-9 harus kena 429 Too Many Requests
    // (1 login berhasil sebelumnya sudah memakai 1 slot dari 8)
    for _ in 0..7 {
        let (code, _, _) = send_req(
            &addr,
            "POST",
            "/monitor/login",
            &[],
            &json!({ "token": "wrong-token-attempt" }).to_string(),
        )
        .await;
        assert_eq!(code, 401);
    }
    let (code, hdrs, _) = send_req(
        &addr,
        "POST",
        "/monitor/login",
        &[],
        &json!({ "token": "wrong-token-attempt" }).to_string(),
    )
    .await;
    assert_eq!(code, 429, "percobaan login ke-9 per IP harus kena 429");
    assert!(hdrs.contains("Retry-After:"));

    srv.abort();
    let _ = std::fs::remove_dir_all(&base);
}
