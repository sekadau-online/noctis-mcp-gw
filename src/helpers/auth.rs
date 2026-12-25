use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

/// Hak akses peran agen dalam mode berbagi multi-agent.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum AgentRole {
    Read,
    Write,
}

/// Satu entri token Bearer di `policy.json` (menyimpan hash SHA-256, bukan token polos).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TokenPolicyEntry {
    pub agent_id: String,
    pub token_sha256: String,
    #[serde(default = "default_write")]
    pub role: AgentRole,
    /// Kosong atau berisi `["*"]` = boleh semua proyek; selain itu terbatas pada daftar proyek ini.
    #[serde(default)]
    pub allowed_projects: Vec<String>,
}

fn default_write() -> AgentRole {
    AgentRole::Write
}

/// Identitas pemanggil aktif yang diteruskan ke setiap tool & audit log.
#[derive(Debug, Clone)]
pub struct CallerContext {
    pub agent_id: String,
    pub role: AgentRole,
    pub allowed_projects: Vec<String>,
    /// `true` bila berasal dari token Bearer terverifikasi (HTTP daemon); owner tidak bisa dipalsukan.
    pub authenticated: bool,
}

impl CallerContext {
    /// Identitas bawaan untuk mode lokal `stdio` (user OS yang sama).
    pub fn local_stdio(agent_id: impl Into<String>) -> Self {
        let id = agent_id.into().trim().to_string();
        Self {
            agent_id: if id.is_empty() { "local-stdio".into() } else { id },
            role: AgentRole::Write,
            allowed_projects: Vec::new(),
            authenticated: false,
        }
    }

    pub fn require_write(&self, action: &str) -> Result<(), String> {
        if self.role == AgentRole::Write {
            Ok(())
        } else {
            Err(format!(
                "akses ditolak: agen '{}' berperan read-only (tidak boleh '{}')",
                self.agent_id, action
            ))
        }
    }

    pub fn check_project_allowed(&self, project: &str) -> Result<(), String> {
        if self.allowed_projects.is_empty()
            || self.allowed_projects.iter().any(|p| p == "*" || p == project)
        {
            Ok(())
        } else {
            Err(format!(
                "akses ditolak: agen '{}' tidak diizinkan mengakses project '{project}'",
                self.agent_id
            ))
        }
    }
}

/// Hitung hash SHA-256 heksadesimal lowercase untuk token Bearer.
pub fn sha256_hex(secret: &str) -> String {
    let digest = Sha256::digest(secret.as_bytes());
    let mut out = String::with_capacity(64);
    for b in digest {
        use std::fmt::Write;
        let _ = write!(&mut out, "{b:02x}");
    }
    out
}

/// Perbandingan byte waktu-konstan untuk mencegah timing attack pada token.
pub fn ct_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let mut diff = 0u8;
    for (x, y) in a.iter().zip(b.iter()) {
        diff |= x ^ y;
    }
    diff == 0
}

/// Validasi header `Authorization: Bearer <token>` terhadap daftar `TokenPolicyEntry`.
pub fn authenticate_bearer(
    auth_header: Option<&str>,
    entries: &[TokenPolicyEntry],
) -> Result<CallerContext, String> {
    let raw = auth_header.ok_or_else(|| "header Authorization Bearer wajib diisi".to_string())?;
    let token = raw
        .strip_prefix("Bearer ")
        .or_else(|| raw.strip_prefix("bearer "))
        .map(str::trim)
        .filter(|t| !t.is_empty())
        .ok_or_else(|| "format Authorization harus 'Bearer <token>'".to_string())?;

    let incoming_hash = sha256_hex(token);
    for entry in entries {
        let expected = entry.token_sha256.trim().to_ascii_lowercase();
        if expected.len() == 64 && ct_eq(incoming_hash.as_bytes(), expected.as_bytes()) {
            return Ok(CallerContext {
                agent_id: entry.agent_id.clone(),
                role: entry.role,
                allowed_projects: entry.allowed_projects.clone(),
                authenticated: true,
            });
        }
    }
    Err("token Bearer tidak valid".into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn authenticates_bearer_and_enforces_role_and_project() {
        let secret = "noctis-super-secret-token";
        let entries = vec![TokenPolicyEntry {
            agent_id: "reviewer-bot".into(),
            token_sha256: sha256_hex(secret),
            role: AgentRole::Read,
            allowed_projects: vec!["proj-a".into()],
        }];
        let caller = authenticate_bearer(Some(&format!("Bearer {secret}")), &entries).unwrap();
        assert_eq!(caller.agent_id, "reviewer-bot");
        assert!(caller.require_write("mem_write").is_err());
        assert!(caller.check_project_allowed("proj-a").is_ok());
        assert!(caller.check_project_allowed("proj-b").is_err());
        assert!(authenticate_bearer(Some("Bearer wrong"), &entries).is_err());
    }
}
