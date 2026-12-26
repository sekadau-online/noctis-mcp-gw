use crate::helpers::audit::{GENESIS_HASH, rotated_audit_path};
use crate::helpers::auth::{ct_eq, sha256_hex};
use serde::Serialize;
use serde_json::Value;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Serialize)]
pub struct AuditVerifyError {
    pub file: String,
    pub line: usize,
    pub reason: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct AuditVerifyReport {
    pub ok: bool,
    pub files_checked: Vec<String>,
    pub total_lines: usize,
    pub chained_entries: usize,
    pub legacy_unchained: usize,
    pub starts_at_genesis: bool,
    pub tail_hash: Option<String>,
    pub errors: Vec<AuditVerifyError>,
}

/// Verifikasi integritas rantai SHA-256 pada `audit.jsonl.1` (bila ada) dilanjutkan `audit.jsonl`.
pub fn verify_audit_chain(path: Option<&PathBuf>) -> Result<AuditVerifyReport, String> {
    let Some(active) = path else {
        return Err("audit_log dinonaktifkan di policy.json".into());
    };
    let rotated = rotated_audit_path(active);
    let mut files = Vec::new();
    if rotated.exists() {
        files.push(rotated);
    }
    if active.exists() {
        files.push(active.clone());
    }

    let mut state = VerifyState::default();
    for file in &files {
        verify_file(file, &mut state)?;
    }

    Ok(AuditVerifyReport {
        ok: state.errors.is_empty(),
        files_checked: files.iter().map(|p| p.display().to_string()).collect(),
        total_lines: state.total_lines,
        chained_entries: state.chained_entries,
        legacy_unchained: state.legacy_unchained,
        starts_at_genesis: state.starts_at_genesis,
        tail_hash: state.expected_prev,
        errors: state.errors,
    })
}

#[derive(Default)]
struct VerifyState {
    total_lines: usize,
    chained_entries: usize,
    legacy_unchained: usize,
    starts_at_genesis: bool,
    expected_prev: Option<String>,
    errors: Vec<AuditVerifyError>,
}

fn verify_file(file: &Path, st: &mut VerifyState) -> Result<(), String> {
    let raw = std::fs::read_to_string(file)
        .map_err(|e| format!("gagal membaca {}: {e}", file.display()))?;
    let fname = file.display().to_string();

    for (idx, raw_line) in raw.lines().enumerate() {
        let line = raw_line.trim();
        if line.is_empty() {
            continue;
        }
        let line_no = idx + 1;
        st.total_lines += 1;

        let val: Value = match serde_json::from_str(line) {
            Ok(v) => v,
            Err(e) => {
                st.errors.push(AuditVerifyError {
                    file: fname.clone(),
                    line: line_no,
                    reason: format!("JSON rusak/terpotong: {e}"),
                });
                continue;
            }
        };

        let Some(hash) = val.get("hash").and_then(Value::as_str) else {
            if st.expected_prev.is_some() {
                st.errors.push(AuditVerifyError {
                    file: fname.clone(),
                    line: line_no,
                    reason: "entri tanpa hash muncul setelah rantai aktif (indikasi tamper/injeksi)"
                        .into(),
                });
            } else {
                st.legacy_unchained += 1;
            }
            continue;
        };

        let Some(prev_hash) = val.get("prev_hash").and_then(Value::as_str) else {
            st.errors.push(AuditVerifyError {
                file: fname.clone(),
                line: line_no,
                reason: "field prev_hash hilang pada entri ber-hash".into(),
            });
            continue;
        };

        let suffix = format!(",\"hash\":\"{hash}\"}}");
        let Some(prefix) = line.strip_suffix(&suffix) else {
            st.errors.push(AuditVerifyError {
                file: fname.clone(),
                line: line_no,
                reason: "posisi/format field hash tidak kanonis (indikasi modifikasi)".into(),
            });
            continue;
        };

        let body_json = format!("{prefix}}}");
        let computed = sha256_hex(&body_json);
        if !ct_eq(computed.as_bytes(), hash.as_bytes()) {
            st.errors.push(AuditVerifyError {
                file: fname.clone(),
                line: line_no,
                reason: "SHA-256 tidak cocok (isi baris audit dimodifikasi)".into(),
            });
            continue;
        }

        match st.expected_prev.as_deref() {
            None => {
                st.starts_at_genesis = prev_hash == GENESIS_HASH;
            }
            Some(expected) if !ct_eq(prev_hash.as_bytes(), expected.as_bytes()) => {
                st.errors.push(AuditVerifyError {
                    file: fname.clone(),
                    line: line_no,
                    reason: "rantai hash putus (prev_hash tidak cocok dengan entri sebelumnya)"
                        .into(),
                });
            }
            Some(_) => {}
        }

        st.chained_entries += 1;
        st.expected_prev = Some(hash.to_string());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::helpers::audit::AuditLogger;
    use serde_json::json;

    #[test]
    fn detects_modification_deletion_and_unchained_injection() {
        let dir = std::env::temp_dir().join(format!("noctis_audit_verify_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let path = dir.join("audit.jsonl");

        // 1. Legacy line sebelum v0.8.3 tetap ditoleransi sebelum rantai aktif dimulai
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            &path,
            "{\"ts_ms\":1,\"tool\":\"gw_status\",\"ok\":true,\"duration_ms\":1,\"summary\":\"old\",\"args\":{}}\n",
        )
        .unwrap();

        let logger = AuditLogger::new(Some(path.clone()), 1024 * 1024);
        logger.record_ctx("mem_write", Some("agy-main"), Some("p1"), &json!({"k":"a"}), true, 2, "ok1");
        logger.record_ctx("mem_write", Some("hermes-main"), Some("p1"), &json!({"k":"b"}), true, 3, "ok2");
        logger.record_ctx("mem_write", Some("agy-main"), Some("p1"), &json!({"k":"c"}), true, 4, "ok3");

        let ok_rep = verify_audit_chain(Some(&path)).unwrap();
        assert!(ok_rep.ok, "harus valid: {:?}", ok_rep.errors);
        assert_eq!(ok_rep.legacy_unchained, 1);
        assert_eq!(ok_rep.chained_entries, 3);
        assert!(ok_rep.starts_at_genesis);

        // 2. Restart logger baru menyambung rantai tanpa putus
        let logger2 = AuditLogger::new(Some(path.clone()), 1024 * 1024);
        logger2.record_ctx("gw_status", Some("agy-main"), None, &json!({}), true, 1, "ok4");
        let cont_rep = verify_audit_chain(Some(&path)).unwrap();
        assert!(cont_rep.ok && cont_rep.chained_entries == 4);

        // 3. Modifikasi 1 byte pada baris tengah wajib terdeteksi
        let orig = std::fs::read_to_string(&path).unwrap();
        let tampered = orig.replacen("ok2", "okX", 1);
        std::fs::write(&path, &tampered).unwrap();
        let bad_edit = verify_audit_chain(Some(&path)).unwrap();
        assert!(!bad_edit.ok);
        assert!(bad_edit.errors.iter().any(|e| e.reason.contains("SHA-256 tidak cocok")));

        // 4. Penghapusan baris tengah memutus prev_hash baris berikutnya
        let lines: Vec<&str> = orig.lines().collect();
        let deleted = format!("{}\n{}\n{}\n", lines[0], lines[1], lines[3]);
        std::fs::write(&path, &deleted).unwrap();
        let bad_del = verify_audit_chain(Some(&path)).unwrap();
        assert!(!bad_del.ok);
        assert!(bad_del.errors.iter().any(|e| e.reason.contains("rantai hash putus")));

        // 5. Injeksi baris tanpa hash setelah rantai aktif wajib ditolak
        let injected = format!("{orig}{{\"ts_ms\":9,\"tool\":\"fake\",\"ok\":true,\"duration_ms\":0,\"summary\":\"x\",\"args\":{{}}}}\n");
        std::fs::write(&path, &injected).unwrap();
        let bad_inj = verify_audit_chain(Some(&path)).unwrap();
        assert!(!bad_inj.ok);
        assert!(bad_inj.errors.iter().any(|e| e.reason.contains("entri tanpa hash")));

        let _ = std::fs::remove_dir_all(&dir);
    }
}
