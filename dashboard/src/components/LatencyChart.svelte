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
    <strong>Latensi &amp; Volume per Tool</strong>
    {#if selectedTool}
      <button class="btn btn-sm" onclick={() => onSelectTool('')}>Reset: {selectedTool}</button>
    {/if}
  </div>

  {#if tools.length === 0}
    <div class="muted" style="padding: 24px 0; text-align: center">Belum ada panggilan tool.</div>
  {:else}
    <div class="stack" style="gap: 8px">
      {#each rows as { t, avgPct, p95Pct }}
        <button
          type="button"
          class={['tool-row', selectedTool === t.tool && 'active']}
          onclick={() => onSelectTool(selectedTool === t.tool ? '' : t.tool)}
        >
          <div class="between" style="font-size: 12px">
            <span class="mono"><strong>{t.tool}</strong></span>
            <span class="mono muted">
              {t.total}x ({t.err > 0 ? `${t.err} err, ` : ''}avg {t.avg_ms}ms / p95 {t.p95_ms}ms{t.est_tokens > 0 ? ` • ~${t.est_tokens} tok` : ''})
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
    background: transparent;
    border: 1px solid transparent;
    border-radius: 7px;
    padding: 6px 8px;
    cursor: pointer;
    display: flex;
    flex-direction: column;
    gap: 5px;
  }
  .tool-row:hover, .tool-row.active {
    background: rgba(56, 189, 248, 0.08);
    border-color: rgba(56, 189, 248, 0.45);
  }
  .track {
    position: relative;
    height: 8px;
    border-radius: 99px;
    background: #0d1426;
    overflow: hidden;
  }
  .bar-p95 {
    position: absolute;
    inset: 0 auto 0 0;
    background: rgba(167, 139, 250, 0.45);
    border-radius: 99px;
  }
  .bar-avg {
    position: absolute;
    inset: 0 auto 0 0;
    background: var(--accent);
    border-radius: 99px;
  }
</style>
