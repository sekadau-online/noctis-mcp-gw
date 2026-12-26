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

<div class="card stack" style="gap: 10px">
  <div class="between">
    <div class="row" style="gap: 7px">
      <span class="dot-accent"></span>
      <strong style="font-size: 14px; letter-spacing: -0.01em">Latensi &amp; Volume per Tool</strong>
    </div>
    {#if selectedTool}
      <button class="btn btn-sm btn-primary" onclick={() => onSelectTool('')}>{selectedTool} ×</button>
    {/if}
  </div>

  {#if tools.length === 0}
    <div class="muted" style="padding: 20px 0; text-align: center">Belum ada panggilan tool.</div>
  {:else}
    <div class="stack" style="gap: 7px">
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
  .dot-accent {
    width: 7px;
    height: 7px;
    border-radius: 99px;
    background: #818cf8;
    box-shadow: 0 0 8px rgba(129, 140, 248, 0.8);
  }
  .tool-row {
    width: 100%;
    text-align: left;
    background: rgba(6, 11, 24, 0.56);
    border: 1px solid rgba(148, 163, 184, 0.08);
    border-radius: 11px;
    padding: 8px 10px;
    cursor: pointer;
    display: flex;
    flex-direction: column;
    gap: 6px;
    transition: background 0.2s, border-color 0.2s, box-shadow 0.2s;
  }
  .tool-row:hover, .tool-row.active {
    background: rgba(34, 211, 238, 0.08);
    border-color: rgba(56, 189, 248, 0.35);
    box-shadow: 0 0 18px rgba(34, 211, 238, 0.1);
  }
  .track {
    position: relative;
    height: 7px;
    border-radius: 99px;
    background: rgba(4, 7, 18, 0.9);
    overflow: hidden;
  }
  .bar-p95 {
    position: absolute;
    inset: 0 auto 0 0;
    background: linear-gradient(90deg, rgba(99, 102, 241, 0.36), rgba(167, 139, 250, 0.65));
    border-radius: 99px;
    transition: width 0.45s cubic-bezier(0.22, 1, 0.36, 1);
  }
  .bar-avg {
    position: absolute;
    inset: 0 auto 0 0;
    background: linear-gradient(90deg, #06b6d4, #38bdf8, #34d399);
    background-size: 180% 100%;
    border-radius: 99px;
    box-shadow: 0 0 10px rgba(34, 211, 238, 0.45);
    transition: width 0.45s cubic-bezier(0.22, 1, 0.36, 1);
  }
</style>
