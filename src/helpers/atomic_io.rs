use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{SystemTime, UNIX_EPOCH};

static SEQ: AtomicU64 = AtomicU64::new(0);

fn path_lock(target: &Path) -> Arc<Mutex<()>> {
    static LOCKS: OnceLock<Mutex<HashMap<PathBuf, Arc<Mutex<()>>>>> = OnceLock::new();
    let map = LOCKS.get_or_init(|| Mutex::new(HashMap::new()));
    let mut guard = map.lock().unwrap_or_else(|e| e.into_inner());
    if guard.len() > 512 {
        guard.retain(|_, v| Arc::strong_count(v) > 1);
    }
    guard
        .entry(target.to_path_buf())
        .or_insert_with(|| Arc::new(Mutex::new(())))
        .clone()
}

/// Tulis berkas secara atomik (tulis ke file sementara di folder yang sama lalu `rename`),
/// mencegah file korup setengah tulis saat beberapa agen merender bersamaan.
pub fn write_atomic(target: &Path, bytes: &[u8]) -> Result<(), String> {
    write_atomic_fenced(target, bytes, || Ok(()))
}

/// Tulis berkas secara atomik dengan verifikasi fencing token tepat sebelum `rename` di bawah
/// lock per-path (menutup celah TOCTOU antar worker paralel dalam proses gateway).
pub fn write_atomic_fenced<F>(target: &Path, bytes: &[u8], verify_fence: F) -> Result<(), String>
where
    F: FnOnce() -> Result<(), String>,
{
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

    let lock = path_lock(target);
    let _file_guard = lock.lock().unwrap_or_else(|e| e.into_inner());
    if let Err(e) = verify_fence() {
        let _ = std::fs::remove_file(&tmp);
        return Err(e);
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
    fn writes_atomically_and_blocks_stale_fenced_rename() {
        let dir = std::env::temp_dir().join(format!("noctis_atomic_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let target = dir.join("doc.pdf");
        write_atomic(&target, b"%PDF-1.7 v1").unwrap();
        assert_eq!(std::fs::read(&target).unwrap(), b"%PDF-1.7 v1");

        let err = write_atomic_fenced(&target, b"%PDF-1.7 stale", || {
            Err("409 CAS_CONFLICT: epoch basi".into())
        })
        .unwrap_err();
        assert!(err.contains("409 CAS_CONFLICT"));
        assert_eq!(std::fs::read(&target).unwrap(), b"%PDF-1.7 v1");
        let count = std::fs::read_dir(&dir).unwrap().count();
        assert_eq!(count, 1, "tidak boleh ada sisa file .tmp");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
