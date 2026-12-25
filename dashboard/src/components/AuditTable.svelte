<script lang="ts">
  import { fmtBytes, fmtDateTime, fmtTime } from '../lib/api';
  import type { AuditEvent } from '../lib/types';

  interface Props {
    events: AuditEvent[];
    paused: boolean;
    onTogglePause: () => void;
  }
  let { events, paused, onTogglePause }: Props = $props();

  let search = $state('');
  let selected = $state<AuditEvent | null>(null);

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

<div class="card stack" style="gap: 10px">
  <div class="between">
    <div class="row">
      <strong>Audit Feed</strong>
      <span class="badge">{visible.length} events</span>
    </div>
    <div class="row">
      <input
        class="input"
        style="width: 200px"
        placeholder="Cari tool / agent / pesan..."
        bind:value={search}
      />
      <button class="btn btn-sm" onclick={exportCsv} disabled={visible.length === 0}>Export CSV</button>
      <button class="btn btn-sm" onclick={exportJson} disabled={visible.length === 0}>Export JSON</button>
      <button class="btn btn-sm" onclick={onTogglePause}>
        {paused ? 'Resume Live' : 'Pause Live'}
      </button>
    </div>
  </div>

  <div class="table-wrap">
    <table>
      <thead>
        <tr>
          <th>Waktu</th>
          <th>Status</th>
          <th>Tool</th>
          <th>Agent</th>
          <th>Project</th>
          <th>Durasi</th>
          <th>Ringkasan</th>
        </tr>
      </thead>
      <tbody>
        {#if visible.length === 0}
          <tr><td colspan="7" class="muted" style="text-align: center; padding: 22px">Belum ada event audit.</td></tr>
        {:else}
          {#each visible as ev}
            <tr class="clickable" onclick={() => (selected = ev)}>
              <td class="mono muted">{fmtTime(ev.ts_ms)}</td>
              <td>
                <span class={`badge ${ev.ok ? 'badge-ok' : 'badge-err'}`}>
                  {ev.ok ? 'OK' : 'ERR'}
                </span>
              </td>
              <td class="mono"><strong>{ev.tool}</strong></td>
              <td class="mono">{ev.agent}</td>
              <td class="mono muted">{ev.project ?? '—'}</td>
              <td class="mono">{ev.duration_ms} ms</td>
              <td class="summary-cell">{ev.summary}</td>
            </tr>
          {/each}
        {/if}
      </tbody>
    </table>
  </div>
</div>

{#if selected}
  <div class="drawer-backdrop" role="presentation" onclick={() => (selected = null)}>
    <div class="drawer card stack" role="dialog" tabindex="-1" onclick={(e) => e.stopPropagation()} onkeydown={(e) => e.key === 'Escape' && (selected = null)}>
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
  .summary-cell {
    max-width: 340px;
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }
  .drawer-backdrop {
    position: fixed;
    inset: 0;
    background: rgba(0, 0, 0, 0.58);
    display: flex;
    justify-content: flex-end;
    z-index: 80;
  }
  .drawer {
    width: min(520px, 94vw);
    height: 100%;
    border-radius: 0;
    overflow-y: auto;
    padding: 20px;
  }
  .code-box {
    margin: 0;
    padding: 10px 12px;
    background: #090e1c;
    border: 1px solid var(--border);
    border-radius: 7px;
    overflow-x: auto;
    font-size: 12px;
    white-space: pre-wrap;
    word-break: break-word;
  }
</style>
