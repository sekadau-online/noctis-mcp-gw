---
name: noctis-mcp-gw
description: >-
  SOP kolaborasi multi-agent hemat token memakai noctis-mcp-gw: recall memori
  konteks (SQLite FTS5), claim resource ber-fencing epoch anti-zombie &
  anti-deadlock, uji visual live Chromium, dan render dokumen desain.
---

# SOP Multi-Agent — `noctis-mcp-gw`

Ikuti urutan singkat ini agar pekerjaan lintas sesi dan lintas agen tetap sinkron,
hemat token, bebas zombie lease, dan tidak saling menimpa:

1. **Mulai sesi → `mem_recall`**
   - Panggil `mem_recall(project="<nama-repo>", kind="checkpoint")` atau `query="<topik>"`
     untuk membaca keputusan arsitektur & checkpoint terakhir sebelum mengasumsikan apa pun.
   - Jangan menyimpan kode sumber mentah atau nomor baris di memori — kode tetap dibaca lewat file/`rg`.

2. **Sebelum mengedit file/modul/port → `coord_claim` (Fencing & Anti-Deadlock)**
   - Gunakan namespace konsisten (`file:<path>`, `mem:<key>`, `output:<name>`, `port:<num>`).
   - Untuk 1 resource: `coord_claim(action="acquire", project="<repo>", resource="...", purpose="...")`,
     lalu **simpan `lease_token` dan `lease_epoch`** yang dikembalikan.
   - Untuk lebih dari 1 resource: wajib akuisisi atomik dalam 1 panggilan via
     `resources: ["file:a.ts", "file:b.ts"]` (atau patuhi urutan leksikografis `(project, resource)`
     agar tidak terkena `DEADLOCK_ORDER_VIOLATION`). Gunakan `auto_release_on_conflict: true`
     dan tunggu sesuai `retry_after_ms` bila terjadi konflik.
   - **Heartbeat berbasis progres (anti-zombie):** panggil `coord_claim(action="renew", ..., lease_token="...", progress_step=N, progress_hash="<hash-kerja-nyata>")`
     **hanya dari loop kerja utama** saat pekerjaan benar-benar maju — **jangan** memanggil `renew` dari background timer/ping terpisah.
   - Jika menerima error `draining` atau `409 CAS_CONFLICT`: **hentikan mutasi segera**, simpan checkpoint bila masih memungkinkan, lalu panggil `coord_claim(action="release", release_all=true)`.

3. **Setelah mengubah UI web → `qa_inspect` / `qa_compare_viewports`**
   - Verifikasi visual langsung pada dev server lokal (`localhost`): cek console/network error,
     *horizontal overflow*, dan screenshot Desktop + Mobile sebelum menyatakan selesai.

4. **Saat membuat dokumen desain → `doc_render`**
   - Kirim Markdown atau HTML/CSS self-contained (tanpa URL jaringan eksternal — rendering bersifat offline anti-SSRF),
     sertakan `(resource, lease_token)` bila resource di-claim atau `require_lease_for_writes` aktif,
     lalu periksa gambar preview yang dikembalikan gateway.

5. **Akhiri tugas / sebelum compaction → `mem_write` + `coord_claim(release)`**
   - Simpan keputusan penting, akar masalah bugfix, atau checkpoint terbaru lewat `mem_write`
     dengan `key` stabil, `expected_version` (CAS), serta `(resource, lease_token)` jika memegang lease.
   - Arsipkan memori yang sudah usang (`action="archive"`) dan segera lepas semua claim (`action="release"`).
