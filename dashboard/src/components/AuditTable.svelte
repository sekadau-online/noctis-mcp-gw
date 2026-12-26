<script lang="ts">
  import { fmtBytes, fmtDateTime, fmtTime } from '../lib/api';
  import type { AuditEvent } from '../lib/types';
  import Pagination from './Pagination.svelte';

  interface Props {
    events: AuditEvent[];
    paused: boolean;
    compact?: boolean;
    onTogglePause: () => void;
  }
  let { events, paused, compact = false, onTogglePause }: Props = $props();

  let search = $state('');
  let selected = $state<AuditEvent | null>(null);
  let page = $state(1);
  let fullPageSize = $state(15);
  let pageSize = $derived(compact ? 8 : fullPageSize);

  let visible = $derived.by(() => {
    const q = search.trim().toLowerCase();
    if (!q) return events;
    return events.filter(
      (e) =>
        e.tool.toLowerCase().includes(q) ||
        e.agent.toLowerCase().includes(q) ||
        (e.project ?? '').toLowerCase().includes(q) ||
        e.summary.toLowerCase().includes(q),
    );
  });

  let totalPages = $derived(Math.max(1, Math.ceil(visible.length / pageSize)));
  let currentPage = $derived(Math.min(page, totalPages));
  let paged = $derived(visible.slice((currentPage - 1) * pageSize, currentPage * pageSize));

  $effect(() => {
    void search;
    page = 1;
  });

  function downloadBlob(name: string, content: string, mime: string) {
    const blob = new Blob([content], { type: mime });
    const url = URL.createObjectURL(blob);
    const a = document.createElement('a');
    a.href = url;
    a.download = name;
    a.click();
    URL.revokeObjectURL(url);
  }

  function exportJson() {
    downloadBlob('noctis-audit-export.json', JSON.stringify(visible, null, 2), 'application/json');
  }

  function exportCsv() {
    const esc = (v: unknown) => `"${String(v ?? '').replace(/"/g, '""')}"`;
    const header = 'ts_ms,status,tool,agent,project,duration_ms,response_bytes,truncated,summary';
    const rows = visible.map((e) =>
      [e.ts_ms, e.ok ? 'OK' : 'ERR', e.tool, e.agent, e.project ?? '', e.duration_ms, e.response_bytes, e.truncated, e.summary]
        .map(esc)
        .join(','),
    );
    downloadBlob('noctis-audit-export.csv', [header, ...rows].join('\n'), 'text/csv');
  }
</script>

<div class={['card feed-card', compact && 'compact-card']}>
  <div class="feed-head">
    <div class="between">
      <div class="row" style="gap: 7px">
        <span class={['live-dot', paused && 'paused']}></span>
        <strong style="font-size: 14px">Audit Live Feed</strong>
        <span class="badge num">{visible.length}</span>
      </div>
      <div class="row" style="gap: 5px">
        <button class="btn btn-sm" onclick={exportCsv} disabled={visible.length === 0} title="Unduh CSV">CSV</button>
        <button class="btn btn-sm" onclick={exportJson} disabled={visible.length === 0} title="Unduh JSON">JSON</button>
        <button class="btn btn-sm" onclick={onTogglePause}>
          {paused ? 'Resume' : 'Pause'}
        </button>
      </div>
    </div>
    <input
      class="input"
      style="width: 100%; font-size: 12.5px"
      placeholder="Cari tool, agent, project, atau pesan error..."
      bind:value={search}
    />
  </div>

  {#if compact}
    <div class="stream-list">
      {#if paged.length === 0}
        <div class="muted" style="text-align: center; padding: 36px 12px">Belum ada event audit.</div>
      {:else}
        {#each paged as ev}
          <button type="button" class={['ev-item', !ev.ok && 'is-err']} onclick={() => (selected = ev)}>
            <div class="between" style="gap: 6px">
              <div class="row" style="gap: 6px; min-width: 0">
                <span class={`badge ${ev.ok ? 'badge-ok' : 'badge-err'}`}>{ev.ok ? 'OK' : 'ERR'}</span>
                <strong class="mono ev-tool">{ev.tool}</strong>
              </div>
              <span class="mono muted" style="font-size: 11px; flex-shrink: 0">
                {ev.duration_ms}ms • {fmtTime(ev.ts_ms)}
              </span>
            </div>
            <div class="ev-meta mono muted">
              <span>{ev.agent}</span>
              {#if ev.project}<span>• {ev.project}</span>{/if}
              {#if ev.response_bytes > 0}<span>• {fmtBytes(ev.response_bytes)}</span>{/if}
            </div>
            <div class="ev-sum">{ev.summary}</div>
          </button>
        {/each}
      {/if}
    </div>
  {:else}
    <div class="desktop-table table-wrap">
      <table>
        <thead>
          <tr>
            <th>Waktu</th>
            <th>Status</th>
            <th>Tool</th>
            <th>Agent</th>
            <th>Project</th>
            <th>Durasi</th>
            <th>Payload</th>
            <th>Ringkasan</th>
          </tr>
        </thead>
        <tbody>
          {#if paged.length === 0}
            <tr><td colspan="8" class="muted" style="text-align: center; padding: 24px">Belum ada event audit.</td></tr>
          {:else}
            {#each paged as ev}
              <tr class="clickable" onclick={() => (selected = ev)}>
                <td class="mono muted">{fmtTime(ev.ts_ms)}</td>
                <td><span class={`badge ${ev.ok ? 'badge-ok' : 'badge-err'}`}>{ev.ok ? 'OK' : 'ERR'}</span></td>
                <td class="mono"><strong>{ev.tool}</strong></td>
                <td class="mono">{ev.agent}</td>
                <td class="mono muted">{ev.project ?? '—'}</td>
                <td class="mono">{ev.duration_ms} ms</td>
                <td class="mono muted">{ev.response_bytes > 0 ? fmtBytes(ev.response_bytes) : '—'}</td>
                <td class="summary-cell">{ev.summary}</td>
              </tr>
            {/each}
          {/if}
        </tbody>
      </table>
    </div>

    <div class="mobile-cards">
      {#if paged.length === 0}
        <div class="muted" style="text-align: center; padding: 24px">Belum ada event audit.</div>
      {:else}
        {#each paged as ev}
          <button type="button" class={['ev-item', !ev.ok && 'is-err']} onclick={() => (selected = ev)}>
            <div class="between">
              <div class="row" style="gap: 6px">
                <span class={`badge ${ev.ok ? 'badge-ok' : 'badge-err'}`}>{ev.ok ? 'OK' : 'ERR'}</span>
                <strong class="mono">{ev.tool}</strong>
              </div>
              <span class="mono muted" style="font-size: 11px">{ev.duration_ms}ms • {fmtTime(ev.ts_ms)}</span>
            </div>
            <div class="ev-meta mono muted">{ev.agent} {ev.project ? `• ${ev.project}` : ''}</div>
            <div class="ev-sum">{ev.summary}</div>
          </button>
        {/each}
      {/if}
    </div>
  {/if}

  <Pagination
    total={visible.length}
    page={currentPage}
    {pageSize}
    pageSizes={[10, 15, 25, 50]}
    {compact}
    onPageChange={(p) => (page = p)}
    onPageSizeChange={(sz) => {
      fullPageSize = sz;
      page = 1;
    }}
  />
</div>

{#if selected}
  <div class="drawer-backdrop" role="presentation" onclick={() => (selected = null)}>
    <div
      class="drawer card stack"
      role="dialog"
      tabindex="-1"
      onclick={(e) => e.stopPropagation()}
      onkeydown={(e) => e.key === 'Escape' && (selected = null)}
    >
      <div class="between">
        <div class="row">
          <span class={`badge ${selected.ok ? 'badge-ok' : 'badge-err'}`}>
            {selected.ok ? 'OK' : 'ERROR'}
          </span>
          <strong class="mono">{selected.tool}</strong>
        </div>
        <button class="btn btn-sm" onclick={() => (selected = null)}>Tutup</button>
      </div>
      <div class="muted mono" style="font-size: 12px">
        {fmtDateTime(selected.ts_ms)} • agent={selected.agent} • project={selected.project ?? '(global)'} • {selected.duration_ms}ms • {fmtBytes(selected.response_bytes)} {selected.truncated ? '(truncated)' : ''}
      </div>
      <div>
        <div class="muted" style="font-size: 12px; margin-bottom: 4px">Summary</div>
        <pre class="code-box">{selected.summary}</pre>
      </div>
      <div>
        <div class="muted" style="font-size: 12px; margin-bottom: 4px">Arguments (Redacted)</div>
        <pre class="code-box">{JSON.stringify(selected.args, null, 2)}</pre>
      </div>
    </div>
  </div>
{/if}

<style>
  .feed-card { display: flex; flex-direction: column; gap: 10px; }
  .compact-card {
    height: calc(100vh - 196px);
    min-height: 460px;
    max-height: 780px;
    position: sticky;
    top: 12px;
  }
  .feed-head { display: flex; flex-direction: column; gap: 8px; flex-shrink: 0; }
  .stream-list {
    flex: 1;
    overflow-y: auto;
    display: flex;
    flex-direction: column;
    gap: 6px;
    padding-right: 3px;
  }
  .ev-item {
    width: 100%;
    text-align: left;
    background: rgba(6, 11, 24, 0.62);
    border: 1px solid rgba(148, 163, 184, 0.11);
    border-radius: 11px;
    padding: 9px 11px;
    cursor: pointer;
    display: flex;
    flex-direction: column;
    gap: 4px;
    transition: background 0.18s, border-color 0.18s, box-shadow 0.18s;
  }
  .ev-item.is-err {
    border-color: rgba(251, 113, 133, 0.28);
    background: radial-gradient(circle at 95% 15%, rgba(244, 63, 94, 0.12), transparent 60%), rgba(22, 10, 22, 0.56);
  }
  .ev-item:hover {
    background: rgba(34, 211, 238, 0.08);
    border-color: rgba(56, 189, 248, 0.36);
    box-shadow: 0 0 18px rgba(34, 211, 238, 0.1);
  }
  .ev-tool { font-size: 12.5px; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  .ev-meta { font-size: 11px; display: flex; gap: 6px; flex-wrap: wrap; }
  .ev-sum { font-size: 12px; color: #cbd5e1; white-space: nowrap; overflow: hidden; text-overflow: ellipsis; }

  .live-dot {
    width: 8px;
    height: 8px;
    border-radius: 99px;
    background: var(--ok);
    box-shadow: 0 0 10px rgba(52, 211, 153, 0.7);
    animation: pulse-halo 2.2s ease-in-out infinite;
  }
  .live-dot.paused { background: var(--warn); box-shadow: none; animation: none; }

  .summary-cell { max-width: 340px; white-space: nowrap; overflow: hidden; text-overflow: ellipsis; }
  .mobile-cards { display: none; flex-direction: column; gap: 7px; }
  .drawer-backdrop {
    position: fixed;
    inset: 0;
    background: rgba(0, 0, 0, 0.62);
    backdrop-filter: blur(4px);
    display: flex;
    justify-content: flex-end;
    z-index: 80;
  }
  .drawer { width: min(540px, 95vw); height: 100%; border-radius: 0; overflow-y: auto; padding: 20px; }
  .code-box {
    margin: 0;
    padding: 10px 12px;
    background: #070b14;
    border: 1px solid var(--border);
    border-radius: 8px;
    overflow-x: auto;
    font-size: 12px;
    white-space: pre-wrap;
    word-break: break-word;
  }

  @media (max-width: 1179px) {
    .compact-card { position: static; height: auto; min-height: 0; max-height: 520px; }
  }
  @media (max-width: 767px) {
    .desktop-table { display: none; }
    .mobile-cards { display: flex; }
  }
</style>
