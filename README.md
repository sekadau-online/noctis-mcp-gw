# noctis-mcp-gw

MCP Gateway ringan berbasis **Rust** untuk sharing multi-agent dengan batas keamanan deterministik, anti-race condition, kompresi output hemat token, uji visual live Chromium (CDP), rendering dokumen desain, dan memori konteks lokal berbasis **SQLite + FTS5**.

## Prinsip Arsitektur
- **Tanpa godfile:** setiap berkas di `src/**/*.rs` dibatasi maksimal **250 baris** (diverifikasi otomatis oleh `cargo test`).
- **Helper reusable:** `url_guard`, `path_guard`, `img_opt`, `text_budget`, `atomic_io`, `auth`, `audit`, `MemoryStore`, dan `BrowserPool`/`PageSession` dipakai ulang lintas tool.
- **Mapping selalu sync:** [`MAP.md`](./MAP.md) digenerate otomatis oleh `cargo run -- --sync-map` dan diverifikasi oleh test `map_md_is_always_in_sync` (test gagal bila tertinggal).
- **Anti-race condition multi-agent:**
  - **Optimistic locking (`version` CAS)** pada `mem_write` (`expected_version`) + jejak penulis (`updated_by`).
  - **Lease/lock resource ber-TTL (`coord_claim`)** di SQLite atomik (`BEGIN IMMEDIATE`) agar 2 agen tidak mengedit file/modul/port yang sama bersamaan.
  - **Atomic write** (`write_atomic`) di `doc_render` & `--export`.
- **Super ringan:** browser Chromium berjalan *lazy-launch* dan otomatis ditutup saat idle (`browser_idle_secs`).

## Build & Sinkronisasi MAP
```bash
cargo run -- --sync-map
cargo test
cargo build --release
```

## Quick Setup (1 Perintah di PC / Server Baru)
Setelah mengunduh binary dari **GitHub Releases** (atau menjalankan `cargo build --release`), jalankan:
```bash
# Buat folder data privat (~/.local/share/noctis-mcp-gw, chmod 700) + policy.json (chmod 600)
# sekaligus daftarkan ke ~/.gemini/config/mcp_config.json tanpa menghapus server MCP lain:
./target/release/noctis-mcp-gw --init --register-agy
```
Data runtime (`memory.db`, `output/`, `audit.jsonl`, `policy.json`) terisolasi sepenuhnya di luar repo Git agar proyek privat tidak pernah bocor ke repositori publik.

## Konfigurasi Policy & Multi-Project
Atau salin contoh kebijakan secara manual lalu sesuaikan:
```bash
cp policy.example.json policy.json
```
Batas default:
- Hanya mengizinkan `localhost` & `127.0.0.1` (`allowed_hosts`) serta port dev UI (`allowed_ports: [5173, 4173, 3000, 8080]`).
- Path relatif (`output_dir`, `memory_db`, `audit_log`) selalu di-resolve terhadap **direktori `policy.json`**, bukan `cwd` proyek.
- **Isolasi multi-project aktif (`require_project_scope: true`):** memori & folder `output_dir/<project>/` terpisah ketat per proyek. Gunakan `--project <nama>` (atau env `NOCTIS_PROJECT`) untuk mengunci 1 sesi ke satu proyek.

## Export / Import Memori (CLI — 0 Token Overhead)
```bash
# Ekspor semua proyek (atau tambahkan --project <nama> untuk 1 proyek)
./target/release/noctis-mcp-gw --policy policy.json --export backup-memory.json

# Impor ke mesin/DB lain (mode default: merge, pertahankan entri lebih baru)
./target/release/noctis-mcp-gw --policy policy.json --import backup-memory.json --mode merge
```

## Mode 1: Stdio Lokal (`~/.gemini/config/mcp_config.json`)
```json
{
  "mcpServers": {
    "noctis-mcp-gw": {
      "command": "/path/to/noctis-mcp-gw/target/release/noctis-mcp-gw",
      "args": [
        "--policy", "/path/to/noctis-mcp-gw/policy.json",
        "--agent", "agy-main"
      ]
    }
  }
}
```

## Mode 2: Streamable HTTP Daemon Berbagi Multi-Agent (Wajib Bearer Auth)
1. Buat hash SHA-256 token untuk tiap agen (token polos **tidak** disimpan di `policy.json`):
   ```bash
   ./target/release/noctis-mcp-gw --hash-token "TOKEN_RAHASIA_AGEN_A"
   ```
2. Masukkan hash-nya ke `auth_tokens` di `policy.json` (dengan `agent_id`, `role: "read" | "write"`, dan `allowed_projects`).
3. Jalankan daemon (fail-closed: menolak start bila `auth_tokens` kosong):
   ```bash
   ./target/release/noctis-mcp-gw --policy policy.json --http 127.0.0.1:8787
   ```
   Endpoint aktif: `POST http://127.0.0.1:8787/mcp` (header `Authorization: Bearer <TOKEN>`) dan `GET http://127.0.0.1:8787/health`.

## Keamanan & Lisensi
- Panduan keamanan & pelaporan kerentanan: [`SECURITY.md`](./SECURITY.md)
- Lisensi: [`MIT License`](./LICENSE) — bebas dipakai, dimodifikasi, dan dibagikan untuk kepentingan bersama (disediakan apa adanya tanpa garansi).
