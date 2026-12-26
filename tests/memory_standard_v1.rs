use noctis_mcp_gw::helpers::audit_verify::verify_audit_chain;
use noctis_mcp_gw::helpers::auth::{CallerContext, MonitorCaller, MonitorRole};
use noctis_mcp_gw::mcp::protocol::JsonRpcRequest;
use noctis_mcp_gw::mcp::registry::AppContext;
use noctis_mcp_gw::mcp::server::handle_request;
use noctis_mcp_gw::memory::lint::{detect_secret_pattern, lint_memories};
use noctis_mcp_gw::memory::schema::SCHEMA_VERSION;
use noctis_mcp_gw::memory::store::MemoryStore;
use noctis_mcp_gw::monitor::updater::apply_update;
use noctis_mcp_gw::policy::Policy;
use noctis_mcp_gw::tools::build_registry;
use serde_json::{Value, json};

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
async fn standard_v1_runtime_guards_supersedes_keys_recall_and_project_details() {
    let dir = std::env::temp_dir().join(format!("noctis_std_v1_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let ctx = AppContext::new(Policy {
        memory_db: dir.join("mem.db"),
        audit_log: None,
        ..Policy::default()
    });
    let agy = CallerContext::local_stdio("agy-main");
    let hermes = CallerContext::local_stdio("hermes-main");

    // 1. Validasi keras v1.0: source kosong, key uppercase/terlalu panjang, dan >2048 B wajib ditolak
    let (err, txt) = call_tool(&ctx, &agy, "mem_write", json!({
        "project": "p1", "key": "valid-key", "content": "isi", "source": "   "
    })).await;
    assert!(err && txt.contains("source memori wajib"), "{txt}");

    let (err, txt) = call_tool(&ctx, &agy, "mem_write", json!({
        "project": "p1", "key": "BadKey", "content": "isi", "source": "docs/STANDARD.md"
    })).await;
    assert!(err && txt.contains("melanggar standar v1.0"), "{txt}");

    let (err, txt) = call_tool(&ctx, &agy, "mem_write", json!({
        "project": "p1", "key": "too-big", "content": "a".repeat(2049), "source": "docs/STANDARD.md"
    })).await;
    assert!(err && txt.contains("2049 byte > maks 2048 byte"), "{txt}");

    // 2. Strict CAS: entri baru boleh tanpa expected_version; overwrite tanpa expected_version/force ditolak
    let (err, txt) = call_tool(&ctx, &agy, "mem_write", json!({
        "project": "p1", "key": "auth-policy", "kind": "decision",
        "content": "Pakai Argon2id", "source": "src/auth.rs"
    })).await;
    assert!(!err, "{txt}");

    let (err, txt) = call_tool(&ctx, &hermes, "mem_write", json!({
        "project": "p1", "key": "auth-policy", "kind": "decision",
        "content": "Timpa diam-diam", "source": "src/auth.rs"
    })).await;
    assert!(err && txt.contains("409 CAS_CONFLICT") && txt.contains("expected_version=1"), "{txt}");

    // 3. Supersedes mengarsipkan key lama secara atomik
    let (err, txt) = call_tool(&ctx, &agy, "mem_write", json!({
        "project": "p1", "key": "auth-policy-v2", "kind": "decision",
        "content": "Pakai Argon2id + Ed25519", "source": "src/auth.rs",
        "supersedes": ["auth-policy"]
    })).await;
    assert!(!err, "{txt}");
    let saved: Value = serde_json::from_str(&txt).unwrap();
    assert_eq!(saved["superseded"], json!(["auth-policy"]));

    // 4. mem_recall tanpa query & keys otomatis summary_only=true + sertakan stale & age_days
    let (err, txt) = call_tool(&ctx, &agy, "mem_recall", json!({ "project": "p1" })).await;
    assert!(!err, "{txt}");
    let summary: Value = serde_json::from_str(&txt).unwrap();
    assert_eq!(summary["summary_only"], json!(true));
    assert_eq!(summary["count"], json!(1));
    assert_eq!(summary["records"][0]["key"], json!("auth-policy-v2"));
    assert_eq!(summary["records"][0]["stale"], json!(false));
    assert!(summary["records"][0]["preview"].as_str().is_some());

    // 5. mem_recall(keys=[...]) mengambil tepat konten penuh (summary_only default false)
    let (err, txt) = call_tool(&ctx, &agy, "mem_recall", json!({
        "project": "p1", "keys": ["auth-policy-v2", "auth-policy"]
    })).await;
    assert!(!err, "{txt}");
    let exact: Value = serde_json::from_str(&txt).unwrap();
    assert_eq!(exact["summary_only"], json!(false));
    assert_eq!(exact["count"], json!(1));
    assert_eq!(exact["records"][0]["content"], json!("Pakai Argon2id + Ed25519"));

    // 6. gw_status tetap mempertahankan projects: string[] DAN menambah project_details
    let (err, txt) = call_tool(&ctx, &agy, "gw_status", json!({})).await;
    assert!(!err, "{txt}");
    let st: Value = serde_json::from_str(&txt).unwrap();
    assert_eq!(st["memory_stats"]["projects"], json!(["p1"]));
    assert_eq!(st["memory_stats"]["project_details"][0]["project"], json!("p1"));
    assert_eq!(st["memory_stats"]["project_details"][0]["active"], json!(1));
    assert!(st["memory_stats"]["project_details"][0]["last_updated_at"].as_i64().unwrap() > 0);

    // 7. Secret-guard menolak token/private key di content maupun source
    let (err, txt) = call_tool(&ctx, &agy, "mem_write", json!({
        "project": "p1", "key": "leak-test", "content": "token ghp_1234567890abcdef", "source": "docs/STANDARD.md"
    })).await;
    assert!(err && txt.contains("pola secret"), "{txt}");

    let (err, txt) = call_tool(&ctx, &agy, "mem_write", json!({
        "project": "p1", "key": "leak-pem", "content": "-----BEGIN PRIVATE KEY-----\nabc\n-----END PRIVATE KEY-----", "source": "docs/STANDARD.md"
    })).await;
    assert!(err && txt.contains("PEM private key"), "{txt}");

    // 8. Linter v1.0 lulus (ok=true) pada seluruh data patuh
    let report = lint_memories(&ctx.memory, Some("p1"), 2048).unwrap();
    assert!(report.ok, "lint harus lulus: {:?}", report.violations);
    assert_eq!(report.stats.active_checked, 1);
    assert_eq!(report.stats.archived_count, 1);

    // 9. PRAGMA user_version: DB diberi tanda SCHEMA_VERSION & binary lama menolak DB versi lebih tinggi
    let conn = rusqlite::Connection::open(dir.join("mem.db")).unwrap();
    let uv: u32 = conn.query_row("PRAGMA user_version", [], |r| r.get(0)).unwrap();
    assert_eq!(uv, SCHEMA_VERSION);
    let future_ver = SCHEMA_VERSION + 1;
    conn.execute_batch(&format!("PRAGMA user_version = {future_ver};")).unwrap();
    drop(conn);
    let reopened = MemoryStore::new(dir.join("mem.db"));
    let err = reopened.recall(Some("p1"), None, None, 5).unwrap_err();
    assert!(err.contains("lebih baru dari binary ini"), "{err}");

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn standard_v1_secret_guard_blocks_custom_and_cloud_tokens_without_false_positives() {
    let blocked = [
        "kunci Mid-server-AbCdEf1234567890",
        "sandbox SB-Mid-server-9988776655",
        "tunnel eyJhIjoiMTIzNDU2Nzg5MCJ9",
        "gitlab glpat-abcdef1234567890",
        "radius_secret=SuperRahasiaRadius99",
        "shared_secret=\"MyProdSharedSecret123\"",
        "cf_tunnel_token=AbCdEfGhIjKlMnOpQrSt",
        "aws AKIAIOSFODNN7EXAMPLE",
        "google AIzaSyD-1234567890abcdefGHIJKLMN0123456",
    ];
    for sample in blocked {
        assert!(
            detect_secret_pattern(sample).is_some(),
            "pola secret harus diblokir: {sample}"
        );
    }

    let allowed = [
        "radius_secret=<GANTI_SECRET_RADIUS>",
        "Authorization: Bearer <TOKEN_CONTOH>",
        "Ringkasan arsitektur v0.8.3: hash-chain audit.jsonl + fail-closed CSPRNG",
    ];
    for sample in allowed {
        assert!(
            detect_secret_pattern(sample).is_none(),
            "teks aman tidak boleh kena false-positive: {sample}"
        );
    }
}

#[tokio::test]
async fn standard_v1_same_agent_cas_and_updater_fail_closed_and_audit_chain() {
    let dir = std::env::temp_dir().join(format!("noctis_std_v1_extra_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let audit_path = dir.join("audit.jsonl");
    let ctx = AppContext::new(Policy {
        memory_db: dir.join("mem.db"),
        audit_log: Some(audit_path.clone()),
        update_enabled: true,
        update_public_key_hex: None,
        ..Policy::default()
    });
    let agy = CallerContext::local_stdio("agy-main");

    // 1. Strict CAS berlaku juga untuk agen yang sama
    let (err, txt) = call_tool(&ctx, &agy, "mem_write", json!({
        "project": "p2", "key": "deploy-plan", "content": "v1", "source": "docs/STANDARD.md"
    })).await;
    assert!(!err, "{txt}");
    let (err, txt) = call_tool(&ctx, &agy, "mem_write", json!({
        "project": "p2", "key": "deploy-plan", "content": "v2 lupa cas", "source": "docs/STANDARD.md"
    })).await;
    assert!(err && txt.contains("409 CAS_CONFLICT"), "{txt}");
    let (err, txt) = call_tool(&ctx, &agy, "mem_write", json!({
        "project": "p2", "key": "deploy-plan", "content": "v2 sadar cas",
        "source": "docs/STANDARD.md", "expected_version": 1
    })).await;
    assert!(!err, "{txt}");

    // 2. Self-update fail-closed saat update_enabled=true tetapi update_public_key_hex kosong
    let admin = MonitorCaller {
        agent_id: "ops-admin".into(),
        role: MonitorRole::Admin,
        allowed_projects: vec!["*".into()],
    };
    let upd_err = apply_update(&ctx, &admin).await.unwrap_err();
    assert!(upd_err.contains("update_public_key_hex"), "{upd_err}");

    // 3. Rantai hash audit.jsonl terverifikasi utuh setelah panggilan MCP & deteksi tamper
    let rep = verify_audit_chain(Some(&audit_path)).unwrap();
    assert!(rep.ok && rep.chained_entries >= 3 && rep.starts_at_genesis, "{rep:?}");
    let raw = std::fs::read_to_string(&audit_path).unwrap();
    std::fs::write(&audit_path, raw.replacen("deploy-plan", "deploy-xlan", 1)).unwrap();
    let bad = verify_audit_chain(Some(&audit_path)).unwrap();
    assert!(!bad.ok);

    let _ = std::fs::remove_dir_all(&dir);
}
