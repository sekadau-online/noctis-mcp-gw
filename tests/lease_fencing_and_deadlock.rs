use noctis_mcp_gw::helpers::atomic_io::write_atomic_fenced;
use noctis_mcp_gw::helpers::auth::{
    AgentRole, CallerContext, MonitorRole, MonitorTokenEntry, TokenPolicyEntry, sha256_hex,
};
use noctis_mcp_gw::mcp::protocol::JsonRpcRequest;
use noctis_mcp_gw::mcp::registry::AppContext;
use noctis_mcp_gw::mcp::server::handle_request;
use noctis_mcp_gw::memory::lease_guard::LeaseGuard;
use noctis_mcp_gw::monitor::server::serve_dashboard_listener;
use noctis_mcp_gw::policy::Policy;
use noctis_mcp_gw::tools::build_registry;
use serde_json::{Value, json};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

async fn call_tool(
    ctx: &AppContext,
    caller: &CallerContext,
    name: &str,
    arguments: Value,
) -> (bool, String) {
    let reg = build_registry();
    let resp = handle_request(
        JsonRpcRequest {
            jsonrpc: Some("2.0".into()),
            id: Some(json!(1)),
            method: "tools/call".into(),
            params: json!({ "name": name, "arguments": arguments }),
        },
        &reg,
        ctx,
        caller,
    )
    .await
    .unwrap();
    let res = resp.result.unwrap();
    let is_err = res.get("isError") == Some(&json!(true));
    let txt = res["content"][0]["text"].as_str().unwrap_or("").to_string();
    (is_err, txt)
}

#[tokio::test]
async fn fencing_epoch_monotonic_and_writer_guards_on_mem_write_and_write_atomic() {
    let dir = std::env::temp_dir().join(format!("noctis_fence_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let audit_path = dir.join("audit.jsonl");
    let ctx = AppContext::new(Policy {
        memory_db: dir.join("mem.db"),
        audit_log: Some(audit_path.clone()),
        output_dir: dir.join("out"),
        ..Policy::default()
    });
    let agent_a = CallerContext::local_stdio("agent-a");
    let agent_b = CallerContext::local_stdio("agent-b");
    let admin = CallerContext {
        agent_id: "ops-admin".into(),
        role: AgentRole::Admin,
        allowed_projects: vec!["*".into()],
        authenticated: true,
        session_id: None,
    };

    // 1. Agent A acquire resource 'spec' -> epoch 1 + lease_token
    let (err, txt) = call_tool(&ctx, &agent_a, "coord_claim", json!({
        "action": "acquire", "project": "p1", "resource": "spec", "purpose": "edit spec"
    })).await;
    assert!(!err, "acquire gagal: {txt}");
    let c1: Value = serde_json::from_str(&txt).unwrap();
    assert_eq!(c1["claim"]["lease_epoch"], json!(1));
    assert!(c1["claim"]["server_now"].as_i64().unwrap() > 0);
    let tok_a = c1["claim"]["lease_token"].as_str().unwrap().to_string();
    assert!(tok_a.starts_with("lt-1-"));

    // 2. coord_claim list tidak boleh membocorkan lease_token agen lain
    let (err, list_txt) = call_tool(&ctx, &agent_b, "coord_claim", json!({
        "action": "list", "project": "p1"
    })).await;
    assert!(!err);
    assert!(!list_txt.contains(&tok_a), "lease_token wajib disembunyikan di list");

    // 3. mem_write tanpa lease_token ditolak 409 CAS_CONFLICT saat resource sedang di-claim
    let (err, txt) = call_tool(&ctx, &agent_b, "mem_write", json!({
        "project": "p1", "key": "spec", "content": "timpa tanpa token", "source": "test"
    })).await;
    assert!(err && txt.contains("409 CAS_CONFLICT"), "harus tolak tulis tanpa token: {txt}");

    // 4. mem_write dengan (resource, lease_token) valid berhasil
    let (err, txt) = call_tool(&ctx, &agent_a, "mem_write", json!({
        "project": "p1", "key": "spec", "content": "versi valid", "source": "test", "resource": "spec", "lease_token": tok_a
    })).await;
    assert!(!err, "mem_write dengan token valid harus sukses: {txt}");

    // 5. write_atomic_fenced dengan token valid berhasil
    let target = dir.join("out/p1/spec.txt");
    let guard_a = LeaseGuard { resource: "spec".into(), lease_token: tok_a.clone(), owner: "agent-a".into() };
    write_atomic_fenced(&target, b"v1-valid", || ctx.memory.verify_lease("p1", &guard_a).map(|_| ())).unwrap();
    assert_eq!(std::fs::read(&target).unwrap(), b"v1-valid");

    // 6. Admin melakukan break-lease eksplisit -> epoch naik jadi 2 & tercatat ke audit.jsonl
    let (err, brk_txt) = call_tool(&ctx, &admin, "coord_claim", json!({
        "action": "break", "project": "p1", "resource": "spec", "reason": "agent-a hang"
    })).await;
    assert!(!err, "admin break gagal: {brk_txt}");
    let brk: Value = serde_json::from_str(&brk_txt).unwrap();
    assert_eq!(brk["result"]["new_epoch"], json!(2));

    let audit_raw = std::fs::read_to_string(&audit_path).unwrap();
    assert!(audit_raw.contains("\"broken_by\":\"ops-admin\""), "audit wajib catat broken_by: {audit_raw}");
    assert!(audit_raw.contains("\"previous_owner\":\"agent-a\""), "audit wajib catat previous_owner");
    assert!(audit_raw.contains("\"reason\":\"agent-a hang\""), "audit wajib catat reason");

    // 7. Token lama agent-a langsung ditolak 409 CAS_CONFLICT di mem_write & write_atomic_fenced!
    let (err, txt) = call_tool(&ctx, &agent_a, "mem_write", json!({
        "project": "p1", "key": "spec", "content": "zombie write", "source": "test", "force": true, "resource": "spec", "lease_token": tok_a
    })).await;
    assert!(err && txt.contains("409 CAS_CONFLICT"), "stale mem_write wajib 409 CAS_CONFLICT: {txt}");

    let stale_io = write_atomic_fenced(&target, b"zombie-file", || {
        ctx.memory.verify_lease("p1", &guard_a).map(|_| ())
    })
    .unwrap_err();
    assert!(stale_io.contains("409 CAS_CONFLICT"));
    assert_eq!(std::fs::read(&target).unwrap(), b"v1-valid", "berkas target tidak boleh rusak");

    // 8. Agent B acquire ulang -> epoch monotonic = 3 (> 2 > 1)
    let (err, txt) = call_tool(&ctx, &agent_b, "coord_claim", json!({
        "action": "acquire", "project": "p1", "resource": "spec", "purpose": "takeover"
    })).await;
    assert!(!err);
    let c2: Value = serde_json::from_str(&txt).unwrap();
    assert_eq!(c2["claim"]["lease_epoch"], json!(3));

    // 9. Policy require_lease_for_writes=true menolak mem_write tanpa lease_token walau belum di-claim
    let strict_ctx = AppContext::new(Policy {
        memory_db: dir.join("strict.db"),
        audit_log: None,
        require_lease_for_writes: true,
        ..Policy::default()
    });
    let (err, txt) = call_tool(&strict_ctx, &agent_a, "mem_write", json!({
        "project": "p1", "key": "unclaimed", "content": "tanpa lease", "source": "test"
    })).await;
    assert!(err && txt.contains("409 CAS_CONFLICT"), "mode ketat wajib tolak tanpa lease: {txt}");

    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn zombie_heartbeat_progress_proof_and_hard_cap() {
    let dir = std::env::temp_dir().join(format!("noctis_zombie_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let ctx = AppContext::new(Policy {
        memory_db: dir.join("mem.db"),
        audit_log: None,
        max_claim_duration_secs: 120,
        ..Policy::default()
    });
    let agent = CallerContext::local_stdio("worker-1");

    // Acquire dengan require_progress=true, ttl=60, hard cap=90
    let (err, txt) = call_tool(&ctx, &agent, "coord_claim", json!({
        "action": "acquire", "project": "p1", "resource": "job:1",
        "ttl_secs": 60, "max_lease_duration_secs": 90,
        "require_progress": true, "progress_step": 1, "progress_hash": "step-1"
    })).await;
    assert!(!err, "{txt}");
    let rec: Value = serde_json::from_str(&txt).unwrap();
    let tok = rec["claim"]["lease_token"].as_str().unwrap().to_string();
    let max_exp = rec["claim"]["max_expires_at"].as_i64().unwrap();

    // Re-acquire tanpa renew ditolak (tidak bisa bypass zombie guard)
    let (err, txt) = call_tool(&ctx, &agent, "coord_claim", json!({
        "action": "acquire", "project": "p1", "resource": "job:1", "ttl_secs": 60
    })).await;
    assert!(err && txt.contains("renew"), "{txt}");

    // Ping kosong tanpa bukti progres ditolak
    let (err, txt) = call_tool(&ctx, &agent, "coord_claim", json!({
        "action": "heartbeat", "project": "p1", "resource": "job:1", "lease_token": tok
    })).await;
    assert!(err && txt.contains("zombie guard"), "{txt}");

    // Step tidak naik (tetap 1) ditolak
    let (err, txt) = call_tool(&ctx, &agent, "coord_claim", json!({
        "action": "renew", "project": "p1", "resource": "job:1", "lease_token": tok, "progress_step": 1
    })).await;
    assert!(err && txt.contains("zombie guard"), "{txt}");

    // Hash sama ('step-1') ditolak
    let (err, txt) = call_tool(&ctx, &agent, "coord_claim", json!({
        "action": "renew", "project": "p1", "resource": "job:1", "lease_token": tok, "progress_hash": "step-1"
    })).await;
    assert!(err && txt.contains("zombie guard"), "{txt}");

    // Progres maju (step=2, hash='step-2') diterima, namun expires_at tetap terpotong hard cap max_expires_at!
    let (err, txt) = call_tool(&ctx, &agent, "coord_claim", json!({
        "action": "renew", "project": "p1", "resource": "job:1", "lease_token": tok,
        "ttl_secs": 300, "progress_step": 2, "progress_hash": "step-2"
    })).await;
    assert!(!err, "{txt}");
    let renewed: Value = serde_json::from_str(&txt).unwrap();
    assert_eq!(renewed["claim"]["progress_step"], json!(2));
    assert!(renewed["claim"]["expires_at"].as_i64().unwrap() <= max_exp, "hard cap wajib membatasi expires_at");

    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn deadlock_prevention_lexicographic_atomic_multi_and_auto_release() {
    let dir = std::env::temp_dir().join(format!("noctis_deadlock_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let ctx = AppContext::new(Policy { memory_db: dir.join("mem.db"), audit_log: None, ..Policy::default() });
    let agent_a = CallerContext::local_stdio("agent-a");
    let agent_b = CallerContext::local_stdio("agent-b");

    // 1. Agent A memegang 'res-b' lalu meminta 'res-a' (melanggar urutan leksikografis -> DEADLOCK_ORDER_VIOLATION)
    let (err, _) = call_tool(&ctx, &agent_a, "coord_claim", json!({
        "action": "acquire", "project": "p1", "resource": "res-b"
    })).await;
    assert!(!err);

    let (err, txt) = call_tool(&ctx, &agent_a, "coord_claim", json!({
        "action": "acquire", "project": "p1", "resource": "res-a"
    })).await;
    assert!(err && txt.contains("DEADLOCK_ORDER_VIOLATION") && txt.contains("retry_after_ms="), "{txt}");

    // 2. Dengan auto_release_on_conflict=true, 'res-b' dilepas otomatis agar agen lain tidak deadlock
    let (err, txt) = call_tool(&ctx, &agent_a, "coord_claim", json!({
        "action": "acquire", "project": "p1", "resource": "res-a", "auto_release_on_conflict": true
    })).await;
    assert!(err && txt.contains("auto_released"), "{txt}");

    // Agent B kini bebas mengakuisisi 'res-b'
    let (err, _) = call_tool(&ctx, &agent_b, "coord_claim", json!({
        "action": "acquire", "project": "p1", "resource": "res-b"
    })).await;
    assert!(!err);

    // 3. Atomic multi-resource acquire gagal sebagian -> rollback total (res-a & res-c tidak boleh terkunci!)
    let (err, txt) = call_tool(&ctx, &agent_a, "coord_claim", json!({
        "action": "acquire", "project": "p1", "resources": ["res-c", "res-b", "res-a"]
    })).await;
    assert!(err && txt.contains("agent-b"), "{txt}");
    let active = ctx.memory.claim_list("p1").unwrap();
    assert_eq!(active.len(), 1, "rollback atomik tidak boleh meninggalkan lock parsial");
    assert_eq!(active[0].resource, "res-b");

    // 4. Setelah B melepas 'res-b', A mengakuisisi ketiganya atomik & terurut leksikografis
    let (err, _) = call_tool(&ctx, &agent_b, "coord_claim", json!({
        "action": "release", "project": "p1", "resource": "res-b"
    })).await;
    assert!(!err);
    let (err, txt) = call_tool(&ctx, &agent_a, "coord_claim", json!({
        "action": "acquire", "project": "p1", "resources": ["res-c", "res-a", "res-b"]
    })).await;
    assert!(!err, "{txt}");
    let multi: Value = serde_json::from_str(&txt).unwrap();
    let names: Vec<&str> = multi["claims"].as_array().unwrap().iter().map(|c| c["resource"].as_str().unwrap()).collect();
    assert_eq!(names, vec!["res-a", "res-b", "res-c"]);

    // 5. release_all melepas semua claim milik agent-a sekaligus
    let (err, _) = call_tool(&ctx, &agent_a, "coord_claim", json!({
        "action": "release", "project": "p1", "release_all": true
    })).await;
    assert!(!err);
    assert!(ctx.memory.claim_list("p1").unwrap().is_empty());

    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn monitor_drain_blocks_renew_and_returns_409_on_cas_conflict() {
    let dir = std::env::temp_dir().join(format!("noctis_mon_preempt_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let audit_path = dir.join("audit.jsonl");
    let tok_admin = "mon-admin-tok";
    let policy = Policy {
        memory_db: dir.join("mem.db"),
        audit_log: Some(audit_path.clone()),
        monitor_tokens: vec![MonitorTokenEntry {
            agent_id: "ops-mon".into(),
            token_sha256: sha256_hex(tok_admin),
            role: MonitorRole::Admin,
            allowed_projects: vec!["*".into()],
        }],
        auth_tokens: vec![TokenPolicyEntry {
            agent_id: "writer-1".into(),
            token_sha256: sha256_hex("w1"),
            role: AgentRole::Write,
            allowed_projects: vec!["p1".into()],
        }],
        ..Policy::default()
    };
    let ctx = AppContext::new(policy);
    let c1 = ctx.memory.claim_acquire("p1", "mod/a.rs", "writer-1", "work", 180).unwrap();

    // Non-admin HTTP caller tidak boleh menjalankan break-lease
    let non_admin = CallerContext {
        agent_id: "writer-2".into(),
        role: AgentRole::Write,
        allowed_projects: vec!["p1".into()],
        authenticated: true,
        session_id: None,
    };
    let (err, txt) = call_tool(&ctx, &non_admin, "coord_claim", json!({
        "action": "break", "project": "p1", "resource": "mod/a.rs", "reason": "hijack"
    })).await;
    assert!(err && txt.contains("bukan admin"), "{txt}");

    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap().to_string();
    let ctx_srv = ctx.clone();
    let srv = tokio::spawn(async move {
        let _ = serve_dashboard_listener(listener, ctx_srv).await;
    });

    // Monitor admin menandai claim 'draining'
    let (code, body) = send_mon(&addr, "POST", "/api/monitor/claims/drain", tok_admin,
        &json!({ "project": "p1", "resource": "mod/a.rs", "reason": "maintenance window", "grace_secs": 20 }).to_string(),
    ).await;
    assert_eq!(code, 200, "{body}");

    // Renew oleh pemilik lama langsung ditolak karena state=draining
    let writer = CallerContext::local_stdio("writer-1");
    let (err, txt) = call_tool(&ctx, &writer, "coord_claim", json!({
        "action": "renew", "project": "p1", "resource": "mod/a.rs", "lease_token": c1.lease_token
    })).await;
    assert!(err && txt.contains("draining") && txt.contains("maintenance window"), "{txt}");

    // Monitor CAS mismatch -> HTTP 409 Conflict
    let (code, body) = send_mon(&addr, "POST", "/api/monitor/memories/upsert", tok_admin,
        &json!({ "project": "p1", "key": "k1", "kind": "fact", "content": "v1", "source": "test", "expected_version": 99 }).to_string(),
    ).await;
    assert_eq!(code, 409, "CAS mismatch wajib HTTP 409: {body}");

    let audit_raw = std::fs::read_to_string(&audit_path).unwrap();
    assert!(audit_raw.contains("\"broken_by\":\"ops-mon\""));
    assert!(audit_raw.contains("\"previous_owner\":\"writer-1\""));
    assert!(audit_raw.contains("\"reason\":\"maintenance window\""));

    srv.abort();
    let _ = std::fs::remove_dir_all(&dir);
}

async fn send_mon(addr: &str, method: &str, path: &str, tok: &str, body: &str) -> (u16, String) {
    let mut s = TcpStream::connect(addr).await.unwrap();
    let req = format!(
        "{method} {path} HTTP/1.1\r\nHost: {addr}\r\nAuthorization: Bearer {tok}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    );
    s.write_all(req.as_bytes()).await.unwrap();
    let mut buf = Vec::new();
    s.read_to_end(&mut buf).await.unwrap();
    let txt = String::from_utf8_lossy(&buf).to_string();
    let code = txt.lines().next().and_then(|l| l.split_whitespace().nth(1)).and_then(|c| c.parse().ok()).unwrap_or(0);
    let b = txt.split_once("\r\n\r\n").map(|(_, x)| x.to_string()).unwrap_or_default();
    (code, b)
}

#[tokio::test]
async fn cross_project_deadlock_order_and_policy_require_progress_heartbeat() {
    let dir = std::env::temp_dir().join(format!("noctis_xproj_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let ctx = AppContext::new(Policy {
        memory_db: dir.join("mem.db"),
        audit_log: None,
        require_progress_heartbeat: true,
        ..Policy::default()
    });
    let agent = CallerContext::local_stdio("multi-agent");

    // 1. Pegang (proj-b, file-a) lalu coba minta (proj-a, file-z) -> ditolak DEADLOCK_ORDER_VIOLATION lintas proyek!
    let (err, txt) = call_tool(&ctx, &agent, "coord_claim", json!({
        "action": "acquire", "project": "proj-b", "resource": "file-a"
    })).await;
    assert!(!err, "{txt}");
    let rec: Value = serde_json::from_str(&txt).unwrap();
    let tok_b = rec["claim"]["lease_token"].as_str().unwrap().to_string();
    assert_eq!(rec["claim"]["require_progress"], json!(true));

    // Policy require_progress_heartbeat=true wajib menolak ping kosong walau acquire tidak mengisi require_progress
    let (err, txt) = call_tool(&ctx, &agent, "coord_claim", json!({
        "action": "renew", "project": "proj-b", "resource": "file-a", "lease_token": tok_b
    })).await;
    assert!(err && txt.contains("zombie guard"), "{txt}");

    // Minta proyek lebih kecil secara leksikografis -> DEADLOCK_ORDER_VIOLATION + auto_release menaikkan epoch
    let (err, txt) = call_tool(&ctx, &agent, "coord_claim", json!({
        "action": "acquire", "project": "proj-a", "resource": "file-z", "auto_release_on_conflict": true
    })).await;
    assert!(err && txt.contains("DEADLOCK_ORDER_VIOLATION") && txt.contains("proj-b/file-a"), "{txt}");

    // Token lama dari lock yang di-auto-release langsung tertolak 409 CAS_CONFLICT
    let (err, txt) = call_tool(&ctx, &agent, "mem_write", json!({
        "project": "proj-b", "key": "k1", "content": "stale", "source": "test", "resource": "file-a", "lease_token": tok_b
    })).await;
    assert!(err && txt.contains("409 CAS_CONFLICT"), "{txt}");

    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn concurrent_multi_agent_acquire_and_fenced_writes_stress() {
    let dir = std::env::temp_dir().join(format!("noctis_stress_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let ctx = AppContext::new(Policy {
        memory_db: dir.join("mem.db"),
        output_dir: dir.join("out"),
        audit_log: None,
        require_lease_for_writes: true,
        ..Policy::default()
    });
    let target = dir.join("out/p1/shared.txt");

    let mut handles = Vec::new();
    for i in 0..16usize {
        let c = ctx.clone();
        let t = target.clone();
        handles.push(tokio::spawn(async move {
            let caller = CallerContext::local_stdio(format!("worker-{i}"));
            let mut acquired = None;
            for _ in 0..40 {
                let (err, txt) = call_tool(&c, &caller, "coord_claim", json!({
                    "action": "acquire", "project": "p1",
                    "resources": ["r2", "r1"], "ttl_secs": 30
                })).await;
                if !err {
                    let v: Value = serde_json::from_str(&txt).unwrap();
                    let tok = v["claims"][0]["lease_token"].as_str().unwrap().to_string();
                    let ep = v["claims"][0]["lease_epoch"].as_i64().unwrap();
                    acquired = Some((tok, ep));
                    break;
                }
                tokio::time::sleep(std::time::Duration::from_millis(5)).await;
            }
            let Some((tok, ep)) = acquired else {
                return (false, 0i64);
            };
            let (err, txt) = call_tool(&c, &caller, "mem_write", json!({
                "project": "p1", "key": "shared", "content": format!("epoch-{ep}"),
                "source": "stress-test", "force": true,
                "resource": "r1", "lease_token": tok
            })).await;
            assert!(!err, "fenced mem_write gagal: {txt}");

            let guard = LeaseGuard { resource: "r1".into(), lease_token: tok.clone(), owner: caller.agent_id.clone() };
            let payload = format!("epoch-{ep}-by-{i}");
            write_atomic_fenced(&t, payload.as_bytes(), || c.memory.verify_lease("p1", &guard).map(|_| ())).unwrap();

            let (err, _) = call_tool(&c, &caller, "coord_claim", json!({
                "action": "release", "project": "p1", "release_all": true
            })).await;
            assert!(!err);
            (true, ep)
        }));
    }

    let mut epochs = Vec::new();
    for h in handles {
        let (ok, ep) = h.await.unwrap();
        assert!(ok, "semua worker harus berhasil memperoleh giliran tanpa deadlock/SQLITE_BUSY");
        epochs.push(ep);
    }
    epochs.sort();
    epochs.dedup();
    assert_eq!(epochs.len(), 16, "setiap akuisisi harus mendapat lease_epoch unik & monotonic");
    assert_eq!(*epochs.first().unwrap(), 1);
    assert_eq!(*epochs.last().unwrap(), 16);
    assert!(ctx.memory.claim_list("p1").unwrap().is_empty());
    assert!(std::fs::read_to_string(&target).unwrap().starts_with("epoch-"));

    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn reclaim_own_session_release_check_claims_and_memory_budget_safety() {
    let dir = std::env::temp_dir().join(format!("noctis_reclaim_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let ctx = AppContext::new(Policy {
        memory_db: dir.join("mem.db"),
        audit_log: None,
        max_text_bytes: 1_024,
        default_checkpoint_ttl_secs: 3_600,
        ..Policy::default()
    });
    let sess1 = CallerContext::local_stdio("agy-main").with_session(Some("http:sess-1".into()));
    let sess2 = CallerContext::local_stdio("agy-main").with_session(Some("http:sess-2".into()));

    // 1. Sesi 1 acquire claim dengan require_progress=true -> epoch 1
    let (err, txt) = call_tool(&ctx, &sess1, "coord_claim", json!({
        "action": "acquire", "project": "p1", "resource": "file:src/app.rs",
        "purpose": "refactor", "require_progress": true
    })).await;
    assert!(!err, "{txt}");
    let c1: Value = serde_json::from_str(&txt).unwrap();
    let tok1 = c1["claim"]["lease_token"].as_str().unwrap().to_string();
    assert_eq!(c1["claim"]["lease_epoch"], json!(1));

    // 2. Sesi 2 (pasca-compaction, owner sama) acquire tanpa reclaim_own -> ditolak & sebut reclaim_own
    let (err, txt) = call_tool(&ctx, &sess2, "coord_claim", json!({
        "action": "acquire", "project": "p1", "resource": "file:src/app.rs"
    })).await;
    assert!(err && txt.contains("reclaim_own"), "{txt}");

    // 3. Sesi 2 acquire dengan reclaim_own=true -> sukses, epoch naik jadi 2, require_progress terjaga!
    let (err, txt) = call_tool(&ctx, &sess2, "coord_claim", json!({
        "action": "acquire", "project": "p1", "resource": "file:src/app.rs",
        "reclaim_own": true, "purpose": "resume after compaction"
    })).await;
    assert!(!err, "{txt}");
    let c2: Value = serde_json::from_str(&txt).unwrap();
    let tok2 = c2["claim"]["lease_token"].as_str().unwrap().to_string();
    assert_eq!(c2["claim"]["lease_epoch"], json!(2));
    assert_eq!(c2["claim"]["require_progress"], json!(true));
    assert_ne!(tok1, tok2);

    // 4. Token lama sesi 1 langsung tertolak 409 CAS_CONFLICT (fencing tetap utuh!)
    let (err, txt) = call_tool(&ctx, &sess1, "mem_write", json!({
        "project": "p1", "key": "k1", "content": "zombie write", "source": "test",
        "resource": "file:src/app.rs", "lease_token": tok1
    })).await;
    assert!(err && txt.contains("409 CAS_CONFLICT"), "{txt}");

    // 5. check_claim_conflicts mendeteksi konflik untuk agen lain (baik format 'src/app.rs' maupun 'file:src/app.rs')
    let conflicts = ctx.memory.check_claim_conflicts("p1", "agent-b", &["src/app.rs".into()]).unwrap();
    assert_eq!(conflicts.len(), 1);
    assert_eq!(conflicts[0].owner, "agy-main");
    let own_conflicts = ctx.memory.check_claim_conflicts("p1", "agy-main", &["src/app.rs".into()]).unwrap();
    assert!(own_conflicts.is_empty());

    // 6. claim_release_by_session melepas claim sesi 2 & menaikkan epoch (tok2 jadi basi)
    let released = ctx.memory.claim_release_by_session("agy-main", "http:sess-2").unwrap();
    assert_eq!(released, vec![("p1".to_string(), "file:src/app.rs".to_string())]);
    let (err, txt) = call_tool(&ctx, &sess2, "mem_write", json!({
        "project": "p1", "key": "k1", "content": "after session close", "source": "test",
        "resource": "file:src/app.rs", "lease_token": tok2
    })).await;
    assert!(err && txt.contains("409 CAS_CONFLICT"), "{txt}");

    // 7. mem_write checkpoint otomatis dapat expires_at (default_checkpoint_ttl_secs) + mem_recall JSON-safe
    for i in 0..6 {
        let (err, txt) = call_tool(&ctx, &sess2, "mem_write", json!({
            "project": "p1", "key": format!("cp-{i}"), "kind": "checkpoint",
            "source": "test",
            "content": format!("checkpoint detail {i} {}", "x".repeat(260))
        })).await;
        assert!(!err, "{txt}");
        let saved: Value = serde_json::from_str(&txt).unwrap();
        assert!(saved["record"]["expires_at"].as_i64().is_some(), "checkpoint wajib dapat TTL default");
    }
    let (err, txt) = call_tool(&ctx, &sess2, "mem_recall", json!({
        "project": "p1", "kind": "checkpoint", "limit": 6, "summary_only": false
    })).await;
    assert!(!err, "{txt}");
    let recalled: Value = serde_json::from_str(&txt).expect("output mem_recall harus selalu JSON valid");
    assert_eq!(recalled["truncated"], json!(true));
    assert!(recalled["omitted"].as_u64().unwrap() >= 1);

    let (err, sum_txt) = call_tool(&ctx, &sess2, "mem_recall", json!({
        "project": "p1", "kind": "checkpoint", "limit": 6, "summary_only": true
    })).await;
    assert!(!err, "{sum_txt}");
    let summary: Value = serde_json::from_str(&sum_txt).expect("summary_only wajib JSON valid");
    assert!(summary["records"][0]["preview"].as_str().is_some());

    let _ = std::fs::remove_dir_all(&dir);
}
