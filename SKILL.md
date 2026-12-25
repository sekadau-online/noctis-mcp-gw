---
name: noctis-mcp-gw
description: >-
  SOP kolaborasi multi-agent hemat token memakai noctis-mcp-gw: recall memori
  konteks (SQLite FTS5), claim resource ber-TTL anti-timpa, uji visual live
  Chromium, dan render dokumen desain.
---

# SOP Multi-Agent — `noctis-mcp-gw`

Ikuti urutan singkat ini agar pekerjaan lintas sesi dan lintas agen tetap sinkron,
hemat token, dan tidak saling menimpa:

1. **Mulai sesi → `mem_recall`**
   - Panggil `mem_recall(project="<nama-repo>", kind="checkpoint")` atau `query="<topik>"`
     untuk membaca keputusan arsitektur & checkpoint terakhir sebelum mengasumsikan apa pun.
   - Jangan menyimpan kode sumber mentah atau nomor baris di memori — kode tetap dibaca lewat file/`rg`.

2. **Sebelum mengedit file/modul/port → `coord_claim`**
   - Panggil `coord_claim(action="acquire", project="<nama-repo>", resource="<path-atau-port>", purpose="<ringkas>")`.
   - Jika ditolak karena sedang dipegang agen lain, **jangan menimpa**; kerjakan bagian lain atau tunggu lease selesai.
   - Setelah selesai, segera panggil `coord_claim(action="release", ...)`.

3. **Setelah mengubah UI web → `qa_inspect` / `qa_compare_viewports`**
   - Verifikasi visual langsung pada dev server lokal (`localhost`): cek console/network error,
     *horizontal overflow*, dan screenshot Desktop + Mobile sebelum menyatakan selesai.

4. **Saat membuat dokumen desain → `doc_render`**
   - Kirim Markdown atau HTML/CSS self-contained (tanpa URL jaringan eksternal — rendering bersifat offline anti-SSRF),
     lalu periksa gambar preview yang dikembalikan gateway.

5. **Akhiri tugas / sebelum compaction → `mem_write`**
   - Simpan keputusan penting, akar masalah bugfix, atau checkpoint terbaru lewat `mem_write`
     dengan `key` stabil dan `expected_version` (CAS) bila memperbarui entri yang sudah ada.
   - Arsipkan memori yang sudah usang (`action="archive"`) agar tidak memicu halusinasi di sesi berikutnya.
