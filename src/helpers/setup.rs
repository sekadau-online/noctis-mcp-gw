use crate::helpers::atomic_io::write_atomic;
use crate::policy::Policy;
use serde_json::{Map, Value, json};
use std::path::{Path, PathBuf};

/// Direktori data privat standar di luar repo Git (`~/.local/share/noctis-mcp-gw` di Linux/macOS).
pub fn default_data_dir() -> Result<PathBuf, String> {
    if let Ok(xdg) = std::env::var("XDG_DATA_HOME")
        && !xdg.trim().is_empty()
    {
        return Ok(PathBuf::from(xdg.trim()).join("noctis-mcp-gw"));
    }
    if let Ok(home) = std::env::var("HOME")
        && !home.trim().is_empty()
    {
        return Ok(PathBuf::from(home.trim()).join(".local/share/noctis-mcp-gw"));
    }
    if let Ok(local_app) = std::env::var("LOCALAPPDATA")
        && !local_app.trim().is_empty()
    {
        return Ok(PathBuf::from(local_app.trim()).join("noctis-mcp-gw"));
    }
    Err("tidak dapat menentukan direktori home/data OS".into())
}

/// Lokasi standar `mcp_config.json` global untuk Antigravity (`~/.gemini/config/mcp_config.json`).
pub fn default_agy_mcp_config() -> Result<PathBuf, String> {
    let home = std::env::var("HOME")
        .or_else(|_| std::env::var("USERPROFILE"))
        .map_err(|_| "env HOME/USERPROFILE tidak ditemukan".to_string())?;
    Ok(PathBuf::from(home.trim()).join(".gemini/config/mcp_config.json"))
}

/// Hasil inisialisasi folder data & `policy.json`.
#[derive(Debug, Clone)]
pub struct InitOutcome {
    pub data_dir: PathBuf,
    pub policy_path: PathBuf,
    pub created_policy: bool,
}

/// Buat folder data privat (`chmod 700`) dan `policy.json` aman (`chmod 600`) tanpa menimpa kecuali `force=true`.
pub fn init_data_dir(data_dir: &Path, force: bool) -> Result<InitOutcome, String> {
    std::fs::create_dir_all(data_dir)
        .map_err(|e| format!("gagal membuat direktori {}: {e}", data_dir.display()))?;
    set_dir_private(data_dir);

    let policy_path = data_dir.join("policy.json");
    if policy_path.exists() && !force {
        return Ok(InitOutcome {
            data_dir: data_dir.to_path_buf(),
            policy_path,
            created_policy: false,
        });
    }

    let policy = Policy {
        allowed_ports: vec![5173, 4173, 3000, 8080],
        output_dir: data_dir.join("output"),
        memory_db: data_dir.join("memory.db"),
        audit_log: Some(data_dir.join("audit.jsonl")),
        ..Policy::default()
    };
    let body = serde_json::to_string_pretty(&policy)
        .map_err(|e| format!("gagal serialize policy: {e}"))?;
    write_atomic(&policy_path, format!("{body}\n").as_bytes())?;
    set_file_private(&policy_path);

    Ok(InitOutcome {
        data_dir: data_dir.to_path_buf(),
        policy_path,
        created_policy: true,
    })
}

/// Daftarkan atau perbarui entri `noctis-mcp-gw` di `mcp_config.json` secara aman (me-merge server lain).
pub fn register_agy_mcp(
    config_path: &Path,
    binary_path: &Path,
    policy_path: &Path,
    agent_id: &str,
) -> Result<(), String> {
    let mut root: Value = if config_path.exists() {
        let raw = std::fs::read_to_string(config_path)
            .map_err(|e| format!("gagal baca {}: {e}", config_path.display()))?;
        if raw.trim().is_empty() {
            json!({ "mcpServers": {} })
        } else {
            serde_json::from_str(&raw)
                .map_err(|e| format!("format {} tidak valid: {e}", config_path.display()))?
        }
    } else {
        json!({ "mcpServers": {} })
    };

    let obj = root
        .as_object_mut()
        .ok_or_else(|| "root mcp_config.json harus berupa JSON object".to_string())?;
    let servers = obj
        .entry("mcpServers")
        .or_insert_with(|| Value::Object(Map::new()))
        .as_object_mut()
        .ok_or_else(|| "field mcpServers di mcp_config.json harus berupa object".to_string())?;

    let agent = if agent_id.trim().is_empty() { "agy-main" } else { agent_id.trim() };
    servers.insert(
        "noctis-mcp-gw".into(),
        json!({
            "command": binary_path.to_string_lossy(),
            "args": [
                "--policy",
                policy_path.to_string_lossy(),
                "--agent",
                agent
            ]
        }),
    );

    let pretty = serde_json::to_string_pretty(&root)
        .map_err(|e| format!("gagal serialize mcp_config.json: {e}"))?;
    write_atomic(config_path, format!("{pretty}\n").as_bytes())
}

#[cfg(unix)]
fn set_dir_private(path: &Path) {
    use std::os::unix::fs::PermissionsExt;
    let _ = std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o700));
}

#[cfg(not(unix))]
fn set_dir_private(_path: &Path) {}

#[cfg(unix)]
pub(crate) fn set_file_private(path: &Path) {
    use std::os::unix::fs::PermissionsExt;
    let _ = std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600));
}

#[cfg(not(unix))]
pub(crate) fn set_file_private(_path: &Path) {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn init_is_idempotent_and_register_preserves_other_servers() {
        let root = std::env::temp_dir().join(format!("noctis_init_test_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let data_dir = root.join("data");

        let r1 = init_data_dir(&data_dir, false).unwrap();
        assert!(r1.created_policy);
        let loaded = Policy::load(Some(&r1.policy_path)).unwrap();
        assert_eq!(loaded.memory_db, data_dir.join("memory.db"));
        assert_eq!(loaded.allowed_ports, vec![5173, 4173, 3000, 8080]);

        // Panggilan kedua tanpa force tidak boleh menimpa policy yang sudah ada.
        let r2 = init_data_dir(&data_dir, false).unwrap();
        assert!(!r2.created_policy);

        // Register ke mcp_config.json yang sudah berisi server lain -> server lama tetap utuh.
        let cfg = root.join("mcp_config.json");
        std::fs::write(&cfg, r#"{"mcpServers":{"existing-tool":{"command":"/bin/true"}}}"#).unwrap();
        register_agy_mcp(&cfg, Path::new("/usr/local/bin/noctis-mcp-gw"), &r1.policy_path, "agy-dev").unwrap();
        let merged: Value = serde_json::from_str(&std::fs::read_to_string(&cfg).unwrap()).unwrap();
        assert_eq!(merged["mcpServers"]["existing-tool"]["command"], "/bin/true");
        assert_eq!(merged["mcpServers"]["noctis-mcp-gw"]["command"], "/usr/local/bin/noctis-mcp-gw");
        assert_eq!(merged["mcpServers"]["noctis-mcp-gw"]["args"][3], "agy-dev");

        let _ = std::fs::remove_dir_all(&root);
    }
}
