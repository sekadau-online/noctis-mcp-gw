<script lang="ts">
  import { api } from '../lib/api';
  import type { ClaimRecord } from '../lib/types';
  import Pagination from './Pagination.svelte';

  interface Props {
    project: string;
    isAdmin: boolean;
    onNotify: (msg: string) => void;
    onChanged: () => void;
  }
  let { project, isAdmin, onNotify, onChanged }: Props = $props();

  let claims = $state<ClaimRecord[]>([]);
  let loading = $state(false);
  let loadedAtMs = $state(Date.now());
  let tickMs = $state(Date.now());
  let page = $state(1);
  let pageSize = $state(10);

  async function load() {
    loading = true;
    try {
      const res = await api.claims(project || undefined);
      claims = res.claims;
      page = 1;
      loadedAtMs = Date.now();
      tickMs = loadedAtMs;
    } catch (err) {
      onNotify(err instanceof Error ? err.message : 'Gagal memuat claims');
    } finally {
      loading = false;
    }
  }

  $effect(() => {
    void project;
    load();
  });

  $effect(() => {
    const id = setInterval(() => {
      tickMs = Date.now();
    }, 1000);
    return () => clearInterval(id);
  });

  async function drain(c: ClaimRecord) {
    const reason = prompt(`Alasan drain lock '${c.project}/${c.resource}' milik '${c.owner}'?`, 'operator drain');
    if (reason === null) return;
    try {
      await api.drainClaim(c.project, c.resource, reason.trim() || 'operator drain', 30);
      onNotify(`Claim '${c.resource}' ditandai draining.`);
      await load();
      onChanged();
    } catch (err) {
      onNotify(err instanceof Error ? err.message : 'Gagal drain claim');
    }
  }

  async function release(c: ClaimRecord) {
    const reason = prompt(`Putus paksa (break-lease) '${c.project}/${c.resource}' milik '${c.owner}'? Masukkan alasan:`, 'zombie lease override');
    if (reason === null) return;
    try {
      await api.releaseClaim(c.project, c.resource, reason.trim() || 'admin break-lease');
      onNotify(`Claim '${c.resource}' diputus (epoch naik).`);
      await load();
      onChanged();
    } catch (err) {
      onNotify(err instanceof Error ? err.message : 'Gagal melepas claim');
    }
  }

  // Hitung sisa waktu & umur heartbeat relatif terhadap respons server (kebal clock skew browser).
  let rows = $derived(
    claims.map((c) => {
      const elapsed = Math.max(0, Math.floor((tickMs - loadedAtMs) / 1000));
      const baseHbAge = Math.max(0, (c.server_now || c.acquired_at) - (c.last_heartbeat_at || c.acquired_at));
      return {
        c,
        rem: Math.max(0, c.remaining_secs - elapsed),
        capRem: Math.max(0, (c.hard_cap_remaining_secs ?? c.remaining_secs) - elapsed),
        hbAge: baseHbAge + elapsed,
      };
    }),
  );

  let totalPages = $derived(Math.max(1, Math.ceil(rows.length / pageSize)));
  let currentPage = $derived(Math.min(page, totalPages));
  let pagedRows = $derived(rows.slice((currentPage - 1) * pageSize, currentPage * pageSize));
</script>

<div class="card stack" style="gap: 10px">
  <div class="between">
    <div class="row">
      <strong>Active Resource Claims / Leases</strong>
      <span class="badge badge-accent">{claims.length} aktif</span>
    </div>
    <button class="btn btn-sm" onclick={load} disabled={loading}>Refresh</button>
  </div>

  <div class="table-wrap">
    <table>
      <thead>
        <tr>
          <th>Project</th>
          <th>Resource</th>
          <th>Owner / Epoch</th>
          <th>State / Progres</th>
          <th>Sisa TTL / Cap</th>
          {#if isAdmin}<th>Aksi</th>{/if}
        </tr>
      </thead>
      <tbody>
        {#if pagedRows.length === 0}
          <tr>
            <td colspan={isAdmin ? 6 : 5} class="muted" style="text-align: center; padding: 18px">
              Tidak ada resource yang sedang di-lock.
            </td>
          </tr>
        {:else}
          {#each pagedRows as { c, rem, capRem, hbAge }}
            <tr>
              <td class="mono">{c.project}</td>
              <td class="mono">
                <strong>{c.resource}</strong>
                {#if c.purpose}<div class="muted" style="font-size: 11px">{c.purpose}</div>{/if}
              </td>
              <td class="mono">
                {c.owner}
                <span class="badge badge-accent">ep#{c.lease_epoch}</span>
              </td>
              <td class="mono">
                <span class={`badge ${c.state === 'draining' ? 'badge-warn' : 'badge-ok'}`}>{c.state}</span>
                <span class="muted" style="font-size: 11px">step {c.progress_step}</span>
                <div class={hbAge > 60 ? 'badge badge-warn' : 'muted'} style="font-size: 11px; margin-top: 2px">
                  hb {hbAge}s lalu{c.drain_reason ? ` · ${c.drain_reason}` : ''}
                </div>
              </td>
              <td class="mono">
                <span class={`badge ${rem < 30 ? 'badge-warn' : 'badge-ok'}`}>{rem}s</span>
                <span class="muted" style="font-size: 11px">/ cap {capRem}s</span>
              </td>
              {#if isAdmin}
                <td class="row" style="gap: 6px">
                  {#if c.state !== 'draining'}
                    <button class="btn btn-sm" onclick={() => drain(c)}>Drain</button>
                  {/if}
                  <button class="btn btn-danger btn-sm" onclick={() => release(c)}>Break</button>
                </td>
              {/if}
            </tr>
          {/each}
        {/if}
      </tbody>
    </table>
  </div>

  <Pagination
    total={rows.length}
    page={currentPage}
    {pageSize}
    pageSizes={[5, 10, 20]}
    onPageChange={(p) => (page = p)}
    onPageSizeChange={(sz) => {
      pageSize = sz;
      page = 1;
    }}
  />
</div>
