mod ops;

use crate::helpers::auth::{MonitorTokenEntry, TokenPolicyEntry};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

/// Kebijakan batas keamanan, isolasi multi-project, auth HTTP, & anggaran token `noctis-mcp-gw`.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Policy {
    pub allowed_hosts: Vec<String>,
    /// Daftar port lokal yang diizinkan (default: port dev UI `[5173, 4173, 3000, 8080]`).
    pub allowed_ports: Vec<u16>,
    /// Opt-in eksplisit untuk mengizinkan semua port pada `allowed_hosts` (abaikan `allowed_ports`).
    pub allow_all_local_ports: bool,
    pub output_dir: PathBuf,
    pub memory_db: PathBuf,
    pub audit_log: Option<PathBuf>,
    pub chromium_bin: PathBuf,
    pub require_project_scope: bool,
    pub locked_project: Option<String>,
    /// Daftar token Bearer (hash SHA-256) untuk mode Streamable HTTP daemon (`--http`).
    pub auth_tokens: Vec<TokenPolicyEntry>,
    /// Daftar token khusus dashboard monitoring & `/metrics` (hash SHA-256, terpisah dari MCP).
    pub monitor_tokens: Vec<MonitorTokenEntry>,
    /// Opt-in untuk mengizinkan self-update binary dari UI monitor (khusus role `admin`).
    pub update_enabled: bool,
    /// Repo GitHub Releases sumber self-update (format `owner/repo`).
    pub update_repo: String,
    /// Public key Ed25519 (64 hex chars) untuk verifikasi `SHA256SUMS.sig`; wajib cocok bila diisi.
    pub update_public_key_hex: Option<String>,
    /// URL webhook alert opsional (Discord/Slack/Telegram/generic HTTPS publik).
    pub alert_webhook_url: Option<String>,
    /// Opt-in khusus pengujian lokal agar webhook boleh mengarah ke `http://127.0.0.1` / `localhost`.
    pub allow_local_webhook: bool,
    /// Ambang batas jumlah error per menit untuk memicu webhook alert.
    pub alert_error_threshold: usize,
    pub default_claim_ttl_secs: u64,
    /// Batas keras (hard cap) durasi total satu lease termasuk semua perpanjangan heartbeat.
    pub max_claim_duration_secs: u64,
    /// Jika true, setiap mutasi `mem_write` & `doc_render` wajib membawa `(resource, lease_token)` valid.
    pub require_lease_for_writes: bool,
    /// Jika true, setiap `coord_claim` otomatis mewajibkan bukti progres (`progress_step`/`progress_hash`) pada `renew`.
    pub require_progress_heartbeat: bool,
    pub max_concurrent_pages: usize,
    pub http_rpm_per_agent: usize,
    pub max_audit_bytes: u64,
    pub browser_idle_secs: u64,
    pub action_timeout_ms: u64,
    pub max_text_bytes: usize,
    pub max_image_width: u32,
    pub jpeg_quality: u8,
    pub max_actions_per_call: usize,
    pub max_memory_results: usize,
    pub max_memory_content_bytes: usize,
    /// TTL default (detik) untuk memori `kind="checkpoint"` bila `ttl_secs` tidak diisi (0 = tanpa TTL).
    pub default_checkpoint_ttl_secs: u64,
    /// Interval (detik) pembersihan berkala memori & claim kadaluwarsa di daemon (0 = nonaktif).
    pub auto_purge_interval_secs: u64,
}

impl Default for Policy {
    fn default() -> Self {
        Self {
            allowed_hosts: vec!["localhost".into(), "127.0.0.1".into()],
            allowed_ports: vec![5173, 4173, 3000, 8080],
            allow_all_local_ports: false,
            output_dir: PathBuf::from("./output"),
            memory_db: PathBuf::from("./memory.db"),
            audit_log: Some(PathBuf::from("./audit.jsonl")),
            chromium_bin: detect_chromium_bin(),
            require_project_scope: true,
            locked_project: None,
            auth_tokens: Vec::new(),
            monitor_tokens: Vec::new(),
            update_enabled: false,
            update_repo: "sekadau-online/noctis-mcp-gw".into(),
            update_public_key_hex: option_env!("NOCTIS_UPDATE_PUBLIC_KEY_HEX")
                .map(str::trim)
                .filter(|s| s.len() == 64)
                .map(str::to_string),
            alert_webhook_url: None,
            allow_local_webhook: false,
            alert_error_threshold: 5,
            default_claim_ttl_secs: 300,
            max_claim_duration_secs: 1_800,
            require_lease_for_writes: false,
            require_progress_heartbeat: false,
            max_concurrent_pages: 2,
            http_rpm_per_agent: 120,
            max_audit_bytes: 10 * 1024 * 1024,
            browser_idle_secs: 180,
            action_timeout_ms: 12_000,
            max_text_bytes: 8_192,
            max_image_width: 1_024,
            jpeg_quality: 75,
            max_actions_per_call: 15,
            max_memory_results: 8,
            max_memory_content_bytes: 2_048,
            default_checkpoint_ttl_secs: 604_800,
            auto_purge_interval_secs: 600,
        }
    }
}

/// Deteksi otomatis path binary Chromium/Chrome pada lokasi standar Linux.
pub fn detect_chromium_bin() -> PathBuf {
    for cand in [
        "/usr/bin/chromium",
        "/usr/bin/chromium-browser",
        "/usr/bin/google-chrome",
        "/usr/bin/google-chrome-stable",
    ] {
        let p = Path::new(cand);
        if p.exists() {
            return p.to_path_buf();
        }
    }
    PathBuf::from("chromium")
}
