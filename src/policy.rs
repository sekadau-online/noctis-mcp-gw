use crate::helpers::auth::{CallerContext, MonitorTokenEntry, TokenPolicyEntry};
use crate::helpers::path_guard::validate_project_id;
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
    /// URL webhook alert opsional (Discord/Slack/Telegram/generic HTTPS) untuk notifikasi lonjakan error / login gagal.
    pub alert_webhook_url: Option<String>,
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

impl Policy {
    /// Muat policy JSON; path relatif di-resolve terhadap direktori `policy.json` (bukan `cwd`).
    pub fn load(path: Option<&Path>) -> Result<Self, String> {
        let mut p = match path {
            Some(fp) => {
                let raw = std::fs::read_to_string(fp)
                    .map_err(|e| format!("gagal membaca policy {}: {e}", fp.display()))?;
                let mut loaded = serde_json::from_str::<Self>(&raw)
                    .map_err(|e| format!("format policy {} tidak valid: {e}", fp.display()))?;
                let base_dir = fp
                    .parent()
                    .filter(|d| !d.as_os_str().is_empty())
                    .map(Path::to_path_buf)
                    .unwrap_or_else(|| PathBuf::from("."));
                loaded.resolve_relative_paths(&base_dir);
                loaded
            }
            None => Self::default(),
        };
        p.sanitize()?;
        Ok(p)
    }

    pub fn lock_project(&mut self, proj: &str) -> Result<(), String> {
        self.locked_project = Some(validate_project_id(proj)?);
        Ok(())
    }

    /// Resolusi namespace `project` sekaligus cek izin proyek milik `caller`.
    pub fn resolve_project(
        &self,
        requested: Option<&str>,
        caller: &CallerContext,
    ) -> Result<Option<String>, String> {
        let req = requested.map(str::trim).filter(|s| !s.is_empty());
        let resolved = if let Some(ref locked) = self.locked_project {
            if let Some(r) = req
                && r != locked {
                    return Err(format!(
                        "akses lintas proyek ditolak: sesi terkunci pada project '{locked}', bukan '{r}'"
                    ));
                }
            Some(locked.clone())
        } else {
            match req {
                Some("*") if !self.require_project_scope && caller.allowed_projects.is_empty() => None,
                Some("*") => return Err("wildcard '*' ditolak saat isolasi proyek aktif".into()),
                Some(r) => Some(validate_project_id(r)?),
                None if self.require_project_scope => {
                    return Err("field 'project' wajib diisi (isolasi multi-project aktif)".into());
                }
                None => None,
            }
        };
        if let Some(ref p) = resolved {
            caller.check_project_allowed(p)?;
        }
        Ok(resolved)
    }

    fn resolve_relative_paths(&mut self, base_dir: &Path) {
        if self.output_dir.is_relative() {
            self.output_dir = base_dir.join(&self.output_dir);
        }
        if self.memory_db.is_relative() {
            self.memory_db = base_dir.join(&self.memory_db);
        }
        if let Some(ref log) = self.audit_log
            && log.is_relative() {
                self.audit_log = Some(base_dir.join(log));
            }
    }

    fn sanitize(&mut self) -> Result<(), String> {
        if self.allowed_hosts.is_empty() {
            self.allowed_hosts = vec!["localhost".into(), "127.0.0.1".into()];
        }
        self.allowed_hosts = self
            .allowed_hosts
            .iter()
            .map(|h| h.trim().to_ascii_lowercase())
            .filter(|h| !h.is_empty())
            .collect();
        if let Some(ref lp) = self.locked_project {
            self.locked_project = Some(validate_project_id(lp)?);
        }
        self.default_claim_ttl_secs = self.default_claim_ttl_secs.clamp(15, 3_600);
        self.max_claim_duration_secs = self.max_claim_duration_secs.clamp(60, 14_400);
        self.max_concurrent_pages = self.max_concurrent_pages.clamp(1, 8);
        self.http_rpm_per_agent = self.http_rpm_per_agent.clamp(5, 6_000);
        self.max_audit_bytes = self.max_audit_bytes.clamp(65_536, 100 * 1024 * 1024);
        self.max_text_bytes = self.max_text_bytes.clamp(512, 65_536);
        self.max_image_width = self.max_image_width.clamp(320, 2_048);
        self.jpeg_quality = self.jpeg_quality.clamp(40, 95);
        self.action_timeout_ms = self.action_timeout_ms.clamp(1_000, 60_000);
        self.browser_idle_secs = self.browser_idle_secs.clamp(15, 3_600);
        self.max_actions_per_call = self.max_actions_per_call.clamp(1, 50);
        self.max_memory_results = self.max_memory_results.clamp(1, 30);
        self.max_memory_content_bytes = self.max_memory_content_bytes.clamp(256, 8_192);
        self.default_checkpoint_ttl_secs = self.default_checkpoint_ttl_secs.min(365 * 86_400);
        self.auto_purge_interval_secs = self.auto_purge_interval_secs.min(86_400);
        self.alert_error_threshold = self.alert_error_threshold.clamp(1, 500);
        if self.update_repo.trim().is_empty() {
            self.update_repo = "sekadau-online/noctis-mcp-gw".into();
        }
        Ok(())
    }
}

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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolves_relative_paths_and_enforces_project_scope() {
        let dir = std::env::temp_dir().join(format!("noctis_pol_dir_{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        let fp = dir.join("policy.json");
        std::fs::write(&fp, r#"{"output_dir":"./out","memory_db":"./mem.db","audit_log":"./a.jsonl"}"#).unwrap();

        let p = Policy::load(Some(&fp)).unwrap();
        let caller = CallerContext::local_stdio("agent-a");
        assert_eq!(p.output_dir, dir.join("./out"));
        assert!(p.resolve_project(None, &caller).is_err());
        assert_eq!(p.resolve_project(Some("proj-a"), &caller).unwrap(), Some("proj-a".into()));

        let mut locked = p.clone();
        locked.lock_project("proj-a").unwrap();
        assert_eq!(locked.resolve_project(None, &caller).unwrap(), Some("proj-a".into()));
        assert!(locked.resolve_project(Some("proj-b"), &caller).is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
