# Standar Operasional Memori `noctis-mcp-gw` v1.0

Dokumen ini adalah kontrak baku bagi seluruh agen (`agy-main`, `hermes-main`, dan agen lainnya) serta penegakan runtime di dalam binary tunggal `noctis-mcp-gw` (Rust + SQLite WAL/FTS5, 8 macro tools, tanpa dependensi baru).

---

## 1. Aturan Entri Memori

| Field | Aturan Wajib v1.0 | Penegakan |
|---|---|---|
| `project` | 1 sesi = 1 task = 1 project. Gunakan slug repo (mis. `billing-v3`, `billingv2-6`, `noctis-mcp-gw`). | Wajib (`require_project_scope = true`) |
| `key` | Pola `^[a-z0-9][a-z0-9._-]{0,47}$` (huruf kecil, stabil, ≤48 karakter). 1 fakta = 1 key; pembaruan menimpa key yang sama, bukan membuat key ganda. | Runtime `mem_write` + `--lint-memory` |
| `kind` | Salah satu dari: `fact`, `decision`, `bugfix`, `checkpoint`, `preference`. | Runtime `mem_write` + `--lint-memory` |
| `source` | **WAJIB non-kosong** (path file, commit hash, perintah/hasil test, atau URL verifikasi; maks 240 byte). Tanpa `source` = ditolak. | Runtime `mem_write` + `--lint-memory` |
| `content` | Non-kosong, **≤2048 byte** UTF-8. Melebihi batas = **ditolak** dengan pesan byte aktual vs maksimum (bukan silent truncate). Materi lebih besar wajib disimpan di repo lalu memori hanya menyimpan ringkasan + pointer path. | Runtime `mem_write` + `--lint-memory` |
| `ttl_secs` | `kind=checkpoint` wajib punya masa berlaku (default otomatis **7 hari / 604800 detik** via `default_checkpoint_ttl_secs`). `fact`/`decision`/`bugfix`/`preference` permanen sampai di-`archive` atau digantikan lewat `supersedes`. | Runtime `mem_write` + `--lint-memory` |
| `updated_by` | Identitas agen eksplisit wajib dikonfigurasi (`--agent agy-main`, `--agent hermes-main`, atau Bearer token HTTP). Menulis tanpa identitas agen eksplisit (`local-stdio`/kosong) dianggap tidak sah untuk penggunaan produksi. | Konfigurasi klien + `--lint-memory` |

---

## 2. Konkurensi, Konflik, & `supersedes`

### 2.1 Strict CAS Default pada `mem_write`
Untuk mencegah *lost update* dan dua kebenaran (baik lintas agen maupun antar sesi/subagent dari agen yang sama):
- **Entri baru** (belum ada baris `(project, key)` di SQLite): boleh ditulis tanpa `expected_version` (atau dengan `expected_version: 0`).
- **Entri sudah ada** (baik `status = 'active'` maupun `status = 'archived'`): **WAJIB** menyertakan `expected_version` yang cocok dengan versi aktual, atau menyertakan `force: true` secara sadar.
- Reaktivasi key yang pernah di-`archive` diperlakukan sebagai tindakan sadar (wajib `expected_version` versi archived atau `force: true`).
- Jika melanggar, gateway menolak dengan error `409 CAS_CONFLICT` yang menyebut `status`, `version` aktual, dan `updated_by` terakhir agar pemanggil dapat melakukan sinkronisasi ulang secara deterministik.

### 2.2 Penggantian Atomik (`supersedes`)
- Jika fakta/keputusan/checkpoint baru menggantikan satu atau lebih key lama dalam proyek yang sama, sertakan `supersedes: ["key-lama-1", ...]`.
- Gateway mengarsipkan seluruh key di `supersedes` secara atomik di dalam transaksi `BEGIN IMMEDIATE` yang sama saat menyimpan entri baru.
- Dilarang meninggalkan entri basi berstatus `active` dengan prefix teks `"SUPERSEDED..."` karena akan mengotori hasil pencarian FTS5.

---

## 3. Hierarki Otoritas, Rem Anti-Euphoria, & Batasan

1. **Hierarki kebenaran:**
   `Repo (git/kode aktual)` **>** `Entri noctis-mcp-gw terbaru (verifikasi updated_at, updated_by, stale)` **>** `Memori internal agen (khusus invariant)`.
2. **Rem Anti-Euphoria (disiplin scope lintas agen):**
   - **1 permintaan = 1 scope:** dilarang menambah fitur, file baru, abstraksi ekstra, atau hardening di luar permintaan eksplisit user.
   - **Ide agen ≠ `decision`:** `kind=decision` hanya untuk keputusan yang sudah disetujui user. Ide tambahan cukup ditawarkan singkat (1–2 kalimat) tanpa langsung dikerjakan atau disimpan sebagai keputusan.
   - **Key `non-goals` per proyek:** setiap proyek dianjurkan memiliki 1 entri `key="non-goals"` (`kind=decision`) berisi daftar hal yang dilarang/di luar scope agar agen membaca pagar batasnya sejak boot sesi.
3. **Isi yang dihindari di memori (dikelola disiplin agen & Dashboard UI, tanpa secret-guard otomatis):**
   - Kode sumber mentah atau dump log panjang.
   - Preferensi pribadi user lintas-proyek (milik konfigurasi/profil user, bukan memori proyek).
   - Progres sementara tanpa TTL atau progres yang sudah kadaluwarsa.
   - Entri yang tidak diinginkan dapat langsung diedit/diarsipkan oleh user melalui Dashboard UI.

4. **Versi skema DB (`PRAGMA user_version`):**
   - SQLite menyimpan versi skema (`SCHEMA_VERSION = 2`). Binary yang lebih lama otomatis menolak membuka DB dengan `user_version` lebih baru agar tidak terjadi kerusakan diam-diam saat rollback/deploy VPS.

---

## 4. Kesegaran & Pengambilan Hemat Token (`mem_recall` & `gw_status`)

- **Daftar proyek (0 tool tambahan):** gunakan `gw_status` → `memory_stats.project_details` (`{ project, active, last_updated_at }`). Field `memory_stats.projects` (`string[]`) tetap dipertahankan demi kompatibilitas penuh dengan dashboard & Prometheus.
- **Ambil tepat (`keys`):** gunakan `mem_recall(project, keys=["key-1", "key-2"])` untuk membaca kunci spesifik secara deterministik tanpa tebakan FTS5.
- **Default hemat token (`summary_only`):** bila `query` dan `keys` keduanya kosong, `mem_recall` otomatis menggunakan `summary_only = true` (kecuali diminta `summary_only = false` secara eksplisit).
- **Indikator kesegaran (`stale` & `age_days`):** setiap entri hasil `mem_recall` menyertakan `age_days` dan flag `stale`:
  - `kind = "checkpoint"`: `stale = true` jika `age_days >= 7` (atau sudah lewat `expires_at`).
  - `kind` lain (`fact`, `decision`, `bugfix`, `preference`): `stale = true` jika `age_days >= 14`.
  - Entri bertanda `stale = true` **wajib diverifikasi ke repo** sebelum dijadikan dasar keputusan.

---

## 5. Protokol Boot & Penutupan Sesi

### Boot Sesi / Pasca-Compaction
1. Panggil `gw_status` bila belum tahu daftar proyek aktif (`memory_stats.project_details`), atau langsung panggil `mem_recall(project="<slug>")` (otomatis `summary_only = true`).
2. Ambil detail hanya untuk kunci relevan via `mem_recall(project="<slug>", keys=[...])`.
3. Cek `coord_claim(action="list", project="<slug>")` dan verifikasi status aktual di `git status` / file repo sebelum menyatakan status pekerjaan.

### Penutupan Sesi / Handoff
1. Upsert checkpoint/handoff stabil (mis. `session-handoff-<task>` atau key checkpoint aktif) dengan `source` valid dan `expected_version` yang sesuai; gunakan `supersedes` bila menggantikan key lama.
2. Arsipkan entri yang sudah usang (`action = "archive"`).
3. Lepas seluruh claim aktif (`coord_claim(action="release", project="<slug>", release_all=true)`).

---

## 6. Penegakan CLI (0 Token Overhead)

Semua perintah berikut tersedia langsung pada binary `noctis-mcp-gw` (mematuhi `--policy` / `NOCTIS_POLICY` dan `--project` / `NOCTIS_PROJECT`):

- **Validasi integritas DB (cocok untuk pre-commit / CI lokal):**
  ```bash
  noctis-mcp-gw --policy <FILE> --lint-memory [--project <NAME>]
  ```
  Keluar dengan exit code `0` bila seluruh entri aktif patuh standar v1.0, atau exit code `2` bila ada pelanggaran.
- **Recall cepat dari shell tanpa MCP:**
  ```bash
  noctis-mcp-gw --policy <FILE> --recall <PROJECT> [--summary] [--kind <KIND>] [--query <Q>] [--keys k1,k2] [--limit N]
  ```
- **Ringkasan log audit tanpa skrip Python tambahan:**
  ```bash
  noctis-mcp-gw --policy <FILE> --audit-summary [--project <NAME>] [--agent <ID>]
  ```
- **Backup portabel sebelum migrasi:**
  ```bash
  noctis-mcp-gw --policy <FILE> --export <BACKUP.json>
  ```
