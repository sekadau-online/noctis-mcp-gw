use crate::browser::launcher::BrowserPool;
use crate::helpers::audit::AuditLogger;
use crate::helpers::auth::CallerContext;
use crate::helpers::rate_limit::RateLimiter;
use crate::mcp::protocol::{ToolDef, ToolResult};
use crate::memory::store::MemoryStore;
use crate::policy::Policy;
use serde_json::Value;
use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;

pub type BoxFuture<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

/// Konteks bersama yang dipakai semua tool MCP secara reusable.
#[derive(Clone)]
pub struct AppContext {
    pub policy: Arc<Policy>,
    pub browser: BrowserPool,
    pub memory: MemoryStore,
    pub audit: AuditLogger,
    pub rate_limiter: RateLimiter,
}

impl AppContext {
    pub fn new(policy: Policy) -> Self {
        let browser = BrowserPool::new(
            policy.chromium_bin.clone(),
            policy.browser_idle_secs,
            policy.max_concurrent_pages,
        );
        let memory = MemoryStore::new(policy.memory_db.clone());
        let audit = AuditLogger::new(policy.audit_log.clone(), policy.max_audit_bytes);
        let rate_limiter = RateLimiter::new(policy.http_rpm_per_agent);
        Self { policy: Arc::new(policy), browser, memory, audit, rate_limiter }
    }
}

/// Kontrak satu tool MCP modular (menerima `CallerContext` agar identitas & peran terverifikasi).
pub trait Tool: Send + Sync {
    fn def(&self) -> ToolDef;
    fn run<'a>(
        &'a self,
        args: Value,
        ctx: &'a AppContext,
        caller: &'a CallerContext,
    ) -> BoxFuture<'a, ToolResult>;
}

/// Registri tool tunggal: sumber kebenaran untuk `tools/list`, `tools/call`, dan `MAP.md`.
pub struct ToolRegistry {
    tools: Vec<Box<dyn Tool>>,
}

impl ToolRegistry {
    pub fn new() -> Self {
        Self { tools: Vec::new() }
    }

    pub fn register<T: Tool + 'static>(&mut self, tool: T) {
        self.tools.push(Box::new(tool));
    }

    pub fn definitions(&self) -> Vec<ToolDef> {
        self.tools.iter().map(|t| t.def()).collect()
    }

    pub async fn call(
        &self,
        name: &str,
        args: Value,
        ctx: &AppContext,
        caller: &CallerContext,
    ) -> Option<ToolResult> {
        let tool = self.tools.iter().find(|t| t.def().name == name)?;
        Some(tool.run(args, ctx, caller).await)
    }
}

impl Default for ToolRegistry {
    fn default() -> Self {
        Self::new()
    }
}
