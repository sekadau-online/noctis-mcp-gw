use crate::helpers::setup::{
    default_agy_mcp_config, default_data_dir, init_data_dir, register_agy_mcp,
};
use std::path::PathBuf;

/// Jalankan perintah CLI `--init` (dan opsional `--register-agy`).
pub fn run_init_cli(args: &[String]) -> Result<(), String> {
    let data_dir = parse_flag(args, "--data-dir")
        .map(PathBuf::from)
        .unwrap_or(default_data_dir()?);
    let force = args.iter().any(|a| a == "--force");
    let out = init_data_dir(&data_dir, force)?;
    println!(
        "Folder data privat siap: {}\nPolicy {}: {}",
        out.data_dir.display(),
        if out.created_policy {
            "dibuat"
        } else {
            "sudah ada (dipertahankan)"
        },
        out.policy_path.display()
    );
    if args.iter().any(|a| a == "--register-agy") {
        let cfg = parse_flag(args, "--mcp-config")
            .map(PathBuf::from)
            .unwrap_or(default_agy_mcp_config()?);
        let exe = std::env::current_exe().map_err(|e| format!("gagal baca path binary: {e}"))?;
        let agent = parse_flag(args, "--agent").unwrap_or_else(|| "agy-main".into());
        register_agy_mcp(&cfg, &exe, &out.policy_path, &agent)?;
        println!("Terdaftar di MCP config: {}", cfg.display());
    }
    Ok(())
}

/// Cetak panduan penggunaan CLI dengan format multi-baris rapi.
pub fn print_cli_help() {
    let lines = [
        format!("noctis-mcp-gw {}", env!("CARGO_PKG_VERSION")),
        String::new(),
        "Opsi:".into(),
        "  --init                  Buat folder data privat (~/.local/share/noctis-mcp-gw) & policy.json aman".into(),
        "  --register-agy          Gabungkan dengan --init untuk mendaftarkan ke ~/.gemini/config/mcp_config.json".into(),
        "  --data-dir <DIR>        Folder data kustom untuk --init (opsional)".into(),
        "  --force                 Timpa policy.json yang sudah ada saat --init".into(),
        "  --policy <FILE>         Muat file policy JSON (atau env NOCTIS_POLICY)".into(),
        "  --project <NAME>        Kunci sesi ke 1 proyek / filter --export (atau env NOCTIS_PROJECT)".into(),
        "  --agent <ID>            Identitas agen untuk stdio / --register-agy (atau env NOCTIS_AGENT)".into(),
        "  --http <HOST:PORT>      Jalankan Streamable HTTP daemon (/mcp + /health + /monitor bila monitor_tokens diisi)".into(),
        "  --dashboard <HOST:PORT> Jalankan Web Dashboard & /metrics (masuk First-Run Setup bila belum ada monitor_tokens)".into(),
        "  --setup                 Shortcut: jalankan First-Run Setup Wizard di http://127.0.0.1:8788/monitor".into(),
        "  --quick-setup           Gabungkan dengan --dashboard 127.0.0.1:<PORT> untuk lewati kode setup 1x pakai".into(),
        "  --install-service       Pasang background service OS (systemd --user / LaunchAgent) untuk dashboard".into(),
        "  --uninstall-service     Hapus background service dashboard OS".into(),
        "  --gen-signing-key       Buat pasangan kunci Ed25519 (PEM + public_hex untuk verifikasi update)".into(),
        "  --hash-token <SECRET>   Cetak SHA-256 hex untuk field auth_tokens di policy.json".into(),
        "  --export <FILE>         Ekspor memori SQLite ke JSON portabel".into(),
        "  --import <FILE>         Impor memori dari JSON (--mode merge|overwrite)".into(),
        "  --vacuum                Bersihkan memori/claim kadaluwarsa & padatkan SQLite".into(),
        "  --lint-memory           Validasi integritas memori terhadap standar v1.0 (exit 2 bila melanggar)".into(),
        "  --recall <PROJECT>      Ambil ringkasan/entri memori lewat shell (--summary|--full, --kind, --query, --keys, --limit)".into(),
        "  --audit-summary         Ringkas audit.jsonl per agen/tool/proyek tanpa skrip tambahan".into(),
        "  --verify-audit          Verifikasi integritas rantai SHA-256 tamper-evident pada audit.jsonl (exit 2 bila rusak)".into(),
        "  --check-claims <RES..>  Cek konflik claim aktif agen lain (0 token; exit 2 bila konflik)".into(),
        "  --sync-map              Regenerasi MAP.md dari struktur src/ & registri tool".into(),
        "  -h, --help              Tampilkan bantuan ini".into(),
    ];
    println!("{}", lines.join("\n"));
}

fn parse_flag(args: &[String], flag: &str) -> Option<String> {
    args.windows(2).find(|w| w[0] == flag).map(|w| w[1].clone())
}
