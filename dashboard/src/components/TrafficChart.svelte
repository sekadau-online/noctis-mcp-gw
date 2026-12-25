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
  let mode = $state<'area' | 'bars'>('area');
  let chartEl = $state<HTMLButtonElement | null>(null);

  const W = 760;
  const H = 232;
  const PAD = { top: 16, right: 48, bottom: 26, left: 36 };
  const plotW = W - PAD.left - PAD.right;
  const plotH = H - PAD.top - PAD.bottom;

  function niceMax(val: number, minStep = 4): number {
    if (val <= minStep) return minStep;
    const mag = Math.pow(10, Math.floor(Math.log10(val)));
    const norm = val / mag;
    const step = norm <= 1.2 ? 1.2 : norm <= 2 ? 2 : norm <= 4 ? 4 : norm <= 6 ? 6 : 10;
    return Math.ceil(step * mag);
  }

  function fmtMsAxis(ms: number): string {
    return ms >= 1000 ? `${(ms / 1000).toFixed(1)}s` : `${Math.round(ms)}ms`;
  }

  /** Monotone cubic Hermite spline (Fritsch-Carlson) — halus tanpa overshoot di bawah nol. */
  function smoothLine(pts: { x: number; y: number }[]): string {
    const n = pts.length;
    if (n === 0) return '';
    if (n === 1) return `M${pts[0].x.toFixed(1)},${pts[0].y.toFixed(1)}`;
    const d: number[] = [];
    for (let i = 0; i < n - 1; i++) {
      const dx = pts[i + 1].x - pts[i].x || 1;
      d.push((pts[i + 1].y - pts[i].y) / dx);
    }
    const m: number[] = new Array(n).fill(0);
    m[0] = d[0];
    m[n - 1] = d[n - 2];
    for (let i = 1; i < n - 1; i++) {
      m[i] = d[i - 1] * d[i] <= 0 ? 0 : (d[i - 1] + d[i]) / 2;
    }
    for (let i = 0; i < n - 1; i++) {
      if (d[i] === 0) {
        m[i] = 0;
        m[i + 1] = 0;
      } else {
        const a = m[i] / d[i];
        const b = m[i + 1] / d[i];
        const h = Math.hypot(a, b);
        if (h > 3) {
          const t = 3 / h;
          m[i] = t * a * d[i];
          m[i + 1] = t * b * d[i];
        }
      }
    }
    let path = `M${pts[0].x.toFixed(1)},${pts[0].y.toFixed(1)}`;
    for (let i = 0; i < n - 1; i++) {
      const dx = (pts[i + 1].x - pts[i].x) / 3;
      const c1x = pts[i].x + dx;
      const c1y = Math.min(PAD.top + plotH, Math.max(PAD.top, pts[i].y + m[i] * dx));
      const c2x = pts[i + 1].x - dx;
      const c2y = Math.min(PAD.top + plotH, Math.max(PAD.top, pts[i + 1].y - m[i + 1] * dx));
      path += ` C${c1x.toFixed(1)},${c1y.toFixed(1)} ${c2x.toFixed(1)},${c2y.toFixed(1)} ${pts[i + 1].x.toFixed(1)},${pts[i + 1].y.toFixed(1)}`;
    }
    return path;
  }

  function areaFromLine(line: string, pts: { x: number; y: number }[]): string {
    if (!line || pts.length === 0) return '';
    const base = PAD.top + plotH;
    const last = pts[pts.length - 1];
    const first = pts[0];
    return `${line} L${last.x.toFixed(1)},${base} L${first.x.toFixed(1)},${base} Z`;
  }

  let maxCalls = $derived(niceMax(Math.max(1, ...buckets.map((b) => b.ok + b.err)), 4));
  let maxMs = $derived(niceMax(Math.max(10, ...buckets.map((b) => b.avg_ms)), 100));
  let stepW = $derived(buckets.length > 0 ? plotW / buckets.length : 1);
  let barW = $derived(Math.min(18, Math.max(5, stepW * 0.56)));

  let points = $derived(
    buckets.map((b, i) => {
      const cx = PAD.left + (i + 0.5) * stepW;
      const totalY = PAD.top + plotH - ((b.ok + b.err) / maxCalls) * plotH;
      const okY = PAD.top + plotH - (b.ok / maxCalls) * plotH;
      const errY = PAD.top + plotH - (b.err / maxCalls) * plotH;
      const msY = PAD.top + plotH - (b.avg_ms / maxMs) * plotH;
      return {
        b,
        i,
        cx,
        hitX: PAD.left + i * stepW,
        barX: cx - barW / 2,
        okH: (b.ok / maxCalls) * plotH,
        errH: (b.err / maxCalls) * plotH,
        totalY,
        okY,
        errY,
        msY,
        isSel: selectedBucketTs === b.ts_ms,
        showLabel: i % 4 === 0 || i === buckets.length - 1,
      };
    }),
  );

  let okLine = $derived(smoothLine(points.map((p) => ({ x: p.cx, y: p.okY }))));
  let okArea = $derived(areaFromLine(okLine, points.map((p) => ({ x: p.cx, y: p.okY }))));
  let errLine = $derived(smoothLine(points.map((p) => ({ x: p.cx, y: p.errY }))));
  let errArea = $derived(areaFromLine(errLine, points.map((p) => ({ x: p.cx, y: p.errY }))));
  let msLine = $derived(smoothLine(points.map((p) => ({ x: p.cx, y: p.msY }))));

  let gridLines = $derived(
    [0, 0.25, 0.5, 0.75, 1].map((frac) => ({
      y: PAD.top + plotH * (1 - frac),
      callsLabel: Math.round(maxCalls * frac),
      msLabel: fmtMsAxis(maxMs * frac),
      major: frac === 0 || frac === 0.5 || frac === 1,
    })),
  );

  let activePt = $derived(hoverIdx !== null ? points[hoverIdx] ?? null : null);
  let activePctX = $derived(activePt ? (activePt.cx / W) * 100 : 0);

  function handlePointerMove(e: PointerEvent) {
    if (!chartEl || buckets.length === 0) return;
    const rect = chartEl.getBoundingClientRect();
    const relX = ((e.clientX - rect.left) / rect.width) * W - PAD.left;
    const idx = Math.max(0, Math.min(buckets.length - 1, Math.floor(relX / stepW)));
    hoverIdx = idx;
  }

  function handleChartClick() {
    if (hoverIdx === null) return;
    const b = buckets[hoverIdx];
    if (!b) return;
    onSelectBucket(selectedBucketTs === b.ts_ms ? null : b.ts_ms);
  }

  function handleKeyDown(e: KeyboardEvent) {
    if (buckets.length === 0) return;
    if (e.key === 'ArrowRight') {
      e.preventDefault();
      hoverIdx = hoverIdx === null ? 0 : Math.min(buckets.length - 1, hoverIdx + 1);
    } else if (e.key === 'ArrowLeft') {
      e.preventDefault();
      hoverIdx = hoverIdx === null ? buckets.length - 1 : Math.max(0, hoverIdx - 1);
    } else if (e.key === 'Enter' || e.key === ' ') {
      e.preventDefault();
      handleChartClick();
    } else if (e.key === 'Escape') {
      hoverIdx = null;
      onSelectBucket(null);
    }
  }
</script>

<div class="card stack" style="gap: 8px">
  <div class="between">
    <div class="row" style="gap: 10px">
      <div>
        <strong style="font-size: 14px">Traffic &amp; Error Timeline</strong>
        <span class="muted" style="font-size: 11.5px; margin-left: 8px">
          Hover untuk detail • Klik untuk filter log
        </span>
      </div>
    </div>
    <div class="row" style="gap: 8px">
      <div class="row legend" style="font-size: 11.5px; gap: 10px">
        <span class="leg"><i style="background: var(--ok)"></i>OK</span>
        <span class="leg"><i style="background: var(--err)"></i>Error</span>
        <span class="leg"><i style="background: var(--accent)"></i>Avg ms</span>
      </div>
      <div class="seg" role="tablist" aria-label="Mode grafik">
        <button type="button" class={mode === 'area' ? 'active' : ''} onclick={() => (mode = 'area')}>Spline</button>
        <button type="button" class={mode === 'bars' ? 'active' : ''} onclick={() => (mode = 'bars')}>Bars</button>
      </div>
      {#if selectedBucketTs !== null}
        <button class="btn btn-sm btn-primary" onclick={() => onSelectBucket(null)}>
          Slot: {fmtTime(selectedBucketTs).slice(0, 5)} ×
        </button>
      {/if}
    </div>
  </div>

  {#if buckets.length === 0}
    <div class="muted" style="padding: 44px 0; text-align: center">
      Belum ada data audit pada rentang waktu ini.
    </div>
  {:else}
    <div class="chart-box">
      <button
        type="button"
        class="chart-trigger"
        bind:this={chartEl}
        aria-label="Traffic and latency timeline"
        onpointermove={handlePointerMove}
        onpointerleave={() => (hoverIdx = null)}
        onclick={handleChartClick}
        onkeydown={handleKeyDown}
      >
      <svg
        viewBox={`0 0 ${W} ${H}`}
        class="svg-chart"
        aria-hidden="true"
      >
        <defs>
          <linearGradient id="grad-ok" x1="0" y1="0" x2="0" y2="1">
            <stop offset="0%" stop-color="#22c55e" stop-opacity="0.34" />
            <stop offset="100%" stop-color="#22c55e" stop-opacity="0.01" />
          </linearGradient>
          <linearGradient id="grad-err" x1="0" y1="0" x2="0" y2="1">
            <stop offset="0%" stop-color="#f43f5e" stop-opacity="0.38" />
            <stop offset="100%" stop-color="#f43f5e" stop-opacity="0.02" />
          </linearGradient>
          <linearGradient id="bar-ok" x1="0" y1="0" x2="0" y2="1">
            <stop offset="0%" stop-color="#34d399" />
            <stop offset="100%" stop-color="#16a34a" />
          </linearGradient>
          <linearGradient id="bar-err" x1="0" y1="0" x2="0" y2="1">
            <stop offset="0%" stop-color="#fb7185" />
            <stop offset="100%" stop-color="#e11d48" />
          </linearGradient>
        </defs>

        {#each gridLines as g}
          <line
            x1={PAD.left}
            x2={W - PAD.right}
            y1={g.y}
            y2={g.y}
            stroke={g.major ? 'rgba(148,163,184,0.16)' : 'rgba(148,163,184,0.07)'}
            stroke-dasharray={g.major ? '' : '3 4'}
          />
          {#if g.major}
            <text x={PAD.left - 8} y={g.y + 3.5} text-anchor="end" fill="#8b9ec0" font-size="10">
              {g.callsLabel}
            </text>
            <text x={W - PAD.right + 8} y={g.y + 3.5} text-anchor="start" fill="#38bdf8" font-size="10">
              {g.msLabel}
            </text>
          {/if}
        {/each}

        {#each points as pt}
          {#if pt.isSel}
            <rect
              x={pt.hitX}
              y={PAD.top}
              width={stepW}
              height={plotH}
              fill="rgba(56, 189, 248, 0.14)"
              rx="4"
            />
          {/if}
        {/each}

        {#if mode === 'area'}
          <path d={okArea} fill="url(#grad-ok)" />
          <path d={errArea} fill="url(#grad-err)" />
          <path d={okLine} fill="none" stroke="#22c55e" stroke-width="2.2" stroke-linecap="round" />
          <path d={errLine} fill="none" stroke="#f43f5e" stroke-width="2" stroke-linecap="round" />
        {:else}
          {#each points as pt}
            {#if pt.b.ok > 0}
              <rect x={pt.barX} y={PAD.top + plotH - pt.okH} width={barW} height={pt.okH} rx="3" fill="url(#bar-ok)" />
            {/if}
            {#if pt.b.err > 0}
              <rect x={pt.barX} y={PAD.top + plotH - pt.okH - pt.errH} width={barW} height={pt.errH} rx="3" fill="url(#bar-err)" />
            {/if}
          {/each}
        {/if}

        <path d={msLine} fill="none" stroke="#38bdf8" stroke-width="1.8" stroke-dasharray="4 3" stroke-linecap="round" />

        {#each points as pt}
          {#if pt.showLabel}
            <text x={pt.cx} y={H - 6} text-anchor="middle" fill="#8b9ec0" font-size="10">
              {fmtTime(pt.b.ts_ms).slice(0, 5)}
            </text>
          {/if}
        {/each}

        {#if activePt}
          <line
            x1={activePt.cx}
            x2={activePt.cx}
            y1={PAD.top}
            y2={PAD.top + plotH}
            stroke="rgba(226, 232, 240, 0.45)"
            stroke-dasharray="3 3"
          />
          <circle cx={activePt.cx} cy={activePt.okY} r="4.5" fill="#22c55e" stroke="#070b14" stroke-width="2" />
          {#if activePt.b.err > 0}
            <circle cx={activePt.cx} cy={activePt.errY} r="4.5" fill="#f43f5e" stroke="#070b14" stroke-width="2" />
          {/if}
          <circle cx={activePt.cx} cy={activePt.msY} r="3.8" fill="#38bdf8" stroke="#070b14" stroke-width="1.8" />
        {/if}
      </svg>
      </button>

      {#if activePt}
        <div
          class="floating-tip mono"
          style={activePctX > 62 ? `right: ${(100 - activePctX + 2).toFixed(1)}%` : `left: ${(activePctX + 2).toFixed(1)}%`}
        >
          <div class="tip-head">{fmtTime(activePt.b.ts_ms)}</div>
          <div class="tip-row"><i style="background: var(--ok)"></i>OK <strong>{activePt.b.ok}</strong></div>
          <div class="tip-row"><i style="background: var(--err)"></i>Error <strong>{activePt.b.err}</strong></div>
          <div class="tip-row"><i style="background: var(--accent)"></i>Latency <strong>{activePt.b.avg_ms} ms</strong></div>
        </div>
      {/if}
    </div>
  {/if}
</div>

<style>
  .chart-box { position: relative; user-select: none; }
  .chart-trigger { display: block; width: 100%; padding: 0; margin: 0; border: none; background: transparent; cursor: crosshair; }
  .svg-chart { width: 100%; height: auto; display: block; }
  .leg { display: inline-flex; align-items: center; gap: 5px; color: var(--muted); }
  .leg i { width: 8px; height: 8px; border-radius: 99px; display: inline-block; }
  .floating-tip {
    position: absolute;
    top: 10px;
    min-width: 138px;
    background: rgba(9, 14, 28, 0.92);
    backdrop-filter: blur(8px);
    border: 1px solid var(--border-strong);
    border-radius: 9px;
    padding: 8px 10px;
    font-size: 11.5px;
    box-shadow: 0 10px 26px rgba(0, 0, 0, 0.45);
    pointer-events: none;
    display: flex;
    flex-direction: column;
    gap: 3px;
  }
  .tip-head { color: var(--muted); font-size: 11px; margin-bottom: 2px; border-bottom: 1px solid var(--border); padding-bottom: 3px; }
  .tip-row { display: flex; align-items: center; gap: 6px; }
  .tip-row strong { margin-left: auto; }
  .tip-row i { width: 7px; height: 7px; border-radius: 99px; display: inline-block; }
  @media (max-width: 639px) {
    .legend { display: none; }
  }
</style>
