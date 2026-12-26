---
name: noctis-mcp-gw
description: >-
  SOP kolaborasi multi-agent hemat token memakai noctis-mcp-gw: recall memori
  konteks (SQLite FTS5), claim resource ber-fencing epoch anti-zombie &
  anti-deadlock, pemulihan pasca-hang/compaction, uji visual live Chromium, dan
  render dokumen desain.
---

# SOP Multi-Agent — `noctis-mcp-gw`

Ikuti urutan singkat ini agar pekerjaan lintas sesi dan lintas agen tetap sinkron,
hemat token, tahan *hang*/compaction, bebas zombie lease, dan tidak saling menimpa:

1. **Mulai sesi / pasca-compaction → `gw_status` / `mem_recall` + `coord_claim(list)`**
   - Baca kontrak baku di `docs/STANDARD.md` v1.0 (hirarki otoritas: **repo git > entri `noctis-mcp-gw` terbaru > memori internal agen**).
   - Cek daftar proyek & waktu update terakhir via `gw_status` (`memory_stats.project_details`), lalu panggil `mem_recall(project="<nama-repo>")` (otomatis `summary_only=true` bila `query` & `keys` kosong).
   - Ambil detail presisi tanpa tebakan FTS5 lewat `mem_recall(project="<nama-repo>", keys=["key-1", "key-2"])`.
   - Periksa flag `stale` & `age_days` pada hasil recall; entri bertanda `stale: true` wajib diverifikasi ulang ke repo sebelum dijadikan dasar keputusan.
   - Cek `coord_claim(action="list", project="<nama-repo>")` dan `git status` bila baru pulih dari *hang* atau
     compaction agar tahu resource mana yang masih menggantung.
   - Jangan menyimpan kode sumber mentah, secret, log panjang, atau nomor baris di memori — kode tetap dibaca lewat file/`rg`.

2. **Sebelum mengedit file/modul/port → `coord_claim` (Fencing, Anti-Deadlock, & Recovery)**
   - Gunakan namespace konsisten (`file:<path>`, `mem:<key>`, `output:<name>`, `port:<num>`).
   - Untuk 1 resource: `coord_claim(action="acquire", project="<repo>", resource="...", purpose="...")`,
     lalu **simpan `lease_token` dan `lease_epoch`** yang dikembalikan.
   - Untuk lebih dari 1 resource: wajib akuisisi atomik dalam 1 panggilan via
     `resources: ["file:a.ts", "file:b.ts"]` (atau patuhi urutan leksikografis `(project, resource)`
     agar tidak terkena `DEADLOCK_ORDER_VIOLATION`). Bila terkena pelanggaran urutan, ikuti
     `suggested_resources` pada pesan error (`release_all=true` lalu `acquire` atomik).
   - **Pemulihan pasca-hang / compaction (lupa `lease_token`):** jika claim lama masih terdaftar atas nama
     `owner` sendiri, gunakan `coord_claim(action="acquire", ..., reclaim_own=true)` untuk mengambil alih
     secara atomik dalam 1 panggilan (otomatis menaikkan `lease_epoch` dan membatalkan token sesi lama).
   - **Heartbeat berbasis progres (anti-zombie):** panggil `coord_claim(action="renew", ..., lease_token="...", progress_step=N, progress_hash="<hash-kerja-nyata>")`
     **hanya dari loop kerja utama** saat pekerjaan benar-benar maju — **jangan** memanggil `renew` dari background timer/ping terpisah.
   - Jika menerima error `draining` atau `409 CAS_CONFLICT`: **hentikan mutasi segera**, simpan checkpoint bila masih memungkinkan, lalu panggil `coord_claim(action="release", release_all=true)`.
   - Untuk proteksi edit file kode di luar gateway (0 token overhead), jalankan CLI `noctis-mcp-gw --policy <FILE> --project <repo> --agent <id> --check-claims <paths...>` pada pre-commit hook.

3. **Setelah mengubah UI web → `qa_inspect` / `qa_compare_viewports` (Hemat Token)**
   - Gunakan `screenshot: false` bila hanya ingin memeriksa console error, failed request, atau metrik DOM/layout.
   - Gunakan `clip_selector` (mis. `#chart-canvas`) untuk memotret 1 komponen spesifik secara tajam & hemat token.
   - Gunakan `qa_compare_viewports` saat verifikasi akhir Desktop + Mobile sebelum menyatakan selesai.

4. **Saat membuat dokumen desain → `doc_render`**
   - Kirim Markdown atau HTML/CSS self-contained (tanpa URL jaringan eksternal — rendering bersifat offline anti-SSRF),
     sertakan `(resource, lease_token)` bila resource di-claim atau `require_lease_for_writes` aktif.
   - Set `return_preview: false` jika tidak perlu inspeksi visual ulang untuk menghemat token gambar.

5. **Akhiri tugas / sebelum compaction → `mem_write` (Standar v1.0) + `coord_claim(release)`**
   - Pastikan klien berjalan dengan `--agent <id>` eksplisit (mis. `agy-main`, `hermes-main`).
   - Patuhi validasi keras v1.0 pada `mem_write`:
     - `key`: huruf kecil `[a-z0-9][a-z0-9._-]*` maks 48 karakter (1 fakta = 1 key stabil).
     - `source`: **WAJIB non-kosong** (path file, commit, test, atau URL verifikasi).
     - `content`: maks **2048 byte** (ditolak bila melebihi batas — simpan materi panjang di repo lalu tulis pointer di memori).
     - **Strict CAS default**: key baru boleh tanpa `expected_version`; overwrite/reaktivasi key yang sudah ada **wajib** `expected_version` yang cocok atau `force: true`.
     - **`supersedes: ["key-lama", ...]`**: arsipkan key lama secara atomik dalam 1 transaksi saat mengganti fakta/checkpoint lama (jangan sisakan entri basi berstatus `active`).
   - Memori `kind="checkpoint"` otomatis diberi TTL default (`default_checkpoint_ttl_secs`, 7 hari) agar tidak menumpuk menjadi memori basi.
   - Arsipkan memori yang sudah usang (`action="archive"`) dan segera lepas semua claim (`action="release", release_all=true`).
   - Untuk audit/recall 0-token dari shell atau pre-commit hook: `--lint-memory` (exit 2 bila melanggar), `--recall <project> [--summary] [--keys ...]`, dan `--audit-summary`.
