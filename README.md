# noctis-mcp-gw

MCP Gateway ringan berbasis **Rust** untuk sharing multi-agent dengan batas keamanan deterministik, anti-race condition, kompresi output hemat token, uji visual live Chromium (CDP), rendering dokumen desain, dan memori konteks lokal berbasis **SQLite + FTS5**.

## Prinsip Arsitektur
- **Tanpa godfile:** setiap berkas di `src/**/*.rs` dibatasi maksimal **250 baris** (diverifikasi otomatis oleh `cargo test`).
- **Helper reusable:** `url_guard`, `path_guard`, `img_opt`, `text_budget`, `atomic_io`, `auth`, `audit`, `MemoryStore`, dan `BrowserPool`/`PageSession` dipakai ulang lintas tool.
- **Mapping selalu sync:** [`MAP.md`](./MAP.md) digenerate otomatis oleh `cargo run -- --sync-map` dan diverifikasi oleh test `map_md_is_always_in_sync` (test gagal bila tertinggal).
- **Anti-race condition, anti-zombie lease, & anti-deadlock multi-agent:**
  - **Optimistic locking (`version` CAS) + Fencing Guard (`(resource, lease_token)`)** pada `mem_write` & `write_atomic_fenced` (`doc_render`): menolak `409 CAS_CONFLICT` jika `lease_epoch` SQLite sudah lebih tinggi, dengan lock per-path sebelum `rename`.
  - **Lease/lock ber-epoch monotonic (`coord_claim`)** di SQLite atomik (`BEGIN IMMEDIATE`) dengan jam terpusat SQLite + *monotonic floor* (anti clock skew & NTP backward jump), progress-based heartbeat (`progress_step`/`progress_hash` + hard cap `max_lease_duration`), preemption eksplisit (`drain` / `break` + `audit.jsonl` & webhook alert), serta urutan leksikografis `(project, resource)` + claim multi-resource atomik (`resources: [...]`).
  - **Profil produksi multi-agent:** aktifkan `"require_lease_for_writes": true` dan `"require_progress_heartbeat": true` di `policy.json` (default `false` untuk kompatibilitas mundur).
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
2. Masukkan hash-nya ke `auth_tokens` di `policy.json` (dengan `agent_id`, `role: "read" | "write" | "admin"`, dan `allowed_projects`). Peran `"admin"` diizinkan menjalankan preemption (`drain`/`break`).
3. Jalankan daemon (fail-closed: menolak start bila `auth_tokens` kosong):
   ```bash
   ./target/release/noctis-mcp-gw --policy policy.json --http 127.0.0.1:8787
   ```
   Endpoint aktif: `POST http://127.0.0.1:8787/mcp` (header `Authorization: Bearer <TOKEN>`) dan `GET http://127.0.0.1:8787/health`.

## Mode 3: Web Dashboard Interaktif (Svelte 5 + TS), Setup Wizard UI, `/metrics`, & Safe Self-Update
Dashboard Svelte 5 di-embed langsung ke single binary Rust (tanpa runtime Node saat produksi) dan **wajib autentikasi** (*fail-closed*).

### Cara Termudah (First-Run Setup Wizard di Browser — Tanpa Edit JSON!)
1. **Mode Instan Tanpa Kode (khusus lokal `127.0.0.1`, paling ramah user non-teknis):**
   ```bash
   ./target/release/noctis-mcp-gw --setup
   ```
   Lalu buka `http://127.0.0.1:8788/monitor` — buat token admin, centang *Inisialisasi Folder Data* & *Daftarkan ke Antigravity*, klik **Pasang & Masuk Dashboard**.
2. **Mode Aman Dengan Kode Setup 1x Pakai (default `--dashboard` bila belum ada `monitor_tokens`):**
   ```bash
   ./target/release/noctis-mcp-gw --dashboard 127.0.0.1:8788
   ```
   Salin kode `SETUP-XXXX-XXXX` dari terminal ke form wizard di `http://127.0.0.1:8788/monitor` (tambahkan `--quick-setup` pada bind `127.0.0.1` bila ingin melewati kode).
3. Setelah terpasang, wizard otomatis **terkunci permanen**. Admin tetap bisa memicu ulang **Inisialisasi Folder Data**, **Daftarkan ke Antigravity (`mcp_config.json`)**, kelola akun monitor (`read`/`admin`), toggle `update_enabled`, dan **Self-Update Binary** langsung dari tab **System & Update**.

### Cara Manual (Jika Sudah Punya `policy.json`)
1. Buat hash token khusus monitor (terpisah dari `auth_tokens` MCP) dan masukkan ke `monitor_tokens` di `policy.json` dengan `role: "read"` atau `"admin"`:
   ```bash
   ./target/release/noctis-mcp-gw --hash-token "TOKEN_MONITOR_RAHASIA"
   ```
2. Jalankan dashboard standalone (memantau sesi **Stdio** maupun **HTTP** secara real-time):
   ```bash
   ./target/release/noctis-mcp-gw --policy policy.json --dashboard 127.0.0.1:8788
   ```
   Atau ikut aktif otomatis pada `--http 127.0.0.1:8787` bila `monitor_tokens` diisi.
   - UI Dashboard: `http://127.0.0.1:8788/monitor` (cookie sesi `HttpOnly; SameSite=Strict`, menolak `?token=` di URL).
   - Prometheus Metrics: `GET http://127.0.0.1:8788/metrics` (wajib `Authorization: Bearer <TOKEN_MONITOR>` atau sesi cookie).
   - Self-Update Binary dari UI (khusus `role: "admin"`): aktifkan toggle di UI atau set `"update_enabled": true` (dan opsional `"update_public_key_hex"` Ed25519 64-hex untuk wajib verifikasi `SHA256SUMS.sig`).

### Build Dashboard dari Source (Pengembangan)
```bash
npm --prefix dashboard ci
npm --prefix dashboard run build
cargo build --release
```

## Keamanan & Lisensi
- Panduan keamanan & pelaporan kerentanan: [`SECURITY.md`](./SECURITY.md)
- Lisensi: [`MIT License`](./LICENSE) — bebas dipakai, dimodifikasi, dan dibagikan untuk kepentingan bersama (disediakan apa adanya tanpa garansi).
