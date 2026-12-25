use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

static SEQ: AtomicU64 = AtomicU64::new(0);

/// Tulis berkas secara atomik (tulis ke file sementara di folder yang sama lalu `rename`),
/// mencegah file korup setengah tulis saat beberapa agen merender bersamaan.
pub fn write_atomic(target: &Path, bytes: &[u8]) -> Result<(), String> {
    let parent = target
        .parent()
        .ok_or_else(|| format!("path target tidak punya direktori induk: {}", target.display()))?;
    std::fs::create_dir_all(parent)
        .map_err(|e| format!("gagal membuat direktori {}: {e}", parent.display()))?;

    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let seq = SEQ.fetch_add(1, Ordering::Relaxed);
    let name = target
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("out");
    let tmp = parent.join(format!(".{name}.tmp.{}.{stamp}.{seq}", std::process::id()));

    if let Err(e) = std::fs::write(&tmp, bytes) {
        let _ = std::fs::remove_file(&tmp);
        return Err(format!("gagal tulis file sementara {}: {e}", tmp.display()));
    }
    if let Err(e) = std::fs::rename(&tmp, target) {
        let _ = std::fs::remove_file(&tmp);
        return Err(format!("gagal rename atomik ke {}: {e}", target.display()));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn writes_atomically_and_leaves_no_temp_file() {
        let dir = std::env::temp_dir().join(format!("noctis_atomic_{}", std::process::id()));
        let target = dir.join("doc.pdf");
        write_atomic(&target, b"%PDF-1.7 test").unwrap();
        assert_eq!(std::fs::read(&target).unwrap(), b"%PDF-1.7 test");
        let count = std::fs::read_dir(&dir).unwrap().count();
        assert_eq!(count, 1, "tidak boleh ada sisa file .tmp");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
