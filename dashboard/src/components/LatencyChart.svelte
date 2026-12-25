<script lang="ts">
  import type { ToolMetric } from '../lib/types';

  interface Props {
    tools: ToolMetric[];
    selectedTool: string;
    onSelectTool: (tool: string) => void;
  }
  let { tools, selectedTool, onSelectTool }: Props = $props();

  let maxP95 = $derived(Math.max(10, ...tools.map((t) => t.p95_ms)));
  let rows = $derived(
    tools.map((t) => ({
      t,
      avgPct: Math.min(100, (t.avg_ms / maxP95) * 100),
      p95Pct: Math.min(100, (t.p95_ms / maxP95) * 100),
    })),
  );
</script>

<div class="card stack" style="gap: 8px">
  <div class="between">
    <strong style="font-size: 14px">Latensi &amp; Volume per Tool</strong>
    {#if selectedTool}
      <button class="btn btn-sm btn-primary" onclick={() => onSelectTool('')}>{selectedTool} ×</button>
    {/if}
  </div>

  {#if tools.length === 0}
    <div class="muted" style="padding: 20px 0; text-align: center">Belum ada panggilan tool.</div>
  {:else}
    <div class="stack" style="gap: 6px">
      {#each rows as { t, avgPct, p95Pct }}
        <button
          type="button"
          class={['tool-row', selectedTool === t.tool && 'active']}
          onclick={() => onSelectTool(selectedTool === t.tool ? '' : t.tool)}
        >
          <div class="between" style="font-size: 12px; gap: 6px">
            <span class="mono"><strong>{t.tool}</strong></span>
            <span class="mono muted" style="font-size: 11px">
              {t.total}x {#if t.err > 0}<span style="color: #fda4af">({t.err} err)</span>{/if} • {t.avg_ms}/{t.p95_ms}ms{t.est_tokens > 0 ? ` • ~${t.est_tokens}t` : ''}
            </span>
          </div>
          <div class="track">
            <div class="bar-p95" style={`width: ${p95Pct}%`}></div>
            <div class="bar-avg" style={`width: ${avgPct}%`}></div>
          </div>
        </button>
      {/each}
    </div>
  {/if}
</div>

<style>
  .tool-row {
    width: 100%;
    text-align: left;
    background: rgba(8, 13, 26, 0.45);
    border: 1px solid transparent;
    border-radius: 8px;
    padding: 6px 8px;
    cursor: pointer;
    display: flex;
    flex-direction: column;
    gap: 5px;
    transition: background 0.14s, border-color 0.14s;
  }
  .tool-row:hover, .tool-row.active {
    background: rgba(56, 189, 248, 0.09);
    border-color: rgba(56, 189, 248, 0.45);
  }
  .track { position: relative; height: 6px; border-radius: 99px; background: #080d1a; overflow: hidden; }
  .bar-p95 { position: absolute; inset: 0 auto 0 0; background: rgba(167, 139, 250, 0.42); border-radius: 99px; transition: width 0.25s; }
  .bar-avg { position: absolute; inset: 0 auto 0 0; background: linear-gradient(90deg, #0284c7, #38bdf8); border-radius: 99px; transition: width 0.25s; }
</style>
