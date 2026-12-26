<script lang="ts">
  import { api, fmtBytes, fmtDateTime } from '../lib/api';
  import type { OutputItem } from '../lib/types';
  import Pagination from './Pagination.svelte';

  interface Props {
    project: string;
    onNotify: (msg: string) => void;
  }
  let { project, onNotify }: Props = $props();

  let files = $state<OutputItem[]>([]);
  let loading = $state(false);
  let preview = $state<OutputItem | null>(null);
  let textPreview = $state('');
  let page = $state(1);
  let pageSize = $state(12);

  let totalPages = $derived(Math.max(1, Math.ceil(files.length / pageSize)));
  let currentPage = $derived(Math.min(page, totalPages));
  let pagedFiles = $derived(files.slice((currentPage - 1) * pageSize, currentPage * pageSize));

  async function load() {
    loading = true;
    try {
      const res = await api.outputs(project || undefined);
      files = res.files;
      page = 1;
    } catch (err) {
      onNotify(err instanceof Error ? err.message : 'Gagal memuat daftar output');
    } finally {
      loading = false;
    }
  }

  $effect(() => {
    void project;
    load();
  });

  async function openPreview(item: OutputItem) {
    preview = item;
    textPreview = '';
    if (item.mime.startsWith('text/') || item.mime.includes('json')) {
      try {
        const res = await fetch(api.outputFileUrl(item.project, item.path), {
          credentials: 'same-origin',
        });
        textPreview = await res.text();
      } catch {
        textPreview = '(gagal membaca isi berkas)';
      }
    }
  }
</script>

<div class="card stack" style="gap: 10px">
  <div class="between">
    <div class="row">
      <strong>QA Screenshots &amp; Rendered Outputs</strong>
      <span class="badge">{files.length} berkas</span>
    </div>
    <button class="btn btn-sm" onclick={load} disabled={loading}>Refresh</button>
  </div>

  <div class="table-wrap">
    <table>
      <thead>
        <tr>
          <th>Project</th>
          <th>Path</th>
          <th>Tipe</th>
          <th>Ukuran</th>
          <th>Diubah</th>
        </tr>
      </thead>
      <tbody>
        {#if pagedFiles.length === 0}
          <tr><td colspan="5" class="muted" style="text-align: center; padding: 20px">Belum ada berkas output QA/dokumen.</td></tr>
        {:else}
          {#each pagedFiles as f}
            <tr class="clickable" onclick={() => openPreview(f)}>
              <td class="mono">{f.project}</td>
              <td class="mono"><strong>{f.path}</strong></td>
              <td class="mono muted">{f.mime}</td>
              <td class="mono">{fmtBytes(f.size_bytes)}</td>
              <td class="mono muted">{fmtDateTime(f.modified_ms)}</td>
            </tr>
          {/each}
        {/if}
      </tbody>
    </table>
  </div>

  <Pagination
    total={files.length}
    page={currentPage}
    {pageSize}
    pageSizes={[10, 12, 25, 50]}
    onPageChange={(p) => (page = p)}
    onPageSizeChange={(sz) => {
      pageSize = sz;
      page = 1;
    }}
  />
</div>

{#if preview}
  <div class="modal-bg" role="presentation" onclick={() => (preview = null)}>
    <div class="modal card stack" role="dialog" tabindex="-1" onclick={(e) => e.stopPropagation()} onkeydown={(e) => e.key === 'Escape' && (preview = null)}>
      <div class="between">
        <strong class="mono">{preview.project}/{preview.path}</strong>
        <div class="row">
          <a
            class="btn btn-sm"
            href={api.outputFileUrl(preview.project, preview.path)}
            target="_blank"
            rel="noopener"
            style="text-decoration: none"
          >
            Buka Tab Baru
          </a>
          <button class="btn btn-sm" onclick={() => (preview = null)}>Tutup</button>
        </div>
      </div>

      {#if preview.mime.startsWith('image/')}
        <img
          src={api.outputFileUrl(preview.project, preview.path)}
          alt={preview.path}
          style="max-width: 100%; max-height: 72vh; object-fit: contain; border-radius: 6px; background: #000"
        />
      {:else if preview.mime === 'application/pdf'}
        <iframe
          title={preview.path}
          src={api.outputFileUrl(preview.project, preview.path)}
          style="width: 100%; height: 70vh; border: 1px solid var(--border); border-radius: 6px"
        ></iframe>
      {:else}
        <pre class="text-prev">{textPreview || 'Memuat...'}</pre>
      {/if}
    </div>
  </div>
{/if}

<style>
  .modal-bg {
    position: fixed;
    inset: 0;
    background: rgba(0, 0, 0, 0.7);
    display: flex;
    align-items: center;
    justify-content: center;
    padding: 20px;
    z-index: 85;
  }
  .modal { width: min(920px, 95vw); max-height: 90vh; overflow: auto; }
  .text-prev {
    margin: 0;
    padding: 12px;
    background: #090e1c;
    border-radius: 7px;
    max-height: 68vh;
    overflow: auto;
    font-size: 12px;
    white-space: pre-wrap;
  }
</style>
