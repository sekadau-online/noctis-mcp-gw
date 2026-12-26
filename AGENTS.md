# Kartu Boot Multi-Agen — `noctis-mcp-gw`

Aturan wajib untuk seluruh agen (`agy-main`, `hermes-main`, dan lainnya) yang bekerja pada repo ini:

1. **Boot sesi:** sebelum menyatakan status/progres, panggil `mem_recall(project="noctis-mcp-gw")` (otomatis `summary_only=true`), ambil detail via `keys=[...]`, lalu **verifikasi ke `git` / file repo**.
2. **Hierarki kebenaran:** Repo (`git`/kode aktual) > Entri `noctis-mcp-gw` terbaru (cek `updated_at`, `updated_by`, `stale`) > memori lokal agen.
3. **Menulis memori:** patuhi [docs/STANDARD.md](docs/STANDARD.md) v1.0 (`key` lowercase ≤48, `source` wajib, `content` ≤2048 B, tanpa secret, strict CAS `expected_version`/`force`, gunakan `supersedes` untuk mengganti key lama).
4. **Guard arsitektur:** semua berkas `src/**/*.rs` wajib `≤ 250` baris, tepat 8 macro tools, jalankan `cargo run -- --sync-map` dan `cargo test` sebelum commit.
