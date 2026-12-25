<script lang="ts">
  import { fmtTime } from '../lib/api';
  import type { TimeBucket } from '../lib/types';

  interface Props {
    buckets: TimeBucket[];
    selectedBucketTs: number | null;
    onSelectBucket: (tsMs: number | null) => void;
  }
  let { buckets, selectedBucketTs, onSelectBucket }: Props = $props();

  let hoverIdx = $state<number | null>(null);

  const W = 680;
  const H = 210;
  const PAD = { top: 18, right: 44, bottom: 26, left: 36 };
  const plotW = W - PAD.left - PAD.right;
  const plotH = H - PAD.top - PAD.bottom;

  let maxCalls = $derived(Math.max(1, ...buckets.map((b) => b.ok + b.err)));
  let maxMs = $derived(Math.max(10, ...buckets.map((b) => b.avg_ms)));

  let barW = $derived(buckets.length > 0 ? Math.max(4, plotW / buckets.length - 4) : 12);

  let latencyPath = $derived.by(() => {
    if (buckets.length === 0) return '';
    return buckets
      .map((b, i) => {
        const x = PAD.left + (i + 0.5) * (plotW / buckets.length);
        const y = PAD.top + plotH - (b.avg_ms / maxMs) * plotH;
        return `${i === 0 ? 'M' : 'L'}${x.toFixed(1)},${y.toFixed(1)}`;
      })
      .join(' ');
  });

  let hovered = $derived(hoverIdx !== null ? buckets[hoverIdx] ?? null : null);

  let gridLines = $derived(
    [0, 0.5, 1].map((frac) => ({
      y: PAD.top + plotH * (1 - frac),
      callsLabel: Math.round(maxCalls * frac),
      msLabel: Math.round(maxMs * frac),
    })),
  );

  let bars = $derived.by(() => {
    if (buckets.length === 0) return [];
    const step = plotW / buckets.length;
    return buckets.map((b, i) => ({
      b,
      i,
      step,
      hitX: PAD.left + i * step,
      x: PAD.left + i * step + (step - barW) / 2,
      okH: (b.ok / maxCalls) * plotH,
      errH: (b.err / maxCalls) * plotH,
      isSel: selectedBucketTs === b.ts_ms,
      showLabel: i % 4 === 0 || i === buckets.length - 1,
    }));
  });
</script>

<div class="card stack" style="gap: 8px">
  <div class="between">
    <div>
      <strong>Traffic &amp; Error Timeline</strong>
      <span class="muted" style="font-size: 12px; margin-left: 8px">
        Klik bar untuk filter log pada slot waktu
      </span>
    </div>
    <div class="row" style="font-size: 12px">
      <span class="leg"><i style="background: var(--ok)"></i>OK</span>
      <span class="leg"><i style="background: var(--err)"></i>Error</span>
      <span class="leg"><i style="background: var(--accent)"></i>Avg ms</span>
      {#if selectedBucketTs !== null}
        <button class="btn btn-sm" onclick={() => onSelectBucket(null)}>Reset slot</button>
      {/if}
    </div>
  </div>

  {#if buckets.length === 0}
    <div class="muted" style="padding: 40px 0; text-align: center">
      Belum ada data audit pada rentang waktu ini.
    </div>
  {:else}
    <div class="chart-box">
      <svg viewBox={`0 0 ${W} ${H}`} class="svg-chart" role="img" aria-label="Traffic timeline">
        {#each gridLines as g}
          <line x1={PAD.left} x2={W - PAD.right} y1={g.y} y2={g.y} stroke="#22304f" stroke-dasharray="3 3" />
          <text x={PAD.left - 6} y={g.y + 4} text-anchor="end" fill="#8ea1c2" font-size="10">
            {g.callsLabel}
          </text>
          <text x={W - PAD.right + 6} y={g.y + 4} text-anchor="start" fill="#38bdf8" font-size="10">
            {g.msLabel}ms
          </text>
        {/each}

        {#each bars as bar}
          <g
            class="bar-hit"
            role="button"
            tabindex="0"
            onmouseenter={() => (hoverIdx = bar.i)}
            onmouseleave={() => (hoverIdx = null)}
            onclick={() => onSelectBucket(bar.isSel ? null : bar.b.ts_ms)}
            onkeydown={(e) => e.key === 'Enter' && onSelectBucket(bar.isSel ? null : bar.b.ts_ms)}
          >
            <rect
              x={bar.hitX}
              y={PAD.top}
              width={bar.step}
              height={plotH}
              fill={bar.isSel ? 'rgba(56,189,248,0.16)' : hoverIdx === bar.i ? 'rgba(255,255,255,0.04)' : 'transparent'}
            />
            {#if bar.b.ok > 0}
              <rect x={bar.x} y={PAD.top + plotH - bar.okH} width={barW} height={bar.okH} rx="2" fill="#22c55e" />
            {/if}
            {#if bar.b.err > 0}
              <rect x={bar.x} y={PAD.top + plotH - bar.okH - bar.errH} width={barW} height={bar.errH} rx="2" fill="#ef4444" />
            {/if}
            {#if bar.showLabel}
              <text x={bar.x + barW / 2} y={H - 6} text-anchor="middle" fill="#8ea1c2" font-size="10">
                {fmtTime(bar.b.ts_ms).slice(0, 5)}
              </text>
            {/if}
          </g>
        {/each}

        <path d={latencyPath} fill="none" stroke="#38bdf8" stroke-width="2" />
      </svg>

      {#if hovered}
        <div class="tooltip mono">
          <strong>{fmtTime(hovered.ts_ms)}</strong>
          <span>OK: {hovered.ok}</span>
          <span>Err: {hovered.err}</span>
          <span>Avg: {hovered.avg_ms} ms</span>
        </div>
      {/if}
    </div>
  {/if}
</div>

<style>
  .chart-box { position: relative; }
  .svg-chart { width: 100%; height: auto; display: block; }
  .bar-hit { cursor: pointer; outline: none; }
  .leg { display: inline-flex; align-items: center; gap: 5px; color: var(--muted); }
  .leg i { width: 9px; height: 9px; border-radius: 2px; display: inline-block; }
  .tooltip {
    position: absolute;
    top: 6px;
    right: 52px;
    background: rgba(10, 15, 29, 0.92);
    border: 1px solid var(--border);
    border-radius: 6px;
    padding: 5px 9px;
    font-size: 11px;
    display: flex;
    gap: 10px;
    pointer-events: none;
  }
</style>
