<script lang="ts">
  import type { CountMetric } from '../lib/types';

  interface Props {
    title: string;
    items: CountMetric[];
    selected: string;
    onSelect: (name: string) => void;
  }
  let { title, items, selected, onSelect }: Props = $props();

  let maxVal = $derived(Math.max(1, ...items.map((x) => x.total)));
  let sumTotal = $derived(Math.max(1, items.reduce((acc, x) => acc + x.total, 0)));
  let rows = $derived(
    items.slice(0, 6).map((item) => ({
      item,
      okPct: (item.ok / maxVal) * 100,
      errPct: (item.err / maxVal) * 100,
      sharePct: Math.round((item.total / sumTotal) * 100),
    })),
  );
</script>

<div class="card stack" style="gap: 9px">
  <div class="between">
    <div class="row" style="gap: 7px">
      <span class="dot-flow"></span>
      <strong style="font-size: 13.5px; letter-spacing: -0.01em">{title}</strong>
    </div>
    {#if selected}
      <button class="btn btn-sm btn-primary" onclick={() => onSelect('')}>{selected} ×</button>
    {/if}
  </div>

  {#if items.length === 0}
    <div class="muted" style="padding: 14px 0; text-align: center">Tidak ada data.</div>
  {:else}
    <div class="stack" style="gap: 6px">
      {#each rows as { item, okPct, errPct, sharePct }}
        <button
          type="button"
          class={['item-btn', selected === item.name && 'active']}
          onclick={() => onSelect(selected === item.name || item.name === '(global)' ? '' : item.name)}
        >
          <div class="between" style="font-size: 12px">
            <span class="mono">{item.name}</span>
            <span class="mono muted" style="font-size: 11px">
              {item.ok} ok / {item.err} err • <strong style="color: #7dd3fc">{sharePct}%</strong>
            </span>
          </div>
          <div class="bar-bg">
            <div class="seg-ok" style={`width: ${okPct}%`}></div>
            <div class="seg-err" style={`width: ${errPct}%`}></div>
          </div>
        </button>
      {/each}
    </div>
  {/if}
</div>

<style>
  .dot-flow {
    width: 7px;
    height: 7px;
    border-radius: 99px;
    background: #34d399;
    box-shadow: 0 0 8px rgba(52, 211, 153, 0.75);
  }
  .item-btn {
    width: 100%;
    text-align: left;
    background: rgba(6, 11, 24, 0.56);
    border: 1px solid rgba(148, 163, 184, 0.08);
    border-radius: 10px;
    padding: 7px 9px;
    cursor: pointer;
    display: flex;
    flex-direction: column;
    gap: 5px;
    transition: background 0.2s, border-color 0.2s, box-shadow 0.2s;
  }
  .item-btn:hover, .item-btn.active {
    background: rgba(34, 211, 238, 0.08);
    border-color: rgba(56, 189, 248, 0.35);
    box-shadow: 0 0 16px rgba(34, 211, 238, 0.1);
  }
  .bar-bg {
    height: 7px;
    border-radius: 99px;
    background: rgba(4, 7, 18, 0.9);
    display: flex;
    overflow: hidden;
  }
  .seg-ok {
    background: linear-gradient(90deg, #10b981, #22d3ee);
    box-shadow: 0 0 10px rgba(34, 211, 238, 0.35);
    transition: width 0.45s cubic-bezier(0.22, 1, 0.36, 1);
  }
  .seg-err {
    background: linear-gradient(90deg, #f43f5e, #fb7185);
    box-shadow: 0 0 10px rgba(251, 113, 133, 0.4);
    transition: width 0.45s cubic-bezier(0.22, 1, 0.36, 1);
  }
</style>
