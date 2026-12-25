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
    items.slice(0, 8).map((item) => ({
      item,
      okPct: (item.ok / maxVal) * 100,
      errPct: (item.err / maxVal) * 100,
    })),
  );
</script>

<div class="card stack" style="gap: 10px">
  <div class="between">
    <strong>{title}</strong>
    {#if selected}
      <button class="btn btn-sm" onclick={() => onSelect('')}>Reset: {selected}</button>
    {/if}
  </div>

  {#if items.length === 0}
    <div class="muted" style="padding: 18px 0; text-align: center">Tidak ada data.</div>
  {:else}
    <div class="stack" style="gap: 7px">
      {#each rows as { item, okPct, errPct }}
        <button
          type="button"
          class={['item-btn', selected === item.name && 'active']}
          onclick={() => onSelect(selected === item.name || item.name === '(global)' ? '' : item.name)}
        >
          <div class="between" style="font-size: 12px">
            <span class="mono">{item.name}</span>
            <span class="mono muted">{item.ok} ok / {item.err} err</span>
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
    background: transparent;
    border: 1px solid transparent;
    border-radius: 7px;
    padding: 5px 8px;
    cursor: pointer;
    display: flex;
    flex-direction: column;
    gap: 5px;
  }
  .item-btn:hover, .item-btn.active {
    background: rgba(56, 189, 248, 0.08);
    border-color: rgba(56, 189, 248, 0.45);
  }
  .bar-bg {
    height: 7px;
    border-radius: 99px;
    background: #0d1426;
    display: flex;
    overflow: hidden;
  }
  .seg-ok { background: var(--ok); }
  .seg-err { background: var(--err); }
</style>
