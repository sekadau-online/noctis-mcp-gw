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
  let rows = $derived(
    items.slice(0, 6).map((item) => ({
      item,
      okPct: (item.ok / maxVal) * 100,
      errPct: (item.err / maxVal) * 100,
    })),
  );
</script>

<div class="card stack" style="gap: 8px">
  <div class="between">
    <strong style="font-size: 13.5px">{title}</strong>
    {#if selected}
      <button class="btn btn-sm btn-primary" onclick={() => onSelect('')}>{selected} ×</button>
    {/if}
  </div>

  {#if items.length === 0}
    <div class="muted" style="padding: 14px 0; text-align: center">Tidak ada data.</div>
  {:else}
    <div class="stack" style="gap: 5px">
      {#each rows as { item, okPct, errPct }}
        <button
          type="button"
          class={['item-btn', selected === item.name && 'active']}
          onclick={() => onSelect(selected === item.name || item.name === '(global)' ? '' : item.name)}
        >
          <div class="between" style="font-size: 12px">
            <span class="mono">{item.name}</span>
            <span class="mono muted" style="font-size: 11px">{item.ok} ok / {item.err} err</span>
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
  .item-btn {
    width: 100%;
    text-align: left;
    background: rgba(8, 13, 26, 0.45);
    border: 1px solid transparent;
    border-radius: 7px;
    padding: 5px 8px;
    cursor: pointer;
    display: flex;
    flex-direction: column;
    gap: 4px;
    transition: background 0.14s, border-color 0.14s;
  }
  .item-btn:hover, .item-btn.active {
    background: rgba(56, 189, 248, 0.09);
    border-color: rgba(56, 189, 248, 0.45);
  }
  .bar-bg { height: 6px; border-radius: 99px; background: #080d1a; display: flex; overflow: hidden; }
  .seg-ok { background: linear-gradient(90deg, #16a34a, #34d399); transition: width 0.25s; }
  .seg-err { background: linear-gradient(90deg, #e11d48, #fb7185); transition: width 0.25s; }
</style>
