<script lang="ts">
  interface Props {
    total: number;
    page: number;
    pageSize: number;
    pageSizes?: number[];
    compact?: boolean;
    onPageChange: (page: number) => void;
    onPageSizeChange?: (size: number) => void;
  }

  let {
    total,
    page,
    pageSize,
    pageSizes = [10, 20, 50],
    compact = false,
    onPageChange,
    onPageSizeChange,
  }: Props = $props();

  let totalPages = $derived(Math.max(1, Math.ceil(total / pageSize)));
  let safePage = $derived(Math.min(Math.max(1, page), totalPages));
  let startItem = $derived(total === 0 ? 0 : (safePage - 1) * pageSize + 1);
  let endItem = $derived(Math.min(total, safePage * pageSize));

  let pageTokens = $derived.by(() => {
    const tokens: (number | 'ellipsis')[] = [];
    if (totalPages <= (compact ? 5 : 7)) {
      for (let i = 1; i <= totalPages; i++) tokens.push(i);
      return tokens;
    }
    tokens.push(1);
    const wing = compact ? 0 : 1;
    const left = Math.max(2, safePage - wing);
    const right = Math.min(totalPages - 1, safePage + wing);
    if (left > 2) tokens.push('ellipsis');
    for (let i = left; i <= right; i++) tokens.push(i);
    if (right < totalPages - 1) tokens.push('ellipsis');
    tokens.push(totalPages);
    return tokens;
  });

  function go(next: number) {
    const clamped = Math.min(Math.max(1, next), totalPages);
    if (clamped !== safePage) onPageChange(clamped);
  }
</script>

{#if total > 0}
  <nav class={['pager', compact && 'pager-compact']} aria-label="Pagination">
    <div class="pager-info mono muted">
      <span>{startItem}–{endItem}</span>
      <span class="sep">/</span>
      <span>{total}</span>
      {#if !compact && onPageSizeChange && pageSizes.length > 1}
        <select
          class="select pager-size"
          aria-label="Jumlah item per halaman"
          value={pageSize}
          onchange={(e) => onPageSizeChange(Number((e.currentTarget as HTMLSelectElement).value))}
        >
          {#each pageSizes as sz}
            <option value={sz}>{sz} / hal</option>
          {/each}
        </select>
      {/if}
    </div>

    <div class="pager-controls">
      <button
        type="button"
        class="pg-btn"
        aria-label="Halaman sebelumnya"
        disabled={safePage <= 1}
        onclick={() => go(safePage - 1)}
      >
        ‹
      </button>

      {#each pageTokens as tok}
        {#if tok === 'ellipsis'}
          <span class="pg-dots muted">…</span>
        {:else}
          <button
            type="button"
            class={['pg-btn num', tok === safePage && 'active']}
            aria-current={tok === safePage ? 'page' : undefined}
            onclick={() => go(tok)}
          >
            {tok}
          </button>
        {/if}
      {/each}

      <button
        type="button"
        class="pg-btn"
        aria-label="Halaman berikutnya"
        disabled={safePage >= totalPages}
        onclick={() => go(safePage + 1)}
      >
        ›
      </button>
    </div>
  </nav>
{/if}

<style>
  .pager {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 8px;
    flex-wrap: wrap;
    padding-top: 10px;
    border-top: 1px solid rgba(148, 163, 184, 0.09);
    flex-shrink: 0;
  }
  .pager-compact {
    padding-top: 8px;
    gap: 6px;
  }
  .pager-info {
    display: inline-flex;
    align-items: center;
    gap: 5px;
    font-size: 11.5px;
  }
  .sep { opacity: 0.45; }
  .pager-size {
    margin-left: 6px;
    padding: 3px 7px;
    font-size: 11.5px;
    border-radius: 8px;
  }
  .pager-controls {
    display: inline-flex;
    align-items: center;
    gap: 4px;
  }
  .pg-btn {
    min-width: 28px;
    height: 28px;
    padding: 0 7px;
    border-radius: 8px;
    border: 1px solid rgba(148, 163, 184, 0.13);
    background: rgba(8, 14, 28, 0.72);
    color: var(--muted);
    font-size: 12px;
    font-weight: 500;
    display: inline-flex;
    align-items: center;
    justify-content: center;
    cursor: pointer;
    transition: border-color 0.18s, background 0.18s, color 0.18s, box-shadow 0.18s;
  }
  .pager-compact .pg-btn {
    min-width: 25px;
    height: 25px;
    padding: 0 6px;
    font-size: 11.5px;
  }
  .pg-btn:hover:not(:disabled) {
    color: var(--text);
    border-color: rgba(56, 189, 248, 0.42);
    background: rgba(34, 211, 238, 0.1);
  }
  .pg-btn.active {
    color: #fff;
    font-weight: 600;
    border-color: rgba(56, 189, 248, 0.55);
    background: linear-gradient(135deg, rgba(34, 211, 238, 0.28), rgba(99, 102, 241, 0.3));
    box-shadow: 0 0 14px rgba(34, 211, 238, 0.22);
  }
  .pg-btn:disabled {
    opacity: 0.35;
    cursor: not-allowed;
  }
  .pg-dots {
    padding: 0 3px;
    font-size: 12px;
    user-select: none;
  }
</style>
