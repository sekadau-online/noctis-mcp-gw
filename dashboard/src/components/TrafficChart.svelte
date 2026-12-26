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

  const W = 780;
  const H = 248;
  const PAD = { top: 20, right: 50, bottom: 28, left: 38 };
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

  /** Monotone cubic Hermite spline (Fritsch-Carlson) untuk kurva fluid halus tanpa overshoot. */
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
  let barW = $derived(Math.min(18, Math.max(5, stepW * 0.54)));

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
  let msArea = $derived(areaFromLine(msLine, points.map((p) => ({ x: p.cx, y: p.msY }))));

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

<div class="card traffic-card stack" style="gap: 10px">
  <div class="between">
    <div class="row" style="gap: 10px">
      <div class="title-wrap">
        <span class="pulse-orb"></span>
        <strong style="font-size: 14px; letter-spacing: -0.01em">Traffic &amp; Error Fluid Timeline</strong>
        <span class="muted hide-hint" style="font-size: 11.5px">
          Hover untuk telemetri • Klik untuk filter log
        </span>
      </div>
    </div>
    <div class="row" style="gap: 8px">
      <div class="row legend" style="font-size: 11.5px; gap: 11px">
        <span class="leg"><i style="background: #22d3ee; box-shadow: 0 0 8px #22d3ee"></i>OK Flow</span>
        <span class="leg"><i style="background: #fb7185; box-shadow: 0 0 8px #fb7185"></i>Error</span>
        <span class="leg"><i style="background: #818cf8; box-shadow: 0 0 8px #818cf8"></i>Avg ms</span>
      </div>
      <div class="seg" role="tablist" aria-label="Mode grafik">
        <button type="button" class={mode === 'area' ? 'active' : ''} onclick={() => (mode = 'area')}>Fluid</button>
        <button type="button" class={mode === 'bars' ? 'active' : ''} onclick={() => (mode = 'bars')}>Pillars</button>
      </div>
      {#if selectedBucketTs !== null}
        <button class="btn btn-sm btn-primary" onclick={() => onSelectBucket(null)}>
          Slot: {fmtTime(selectedBucketTs).slice(0, 5)} ×
        </button>
      {/if}
    </div>
  </div>

  {#if buckets.length === 0}
    <div class="muted" style="padding: 48px 0; text-align: center">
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
        <svg viewBox={`0 0 ${W} ${H}`} class="svg-chart" aria-hidden="true">
          <defs>
            <linearGradient id="stroke-ok-fluid" x1="0" y1="0" x2="1" y2="0">
              <stop offset="0%" stop-color="#22d3ee" />
              <stop offset="50%" stop-color="#34d399" />
              <stop offset="100%" stop-color="#38bdf8" />
            </linearGradient>
            <linearGradient id="stroke-err-fluid" x1="0" y1="0" x2="1" y2="0">
              <stop offset="0%" stop-color="#fb7185" />
              <stop offset="100%" stop-color="#f43f5e" />
            </linearGradient>
            <linearGradient id="stroke-ms-fluid" x1="0" y1="0" x2="1" y2="0">
              <stop offset="0%" stop-color="#818cf8" />
              <stop offset="50%" stop-color="#38bdf8" />
              <stop offset="100%" stop-color="#c084fc" />
            </linearGradient>
            <linearGradient id="grad-ok" x1="0" y1="0" x2="0" y2="1">
              <stop offset="0%" stop-color="#22d3ee" stop-opacity="0.34" />
              <stop offset="45%" stop-color="#34d399" stop-opacity="0.14" />
              <stop offset="100%" stop-color="#34d399" stop-opacity="0" />
            </linearGradient>
            <linearGradient id="grad-err" x1="0" y1="0" x2="0" y2="1">
              <stop offset="0%" stop-color="#fb7185" stop-opacity="0.38" />
              <stop offset="65%" stop-color="#f43f5e" stop-opacity="0.08" />
              <stop offset="100%" stop-color="#f43f5e" stop-opacity="0" />
            </linearGradient>
            <linearGradient id="grad-ms" x1="0" y1="0" x2="0" y2="1">
              <stop offset="0%" stop-color="#818cf8" stop-opacity="0.16" />
              <stop offset="100%" stop-color="#818cf8" stop-opacity="0" />
            </linearGradient>
            <linearGradient id="bar-ok" x1="0" y1="0" x2="0" y2="1">
              <stop offset="0%" stop-color="#22d3ee" />
              <stop offset="100%" stop-color="#10b981" stop-opacity="0.72" />
            </linearGradient>
            <linearGradient id="bar-err" x1="0" y1="0" x2="0" y2="1">
              <stop offset="0%" stop-color="#fb7185" />
              <stop offset="100%" stop-color="#e11d48" stop-opacity="0.78" />
            </linearGradient>
            <linearGradient id="crosshair-beam" x1="0" y1="0" x2="0" y2="1">
              <stop offset="0%" stop-color="#38bdf8" stop-opacity="0" />
              <stop offset="25%" stop-color="#38bdf8" stop-opacity="0.65" />
              <stop offset="75%" stop-color="#818cf8" stop-opacity="0.55" />
              <stop offset="100%" stop-color="#818cf8" stop-opacity="0" />
            </linearGradient>
            <filter id="fluid-glow" x="-10%" y="-25%" width="120%" height="150%">
              <feGaussianBlur stdDeviation="3.2" result="blur" />
              <feMerge>
                <feMergeNode in="blur" />
                <feMergeNode in="SourceGraphic" />
              </feMerge>
            </filter>
          </defs>

          {#each gridLines as g}
            <line
              x1={PAD.left}
              x2={W - PAD.right}
              y1={g.y}
              y2={g.y}
              stroke={g.major ? 'rgba(148,163,184,0.13)' : 'rgba(148,163,184,0.05)'}
              stroke-dasharray={g.major ? '' : '2 5'}
            />
            {#if g.major}
              <text x={PAD.left - 8} y={g.y + 3.5} text-anchor="end" fill="#7c91ba" font-size="10">
                {g.callsLabel}
              </text>
              <text x={W - PAD.right + 8} y={g.y + 3.5} text-anchor="start" fill="#818cf8" font-size="10">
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
                fill="rgba(34, 211, 238, 0.12)"
                rx="6"
              />
            {/if}
          {/each}

          {#if mode === 'area'}
            <path class="fluid-path" d={msArea} fill="url(#grad-ms)" />
            <path class="fluid-path" d={okArea} fill="url(#grad-ok)" />
            <path class="fluid-path" d={errArea} fill="url(#grad-err)" />
            <path
              class="fluid-path"
              d={okLine}
              fill="none"
              stroke="url(#stroke-ok-fluid)"
              stroke-width="2.5"
              stroke-linecap="round"
              filter="url(#fluid-glow)"
            />
            <path
              class="fluid-path"
              d={errLine}
              fill="none"
              stroke="url(#stroke-err-fluid)"
              stroke-width="2.1"
              stroke-linecap="round"
              filter="url(#fluid-glow)"
            />
          {:else}
            {#each points as pt}
              {#if pt.b.ok > 0}
                <rect
                  class="pillar"
                  x={pt.barX}
                  y={PAD.top + plotH - pt.okH}
                  width={barW}
                  height={pt.okH}
                  rx="4"
                  fill="url(#bar-ok)"
                />
              {/if}
              {#if pt.b.err > 0}
                <rect
                  class="pillar"
                  x={pt.barX}
                  y={PAD.top + plotH - pt.okH - pt.errH}
                  width={barW}
                  height={pt.errH}
                  rx="4"
                  fill="url(#bar-err)"
                />
              {/if}
            {/each}
          {/if}

          <path
            class="fluid-path ms-stream"
            d={msLine}
            fill="none"
            stroke="url(#stroke-ms-fluid)"
            stroke-width="1.9"
            stroke-dasharray="6 5"
            stroke-linecap="round"
          />

          {#each points as pt}
            {#if pt.showLabel}
              <text x={pt.cx} y={H - 7} text-anchor="middle" fill="#7c91ba" font-size="10">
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
              stroke="url(#crosshair-beam)"
              stroke-width="1.5"
            />
            <circle cx={activePt.cx} cy={activePt.okY} r="9" fill="rgba(34, 211, 238, 0.18)" />
            <circle cx={activePt.cx} cy={activePt.okY} r="4.5" fill="#22d3ee" stroke="#040712" stroke-width="2" />
            {#if activePt.b.err > 0}
              <circle cx={activePt.cx} cy={activePt.errY} r="8.5" fill="rgba(251, 113, 133, 0.2)" />
              <circle cx={activePt.cx} cy={activePt.errY} r="4.2" fill="#fb7185" stroke="#040712" stroke-width="2" />
            {/if}
            <circle cx={activePt.cx} cy={activePt.msY} r="7.5" fill="rgba(129, 140, 248, 0.2)" />
            <circle cx={activePt.cx} cy={activePt.msY} r="3.6" fill="#818cf8" stroke="#040712" stroke-width="1.8" />
          {/if}
        </svg>
      </button>

      {#if activePt}
        <div
          class="floating-tip mono"
          style={activePctX > 62 ? `right: ${(100 - activePctX + 2).toFixed(1)}%` : `left: ${(activePctX + 2).toFixed(1)}%`}
        >
          <div class="tip-head">{fmtTime(activePt.b.ts_ms)}</div>
          <div class="tip-row"><i style="background: #22d3ee"></i>OK <strong>{activePt.b.ok}</strong></div>
          <div class="tip-row"><i style="background: #fb7185"></i>Error <strong>{activePt.b.err}</strong></div>
          <div class="tip-row"><i style="background: #818cf8"></i>Latency <strong>{activePt.b.avg_ms} ms</strong></div>
        </div>
      {/if}
    </div>
  {/if}
</div>

<style>
  .traffic-card {
    background:
      radial-gradient(ellipse 65% 55% at 15% 0%, rgba(34, 211, 238, 0.08), transparent 65%),
      radial-gradient(ellipse 50% 45% at 88% 100%, rgba(129, 140, 248, 0.08), transparent 65%),
      linear-gradient(155deg, rgba(17, 27, 50, 0.72) 0%, rgba(9, 15, 29, 0.88) 100%);
  }
  .title-wrap { display: flex; align-items: center; gap: 8px; flex-wrap: wrap; }
  .pulse-orb {
    width: 8px;
    height: 8px;
    border-radius: 99px;
    background: #22d3ee;
    box-shadow: 0 0 10px rgba(34, 211, 238, 0.8);
    animation: pulse-halo 2.4s ease-in-out infinite;
  }
  .chart-box { position: relative; user-select: none; }
  .chart-trigger { display: block; width: 100%; padding: 0; margin: 0; border: none; background: transparent; cursor: crosshair; }
  .svg-chart { width: 100%; height: auto; display: block; overflow: visible; }
  .fluid-path { transition: d 0.45s cubic-bezier(0.22, 1, 0.36, 1); }
  .ms-stream { animation: fluid-dash 18s linear infinite; }
  .pillar { transition: height 0.35s cubic-bezier(0.22, 1, 0.36, 1), y 0.35s cubic-bezier(0.22, 1, 0.36, 1); }
  .leg { display: inline-flex; align-items: center; gap: 6px; color: var(--muted); }
  .leg i { width: 8px; height: 8px; border-radius: 99px; display: inline-block; }
  .floating-tip {
    position: absolute;
    top: 10px;
    min-width: 146px;
    background: rgba(6, 11, 24, 0.88);
    backdrop-filter: blur(14px);
    border: 1px solid rgba(56, 189, 248, 0.32);
    border-radius: 12px;
    padding: 9px 11px;
    font-size: 11.5px;
    box-shadow: 0 14px 32px rgba(0, 0, 0, 0.52), 0 0 22px rgba(34, 211, 238, 0.14);
    pointer-events: none;
    display: flex;
    flex-direction: column;
    gap: 4px;
  }
  .tip-head { color: #7dd3fc; font-size: 11px; margin-bottom: 2px; border-bottom: 1px solid var(--border); padding-bottom: 4px; }
  .tip-row { display: flex; align-items: center; gap: 6px; }
  .tip-row strong { margin-left: auto; }
  .tip-row i { width: 7px; height: 7px; border-radius: 99px; display: inline-block; }
  @keyframes fluid-dash {
    from { stroke-dashoffset: 110; }
    to { stroke-dashoffset: 0; }
  }
  @media (max-width: 639px) {
    .legend, .hide-hint { display: none; }
  }
</style>
