use crate::helpers::auth::{MonitorCaller, authenticate_monitor_token, extract_bearer};
use crate::helpers::entropy::random_hex;
use crate::mcp::http_codec::ParsedHttpRequest;
use crate::mcp::registry::AppContext;
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

pub const MONITOR_COOKIE_NAME: &str = "noctis_mon";
const SESSION_TTL: Duration = Duration::from_secs(8 * 3600);
const MAX_SESSIONS: usize = 128;

struct SessionEntry {
    caller: MonitorCaller,
    expires_at: Instant,
}

/// Penyimpan sesi cookie monitor di memori dengan TTL 8 jam & eviksi sesi tertua (bukan clear all).
#[derive(Clone, Default)]
pub struct MonitorSessionStore {
    inner: Arc<Mutex<HashMap<String, SessionEntry>>>,
}

impl MonitorSessionStore {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn create(&self, caller: MonitorCaller) -> Result<String, String> {
        let sid = generate_session_id()?;
        let now = Instant::now();
        if let Ok(mut map) = self.inner.lock() {
            map.retain(|_, v| v.expires_at > now);
            while map.len() >= MAX_SESSIONS {
                let oldest = map
                    .iter()
                    .min_by_key(|(_, entry)| entry.expires_at)
                    .map(|(k, _)| k.clone());
                match oldest {
                    Some(k) => {
                        map.remove(&k);
                    }
                    None => break,
                }
            }
            map.insert(
                sid.clone(),
                SessionEntry {
                    caller,
                    expires_at: now + SESSION_TTL,
                },
            );
        }
        Ok(sid)
    }

    pub fn get(&self, sid: &str) -> Option<MonitorCaller> {
        let now = Instant::now();
        let mut map = self.inner.lock().ok()?;
        let entry = map.get(sid)?;
        if entry.expires_at <= now {
            map.remove(sid);
            return None;
        }
        Some(entry.caller.clone())
    }

    pub fn revoke(&self, sid: &str) {
        if let Ok(mut map) = self.inner.lock() {
            map.remove(sid);
        }
    }
}

/// Tolak token di URL query (`?token=...`) agar kredensial tidak bocor ke riwayat/log proxy.
pub fn has_forbidden_query_token(path: &str) -> bool {
    let Some((_, qs)) = path.split_once('?') else {
        return false;
    };
    qs.split('&').any(|pair| {
        let key = pair
            .split('=')
            .next()
            .unwrap_or("")
            .trim()
            .to_ascii_lowercase();
        matches!(
            key.as_str(),
            "token" | "access_token" | "api_key" | "bearer" | "auth"
        )
    })
}

/// Ekstrak satu nilai cookie berdasarkan nama dari header `Cookie`.
pub fn extract_cookie<'a>(cookie_header: Option<&'a str>, name: &str) -> Option<&'a str> {
    let raw = cookie_header?;
    for part in raw.split(';') {
        let trimmed = part.trim();
        if let Some((k, v)) = trimmed.split_once('=')
            && k.trim() == name
            && !v.trim().is_empty()
        {
            return Some(v.trim());
        }
    }
    None
}

/// Autentikasi request monitor via `Authorization: Bearer <token>` atau cookie `HttpOnly`.
pub fn resolve_monitor_caller(
    req: &ParsedHttpRequest,
    ctx: &AppContext,
    sessions: &MonitorSessionStore,
) -> Result<MonitorCaller, (u16, String)> {
    if ctx.policy.monitor_tokens.is_empty() {
        return Err((
            503,
            "monitor nonaktif (fail-closed): monitor_tokens kosong".into(),
        ));
    }
    if has_forbidden_query_token(&req.path) {
        return Err((
            400,
            "token pada query URL ditolak demi keamanan; gunakan login atau header Authorization Bearer"
                .into(),
        ));
    }
    if let Some(bearer) = extract_bearer(req.auth_header.as_deref()) {
        return authenticate_monitor_token(bearer, &ctx.policy.monitor_tokens)
            .map_err(|e| (401, e));
    }
    if let Some(sid) = extract_cookie(req.cookie_header.as_deref(), MONITOR_COOKIE_NAME)
        && let Some(caller) = sessions.get(sid)
    {
        return Ok(caller);
    }
    Err((401, "autentikasi monitor diperlukan".into()))
}

pub fn build_session_cookie(sid: &str, secure: bool, clear: bool) -> String {
    let sec = if secure { "; Secure" } else { "" };
    if clear {
        format!("{MONITOR_COOKIE_NAME}=; HttpOnly; SameSite=Strict; Path=/; Max-Age=0{sec}")
    } else {
        format!(
            "{MONITOR_COOKIE_NAME}={sid}; HttpOnly; SameSite=Strict; Path=/; Max-Age={}{sec}",
            SESSION_TTL.as_secs()
        )
    }
}

pub fn is_https_forwarded(req: &ParsedHttpRequest) -> bool {
    req.forwarded_proto
        .as_deref()
        .map(|v| v.eq_ignore_ascii_case("https"))
        .unwrap_or(false)
}

fn generate_session_id() -> Result<String, String> {
    random_hex(32)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::helpers::auth::MonitorRole;

    #[test]
    fn evicts_only_oldest_session_instead_of_clearing_all() {
        let store = MonitorSessionStore::new();
        let make_caller = |id: usize| MonitorCaller {
            agent_id: format!("user-{id}"),
            role: MonitorRole::Admin,
            allowed_projects: vec!["*".into()],
        };
        let first = store.create(make_caller(0)).unwrap();
        let mut last = String::new();
        for i in 1..=MAX_SESSIONS {
            last = store.create(make_caller(i)).unwrap();
        }
        assert!(store.get(&first).is_none(), "sesi tertua harus tereviksi");
        assert!(store.get(&last).is_some(), "sesi terbaru wajib tetap aktif");
    }
}
