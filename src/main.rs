use noctis_mcp_gw::cli::{run_audit_summary, run_check_claims, run_cli_recall, run_lint_memory};
use noctis_mcp_gw::helpers::auth::{CallerContext, sha256_hex};
use noctis_mcp_gw::helpers::setup::{
    default_agy_mcp_config, default_data_dir, init_data_dir, register_agy_mcp,
};
use noctis_mcp_gw::map_sync::write_map;
use noctis_mcp_gw::mcp::http_server::run_http;
use noctis_mcp_gw::mcp::registry::AppContext;
use noctis_mcp_gw::mcp::server::run_stdio;
use noctis_mcp_gw::memory::portability::{ImportMode, export_to_file, import_bundle_json};
use noctis_mcp_gw::monitor::keygen::generate_ed25519_keypair;
use noctis_mcp_gw::monitor::server::run_dashboard;
use noctis_mcp_gw::monitor::service::{install_service, uninstall_service};
use noctis_mcp_gw::policy::Policy;
use noctis_mcp_gw::tools::build_registry;
use std::path::PathBuf;
use std::sync::Arc;

#[tokio::main]
async fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.iter().any(|a| a == "--help" || a == "-h") {
        print_help();
        return;
    }
    if let Some(secret) = parse_flag_value(&args, "--hash-token") {
        println!("{}", sha256_hex(&secret));
        return;
    }
    if args.iter().any(|a| a == "--gen-signing-key") {
        match generate_ed25519_keypair() {
            Ok(kp) => println!(
                "# Simpan ke GitHub Secret NOCTIS_UPDATE_SIGNING_KEY:\n{}\n# Simpan ke policy.json -> update_public_key_hex (atau env build NOCTIS_UPDATE_PUBLIC_KEY_HEX):\n{}",
                kp.private_pem, kp.public_hex
            ),
            Err(e) => fatal(&e),
        }
        return;
    }
    if args.iter().any(|a| a == "--uninstall-service") {
        match uninstall_service() {
            Ok(v) => println!("{}", serde_json::to_string_pretty(&v).unwrap_or_default()),
            Err(e) => fatal(&e),
        }
        return;
    }
    if args.iter().any(|a| a == "--sync-map") {
        let root = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."));
        match write_map(&root) {
            Ok(p) => println!("MAP disinkronkan: {}", p.display()),
            Err(e) => fatal(&e),
        }
        return;
    }
    if args.iter().any(|a| a == "--init") {
        run_init(&args);
        return;
    }

    let is_setup_cmd = args.iter().any(|a| a == "--setup");
    let dash_addr = parse_flag_value(&args, "--dashboard")
        .or_else(|| is_setup_cmd.then(|| "127.0.0.1:8788".into()));
    let quick_setup = is_setup_cmd || args.iter().any(|a| a == "--quick-setup");

    let explicit_policy = parse_flag_value(&args, "--policy")
        .or_else(|| std::env::var("NOCTIS_POLICY").ok())
        .map(PathBuf::from);
    let resolved_policy_path = explicit_policy.clone().or_else(|| {
        if dash_addr.is_some() {
            let local = PathBuf::from("./policy.json");
            if local.exists() {
                Some(local)
            } else {
                default_data_dir().ok().map(|d| d.join("policy.json"))
            }
        } else {
            None
        }
    });

    let mut policy = match resolved_policy_path.as_deref() {
        Some(p) if p.exists() => Policy::load(Some(p)).unwrap_or_else(|e| fatal(&e)),
        Some(_) if dash_addr.is_some() => Policy::default(),
        Some(p) => Policy::load(Some(p)).unwrap_or_else(|e| fatal(&e)),
        None => Policy::load(None).unwrap_or_else(|e| fatal(&e)),
    };
    let cli_project =
        parse_flag_value(&args, "--project").or_else(|| std::env::var("NOCTIS_PROJECT").ok());
    if let Some(ref proj) = cli_project
        && let Err(e) = policy.lock_project(proj)
    {
        fatal(&format!("nilai --project tidak valid: {e}"));
    }

    if args.iter().any(|a| a == "--install-service") {
        let p = resolved_policy_path
            .clone()
            .unwrap_or_else(|| default_data_dir().map(|d| d.join("policy.json")).unwrap_or_else(|_| PathBuf::from("./policy.json")));
        let bind = dash_addr.as_deref().unwrap_or("127.0.0.1:8788");
        match install_service(&p, bind) {
            Ok(v) => println!("{}", serde_json::to_string_pretty(&v).unwrap_or_default()),
            Err(e) => fatal(&e),
        }
        return;
    }

    let ctx = AppContext::new(policy);

    if args.iter().any(|a| a == "--vacuum") {
        match ctx.memory.vacuum() {
            Ok((m, c)) => println!("Vacuum selesai: {m} memori kadaluwarsa & {c} claim kadaluwarsa dihapus"),
            Err(e) => fatal(&e),
        }
        return;
    }
    if args.iter().any(|a| a == "--lint-memory") {
        match run_lint_memory(&ctx, cli_project.as_deref()) {
            Ok(true) => {}
            Ok(false) => std::process::exit(2),
            Err(e) => fatal(&e),
        }
        return;
    }
    if let Some(proj_arg) = parse_flag_value(&args, "--recall") {
        if let Err(e) = run_cli_recall(&ctx, &args, &proj_arg) {
            fatal(&e);
        }
        return;
    }
    if args.iter().any(|a| a == "--audit-summary") {
        if let Err(e) = run_audit_summary(&ctx, &args, cli_project.as_deref()) {
            fatal(&e);
        }
        return;
    }
    if let Some(pos) = args.iter().position(|a| a == "--check-claims") {
        match run_check_claims(&ctx, &args, pos, cli_project.as_deref()) {
            Ok(true) => {}
            Ok(false) => std::process::exit(2),
            Err(e) => fatal(&e),
        }
        return;
    }
    if let Some(out_file) = parse_flag_value(&args, "--export") {
        match export_to_file(&ctx.memory, cli_project.as_deref(), &PathBuf::from(&out_file)) {
            Ok(n) => println!("Berhasil ekspor {n} memori ke {out_file}"),
            Err(e) => fatal(&e),
        }
        return;
    }
    if let Some(in_file) = parse_flag_value(&args, "--import") {
        let mode = match parse_flag_value(&args, "--mode").as_deref() {
            Some("overwrite") => ImportMode::Overwrite,
            _ => ImportMode::Merge,
        };
        let raw = std::fs::read_to_string(&in_file)
            .unwrap_or_else(|e| fatal(&format!("gagal baca {in_file}: {e}")));
        match import_bundle_json(&ctx.memory, &raw, mode) {
            Ok(r) => println!(
                "Impor selesai ({mode:?}): inserted={}, updated={}, skipped={}",
                r.inserted, r.updated, r.skipped
            ),
            Err(e) => fatal(&e),
        }
        return;
    }

    let registry = Arc::new(build_registry());
    if let Some(bind_addr) = dash_addr {
        if let Err(e) = run_dashboard(&bind_addr, ctx, resolved_policy_path, quick_setup).await {
            fatal(&e);
        }
        return;
    }
    if let Some(bind_addr) = parse_flag_value(&args, "--http") {
        if let Err(e) = run_http(&bind_addr, registry, ctx).await {
            fatal(&e);
        }
        return;
    }

    let agent_id = parse_flag_value(&args, "--agent")
        .or_else(|| std::env::var("NOCTIS_AGENT").ok())
        .unwrap_or_else(|| "local-stdio".into());
    let caller = CallerContext::local_stdio(agent_id);
    if let Err(e) = run_stdio(&registry, &ctx, &caller).await {
        fatal(&format!("noctis-mcp-gw berhenti dengan error: {e}"));
    }
}

fn run_init(args: &[String]) {
    let data_dir = parse_flag_value(args, "--data-dir")
        .map(PathBuf::from)
        .unwrap_or_else(|| default_data_dir().unwrap_or_else(|e| fatal(&e)));
    let force = args.iter().any(|a| a == "--force");
    let out = init_data_dir(&data_dir, force).unwrap_or_else(|e| fatal(&e));
    println!(
        "Folder data privat siap: {}\nPolicy {}: {}",
        out.data_dir.display(),
        if out.created_policy { "dibuat" } else { "sudah ada (dipertahankan)" },
        out.policy_path.display()
    );
    if args.iter().any(|a| a == "--register-agy") {
        let cfg = parse_flag_value(args, "--mcp-config")
            .map(PathBuf::from)
            .unwrap_or_else(|| default_agy_mcp_config().unwrap_or_else(|e| fatal(&e)));
        let exe = std::env::current_exe().unwrap_or_else(|e| fatal(&format!("gagal baca path binary: {e}")));
        let agent = parse_flag_value(args, "--agent").unwrap_or_else(|| "agy-main".into());
        register_agy_mcp(&cfg, &exe, &out.policy_path, &agent).unwrap_or_else(|e| fatal(&e));
        println!("Terdaftar di MCP config: {}", cfg.display());
    }
}

fn parse_flag_value(args: &[String], flag: &str) -> Option<String> {
    args.windows(2).find(|w| w[0] == flag).map(|w| w[1].clone())
}

fn fatal(msg: &str) -> ! {
    eprintln!("error: {msg}");
    std::process::exit(1);
}

fn print_help() {
    println!(
        "noctis-mcp-gw {}\n\nOpsi:\n  --init                Buat folder data privat (~/.local/share/noctis-mcp-gw) & policy.json aman\n  --register-agy        Gabungkan dengan --init untuk mendaftarkan ke ~/.gemini/config/mcp_config.json\n  --data-dir <DIR>      Folder data kustom untuk --init (opsional)\n  --force               Timpa policy.json yang sudah ada saat --init\n  --policy <FILE>       Muat file policy JSON (atau env NOCTIS_POLICY)\n  --project <NAME>      Kunci sesi ke 1 proyek / filter --export (atau env NOCTIS_PROJECT)\n  --agent <ID>          Identitas agen untuk stdio / --register-agy (atau env NOCTIS_AGENT)\n  --http <HOST:PORT>      Jalankan Streamable HTTP daemon (/mcp + /health + /monitor bila monitor_tokens diisi)
  --dashboard <HOST:PORT> Jalankan Web Dashboard & /metrics (masuk First-Run Setup bila belum ada monitor_tokens)
  --setup                 Shortcut: jalankan First-Run Setup Wizard di http://127.0.0.1:8788/monitor (auto-buka browser)
  --quick-setup           Gabungkan dengan --dashboard 127.0.0.1:<PORT> untuk lewati kode setup 1x pakai
  --install-service       Pasang background service OS (systemd --user / LaunchAgent) untuk dashboard
  --uninstall-service     Hapus background service dashboard OS
  --gen-signing-key       Buat pasangan kunci Ed25519 (PEM untuk GitHub Secret + public_hex untuk verifikasi update)\n  --hash-token <SECRET> Cetak SHA-256 hex untuk field auth_tokens di policy.json\n  --export <FILE>       Ekspor memori SQLite ke JSON portabel\n  --import <FILE>       Impor memori dari JSON (--mode merge|overwrite)\n  --vacuum              Bersihkan memori/claim kadaluwarsa & padatkan SQLite
  --lint-memory         Validasi integritas memori terhadap standar v1.0 (exit 2 bila melanggar)
  --recall <PROJECT>    Ambil ringkasan/entri memori lewat shell (--summary|--full, --kind, --query, --keys, --limit)
  --audit-summary       Ringkas audit.jsonl per agen/tool/proyek tanpa skrip tambahan
  --check-claims <RES..> Cek konflik claim aktif agen lain (0 token; exit 2 bila konflik, ideal untuk pre-commit)
  --sync-map            Regenerasi MAP.md dari struktur src/ & registri tool\n  -h, --help            Tampilkan bantuan ini",
        env!("CARGO_PKG_VERSION")
    );
}
