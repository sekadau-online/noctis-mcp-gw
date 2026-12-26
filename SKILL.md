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

1. **Mulai sesi / pasca-compaction → `mem_recall` + `coord_claim(list)`**
   - Panggil `mem_recall(project="<nama-repo>", kind="checkpoint")` atau `mem_recall(..., summary_only=true)`
     untuk menyapu keputusan arsitektur & checkpoint terakhir secara hemat token sebelum mengasumsikan apa pun.
   - Cek `coord_claim(action="list", project="<nama-repo>")` dan `git status` bila baru pulih dari *hang* atau
     compaction agar tahu resource mana yang masih menggantung.
   - Jangan menyimpan kode sumber mentah atau nomor baris di memori — kode tetap dibaca lewat file/`rg`.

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

5. **Akhiri tugas / sebelum compaction → `mem_write` + `coord_claim(release)`**
   - Simpan keputusan penting, akar masalah bugfix, atau checkpoint terbaru lewat `mem_write`
     dengan `key` stabil, `expected_version` (CAS), serta `(resource, lease_token)` jika memegang lease.
   - Memori `kind="checkpoint"` otomatis diberi TTL default (`default_checkpoint_ttl_secs`, 7 hari) agar tidak menumpuk menjadi memori basi.
   - Arsipkan memori yang sudah usang (`action="archive"`) dan segera lepas semua claim (`action="release", release_all=true`).
