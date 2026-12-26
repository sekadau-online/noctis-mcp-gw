use serde_json::{Value, json};
use std::collections::BTreeMap;

/// Potong teks secara aman pada batas UTF-8 agar output tidak memboroskan token.
pub fn truncate_utf8(input: &str, max_bytes: usize) -> String {
    if input.len() <= max_bytes {
        return input.to_string();
    }
    let suffix = "\n… [dipotong demi hemat token]";
    let budget = max_bytes.saturating_sub(suffix.len());
    let mut end = budget.min(input.len());
    while end > 0 && !input.is_char_boundary(end) {
        end -= 1;
    }
    format!("{}{}", &input[..end], suffix)
}

/// Deduplikasi daftar pesan log/error berulang dengan hitungan `(×N)` dan batas item.
pub fn dedupe_lines(items: &[String], max_items: usize, max_item_len: usize) -> Vec<String> {
    let mut counts: BTreeMap<String, usize> = BTreeMap::new();
    let mut order: Vec<String> = Vec::new();
    for raw in items {
        let clean = raw.split_whitespace().collect::<Vec<_>>().join(" ");
        if clean.is_empty() {
            continue;
        }
        let clipped = if clean.len() > max_item_len {
            let mut end = max_item_len;
            while end > 0 && !clean.is_char_boundary(end) {
                end -= 1;
            }
            format!("{}…", &clean[..end])
        } else {
            clean
        };
        if !counts.contains_key(&clipped) {
            order.push(clipped.clone());
        }
        *counts.entry(clipped).or_insert(0) += 1;
    }
    order
        .into_iter()
        .take(max_items)
        .map(|line| {
            let n = counts[&line];
            if n > 1 {
                format!("{line} (×{n})")
            } else {
                line
            }
        })
        .collect()
}

/// Potong nilai JSON (mis. hasil `eval_js`) secara aman tanpa merusak struktur JSON induk.
pub fn truncate_json_value(val: Value, max_bytes: usize) -> Value {
    let raw = serde_json::to_string(&val).unwrap_or_default();
    if raw.len() <= max_bytes {
        return val;
    }
    json!({
        "truncated": true,
        "original_bytes": raw.len(),
        "preview": truncate_utf8(&raw, max_bytes.saturating_sub(64).max(128))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn truncates_safely_on_utf8_boundary() {
        let s = "halo dunia 🌍🚀 testing panjang sekali agar pasti melewati batas potongan";
        let out = truncate_utf8(s, 45);
        assert!(out.contains("dipotong"));
        assert!(out.len() <= 45);
    }

    #[test]
    fn deduplicates_repeated_logs() {
        let logs = vec![
            "TypeError: foo".into(),
            "TypeError:   foo".into(),
            "404 /api/x".into(),
        ];
        assert_eq!(
            dedupe_lines(&logs, 10, 80),
            vec!["TypeError: foo (×2)", "404 /api/x"]
        );
    }
}
