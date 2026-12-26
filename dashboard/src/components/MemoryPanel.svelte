<script lang="ts">
  import { api, fmtDateTime } from '../lib/api';
  import type { MemoryRecord } from '../lib/types';
  import Pagination from './Pagination.svelte';

  interface Props {
    project: string;
    projects: string[];
    isAdmin: boolean;
    onNotify: (msg: string) => void;
    onChanged: () => void;
  }
  let { project, projects, isAdmin, onNotify, onChanged }: Props = $props();

  let query = $state('');
  let kind = $state('');
  let records = $state<MemoryRecord[]>([]);
  let loading = $state(false);
  let showForm = $state(false);
  let page = $state(1);
  let pageSize = $state(10);

  let totalPages = $derived(Math.max(1, Math.ceil(records.length / pageSize)));
  let currentPage = $derived(Math.min(page, totalPages));
  let pagedRecords = $derived(records.slice((currentPage - 1) * pageSize, currentPage * pageSize));

  let fProject = $state('');
  let fKey = $state('');
  let fKind = $state('decision');
  let fSource = $state('');
  let fContent = $state('');
  let fExpVer = $state<number | undefined>(undefined);

  async function search() {
    loading = true;
    try {
      const res = await api.memories(query, project, kind);
      records = res.records;
      page = 1;
    } catch (err) {
      onNotify(err instanceof Error ? err.message : 'Gagal memuat memori');
    } finally {
      loading = false;
    }
  }

  $effect(() => {
    void project;
    void kind;
    search();
  });

  function openNew() {
    fProject = project || projects[0] || '';
    fKey = '';
    fKind = 'decision';
    fSource = '';
    fContent = '';
    fExpVer = undefined;
    showForm = true;
  }

  function openEdit(r: MemoryRecord) {
    fProject = r.project;
    fKey = r.key;
    fKind = r.kind;
    fSource = r.source;
    fContent = r.content;
    fExpVer = r.version;
    showForm = true;
  }

  async function saveMemory(e: SubmitEvent) {
    e.preventDefault();
    try {
      await api.upsertMemory({
        project: fProject,
        key: fKey,
        kind: fKind,
        content: fContent,
        source: fSource,
        expected_version: fExpVer,
      });
      showForm = false;
      onNotify(`Memori '${fProject}/${fKey}' tersimpan.`);
      await search();
      onChanged();
    } catch (err) {
      onNotify(err instanceof Error ? err.message : 'Gagal menyimpan memori');
    }
  }

  async function archive(r: MemoryRecord) {
    if (!confirm(`Arsipkan memori '${r.project}/${r.key}'?`)) return;
    try {
      await api.archiveMemory(r.project, r.key);
      onNotify(`Memori '${r.key}' diarsipkan.`);
      await search();
      onChanged();
    } catch (err) {
      onNotify(err instanceof Error ? err.message : 'Gagal mengarsipkan memori');
    }
  }

  async function runVacuum() {
    try {
      const res = await api.vacuum();
      onNotify(`Vacuum selesai: ${res.expired_memories} memori & ${res.expired_claims} claim dihapus.`);
      await search();
      onChanged();
    } catch (err) {
      onNotify(err instanceof Error ? err.message : 'Vacuum gagal');
    }
  }
</script>

<div class="card stack" style="gap: 12px">
  <div class="between">
    <div class="row">
      <strong>Memory Explorer (SQLite FTS5)</strong>
      <span class="badge">{records.length} entri</span>
    </div>
    <div class="row">
      {#if isAdmin}
        <button class="btn btn-primary btn-sm" onclick={openNew}>+ Tambah Memori</button>
        <button class="btn btn-sm" onclick={runVacuum}>Vacuum DB</button>
        <a class="btn btn-sm" href={api.exportUrl(project || undefined)} style="text-decoration: none">
          Export JSON
        </a>
      {/if}
    </div>
  </div>

  <form class="row" onsubmit={(e) => { e.preventDefault(); search(); }}>
    <input
      class="input"
      style="flex: 1; min-width: 200px"
      placeholder="Cari FTS5 (mis. chart, auth, bugfix)..."
      bind:value={query}
    />
    <select class="select" bind:value={kind}>
      <option value="">Semua kind</option>
      <option value="decision">decision</option>
      <option value="fact">fact</option>
      <option value="bugfix">bugfix</option>
      <option value="checkpoint">checkpoint</option>
      <option value="preference">preference</option>
    </select>
    <button class="btn" type="submit" disabled={loading}>Cari</button>
  </form>

  {#if showForm && isAdmin}
    <form class="card stack" style="background: #0d1426; gap: 10px" onsubmit={saveMemory}>
      <div class="between">
        <strong>{fExpVer !== undefined ? `Edit Memori (CAS v${fExpVer})` : 'Tambah Memori Baru'}</strong>
        <button type="button" class="btn btn-sm" onclick={() => (showForm = false)}>Batal</button>
      </div>
      <div class="row">
        <input class="input mono" placeholder="project" bind:value={fProject} required />
        <input class="input mono" placeholder="key" bind:value={fKey} required />
        <select class="select" bind:value={fKind}>
          <option value="decision">decision</option>
          <option value="fact">fact</option>
          <option value="bugfix">bugfix</option>
          <option value="checkpoint">checkpoint</option>
          <option value="preference">preference</option>
        </select>
        <input class="input" style="flex: 1" placeholder="source (wajib: path/commit/test/URL)" bind:value={fSource} required />
      </div>
      <textarea class="textarea" rows="3" placeholder="Isi memori..." bind:value={fContent} required></textarea>
      <div class="row">
        <button class="btn btn-primary btn-sm" type="submit">Simpan</button>
      </div>
    </form>
  {/if}

  <div class="stack" style="gap: 8px">
    {#if pagedRecords.length === 0}
      <div class="muted" style="text-align: center; padding: 20px">Tidak ada memori ditemukan.</div>
    {:else}
      {#each pagedRecords as r}
        <div class="mem-item">
          <div class="between">
            <div class="row">
              <span class="badge badge-accent">{r.kind}</span>
              <strong class="mono">{r.project}/{r.key}</strong>
              <span class="badge">v{r.version}</span>
            </div>
            <div class="row">
              <span class="muted mono" style="font-size: 11px">
                {r.updated_by} • {fmtDateTime(r.updated_at * 1000)}
              </span>
              {#if isAdmin}
                <button class="btn btn-sm" onclick={() => openEdit(r)}>Edit</button>
                <button class="btn btn-danger btn-sm" onclick={() => archive(r)}>Archive</button>
              {/if}
            </div>
          </div>
          <p class="mem-content">{r.content}</p>
          {#if r.source}
            <div class="muted mono" style="font-size: 11px">source: {r.source}</div>
          {/if}
        </div>
      {/each}
    {/if}
  </div>

  <Pagination
    total={records.length}
    page={currentPage}
    {pageSize}
    pageSizes={[5, 10, 20, 30]}
    onPageChange={(p) => (page = p)}
    onPageSizeChange={(sz) => {
      pageSize = sz;
      page = 1;
    }}
  />
</div>

<style>
  .mem-item {
    border: 1px solid rgba(148, 163, 184, 0.11);
    background: rgba(6, 11, 24, 0.58);
    border-radius: 12px;
    padding: 11px 13px;
    display: flex;
    flex-direction: column;
    gap: 6px;
    transition: border-color 0.18s ease, background 0.18s ease;
  }
  .mem-item:hover {
    border-color: rgba(56, 189, 248, 0.28);
    background: rgba(11, 19, 38, 0.72);
  }
  .mem-content { margin: 0; white-space: pre-wrap; word-break: break-word; }
</style>
