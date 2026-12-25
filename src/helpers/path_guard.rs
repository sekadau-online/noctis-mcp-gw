use std::path::{Component, Path, PathBuf};

/// Validasi nama `project` agar aman sebagai namespace SQLite sekaligus nama subfolder output.
pub fn validate_project_id(raw: &str) -> Result<String, String> {
    let s = raw.trim();
    if s.is_empty() || s.len() > 64 || s == "." || s == ".." {
        return Err("nama project wajib 1..=64 karakter (bukan '.'/'..')".into());
    }
    if !s
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
    {
        return Err(format!(
            "nama project '{s}' hanya boleh huruf/angka/'.'/'-'/'_'"
        ));
    }
    Ok(s.to_string())
}

/// Pastikan direktori root output ada dan kembalikan path kanonisnya.
pub fn ensure_root(root: &Path) -> Result<PathBuf, String> {
    std::fs::create_dir_all(root)
        .map_err(|e| format!("gagal membuat direktori output {}: {e}", root.display()))?;
    std::fs::canonicalize(root)
        .map_err(|e| format!("gagal canonicalize root {}: {e}", root.display()))
}

/// Kembalikan subfolder terisolasi `output_dir/<project>` yang tervalidasi kanonis.
pub fn project_root(output_dir: &Path, project: &str) -> Result<PathBuf, String> {
    let proj = validate_project_id(project)?;
    let base = ensure_root(output_dir)?;
    let scoped = ensure_root(&base.join(&proj))?;
    if !scoped.starts_with(&base) {
        return Err("folder project keluar dari output_dir".into());
    }
    Ok(scoped)
}

/// Resolusi path relatif secara aman di dalam `root` (anti `..`, anti path absolut, anti symlink keluar).
pub fn resolve_inside(root: &Path, rel: &str) -> Result<PathBuf, String> {
    let trimmed = rel.trim();
    if trimmed.is_empty() {
        return Err("nama berkas tidak boleh kosong".into());
    }
    let rel_path = Path::new(trimmed);
    if rel_path.is_absolute() {
        return Err("path absolut ditolak; gunakan path relatif terhadap output_dir".into());
    }
    let mut clean = PathBuf::new();
    for comp in rel_path.components() {
        match comp {
            Component::Normal(seg) => clean.push(seg),
            Component::CurDir => {}
            Component::ParentDir | Component::RootDir | Component::Prefix(_) => {
                return Err(format!("komponen path berbahaya pada '{rel}' ditolak"));
            }
        }
    }
    if clean.as_os_str().is_empty() {
        return Err("nama berkas tidak valid".into());
    }
    let canon_root = ensure_root(root)?;
    let target = canon_root.join(&clean);
    if let Some(parent) = target.parent() {
        std::fs::create_dir_all(parent)
            .map_err(|e| format!("gagal membuat folder tujuan {}: {e}", parent.display()))?;
        let canon_parent = std::fs::canonicalize(parent)
            .map_err(|e| format!("gagal validasi folder tujuan: {e}"))?;
        if !canon_parent.starts_with(&canon_root) {
            return Err("tujuan keluar dari direktori output yang diizinkan".into());
        }
    }
    if target.exists() {
        let canon_target =
            std::fs::canonicalize(&target).map_err(|e| format!("gagal validasi berkas: {e}"))?;
        if !canon_target.starts_with(&canon_root) {
            return Err("symlink keluar dari direktori output ditolak".into());
        }
    }
    Ok(target)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn blocks_traversal_and_absolute_paths() {
        let root = std::env::temp_dir().join("noctis_path_guard_test");
        assert!(resolve_inside(&root, "../etc/passwd").is_err());
        assert!(resolve_inside(&root, "/tmp/evil.pdf").is_err());
        assert!(resolve_inside(&root, "   ").is_err());
        assert!(validate_project_id("../escape").is_err());
        assert!(validate_project_id("my-web_app").is_ok());
        let ok = resolve_inside(&root, "designs/proposal.pdf").unwrap();
        assert!(ok.ends_with("designs/proposal.pdf"));
        let _ = std::fs::remove_dir_all(&root);
    }
}
