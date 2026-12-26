use crate::helpers::auth::sha256_hex;
use crate::helpers::entropy::random_hex_with_domain;
use crate::helpers::rate_limit::RateLimiter;
use crate::mcp::registry::AppContext;
use crate::monitor::sessions::MonitorSessionStore;
use crate::policy::Policy;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, RwLock};

/// Batas ketat percobaan login & setup per IP per menit (anti brute-force & anti global-DoS).
pub const MONITOR_LOGIN_RPM_PER_IP: usize = 8;

/// State runtime monitor yang mendukung hot-reload `Policy` setelah wizard setup / kelola token.
#[derive(Clone)]
pub struct MonitorRuntime {
    ctx: Arc<RwLock<AppContext>>,
    pub policy_path: Option<PathBuf>,
    pub sessions: MonitorSessionStore,
    pub login_limiter: RateLimiter,
    setup_code_sha256: Arc<Mutex<Option<String>>>,
    quick_setup: bool,
}

impl MonitorRuntime {
    pub fn from_context(
        ctx: AppContext,
        policy_path: Option<PathBuf>,
        quick_setup: bool,
    ) -> (Self, Option<String>) {
        let needs = ctx.policy.monitor_tokens.is_empty();
        let plain_code = if needs && !quick_setup {
            Some(generate_setup_code())
        } else {
            None
        };
        let hash = plain_code.as_deref().map(sha256_hex);
        let rt = Self {
            ctx: Arc::new(RwLock::new(ctx)),
            policy_path,
            sessions: MonitorSessionStore::new(),
            login_limiter: RateLimiter::new(MONITOR_LOGIN_RPM_PER_IP),
            setup_code_sha256: Arc::new(Mutex::new(hash)),
            quick_setup,
        };
        (rt, plain_code)
    }

    pub fn current_ctx(&self) -> AppContext {
        self.ctx.read().expect("monitor ctx lock rusak").clone()
    }

    pub fn needs_setup(&self) -> bool {
        self.current_ctx().policy.monitor_tokens.is_empty()
    }

    pub fn setup_requires_code(&self) -> bool {
        !self.quick_setup
    }

    pub fn verify_setup_code(&self, supplied: Option<&str>) -> Result<(), String> {
        if self.quick_setup {
            return Ok(());
        }
        let guard = self
            .setup_code_sha256
            .lock()
            .map_err(|_| "setup lock rusak".to_string())?;
        let Some(ref expected) = *guard else {
            return Err("kode setup tidak aktif".into());
        };
        let raw = supplied
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .ok_or_else(|| {
                "kode setup wajib diisi (lihat terminal saat menjalankan server)".to_string()
            })?;
        let incoming = sha256_hex(&raw.to_ascii_uppercase());
        if crate::helpers::auth::ct_eq(incoming.as_bytes(), expected.as_bytes()) {
            Ok(())
        } else {
            Err("kode setup tidak cocok".into())
        }
    }

    /// Hot-reload `AppContext` dengan `Policy` baru (otomatis mengunci mode setup bila token terisi).
    pub fn reload_policy(&self, policy: Policy) {
        let has_tokens = !policy.monitor_tokens.is_empty();
        let new_ctx = AppContext::new(policy);
        if let Ok(mut guard) = self.ctx.write() {
            *guard = new_ctx;
        }
        if has_tokens
            && let Ok(mut code) = self.setup_code_sha256.lock()
        {
            *code = None;
        }
    }
}

/// Pastikan alamat bind adalah loopback (`127.0.0.1`, `localhost`, `[::1]`) untuk mode setup aman.
pub fn is_loopback_bind(bind_addr: &str) -> bool {
    let low = bind_addr.trim().to_ascii_lowercase();
    low.starts_with("127.0.0.1:")
        || low.starts_with("localhost:")
        || low.starts_with("[::1]:")
}

fn generate_setup_code() -> String {
    let hex = random_hex_with_domain(8, "setup-code").to_ascii_uppercase();
    format!("SETUP-{}-{}", &hex[..4], &hex[4..8])
}
