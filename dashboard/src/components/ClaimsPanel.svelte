<script lang="ts">
  import { api } from '../lib/api';
  import type { ClaimRecord } from '../lib/types';

  interface Props {
    project: string;
    isAdmin: boolean;
    onNotify: (msg: string) => void;
    onChanged: () => void;
  }
  let { project, isAdmin, onNotify, onChanged }: Props = $props();

  let claims = $state<ClaimRecord[]>([]);
  let loading = $state(false);
  let nowSec = $state(Math.floor(Date.now() / 1000));

  async function load() {
    loading = true;
    try {
      const res = await api.claims(project || undefined);
      claims = res.claims;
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
      nowSec = Math.floor(Date.now() / 1000);
    }, 1000);
    return () => clearInterval(id);
  });

  async function release(c: ClaimRecord) {
    if (!confirm(`Lepas paksa lock '${c.project}/${c.resource}' milik '${c.owner}'?`)) return;
    try {
      await api.releaseClaim(c.project, c.resource);
      onNotify(`Claim '${c.resource}' dilepas.`);
      await load();
      onChanged();
    } catch (err) {
      onNotify(err instanceof Error ? err.message : 'Gagal melepas claim');
    }
  }
  let rows = $derived(
    claims.map((c) => ({
      c,
      rem: Math.max(0, c.expires_at - nowSec),
    })),
  );
</script>

<div class="card stack" style="gap: 10px">
  <div class="between">
    <div class="row">
      <strong>Active Resource Claims / Locks</strong>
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
          <th>Owner</th>
          <th>Purpose</th>
          <th>Sisa TTL</th>
          {#if isAdmin}<th>Aksi</th>{/if}
        </tr>
      </thead>
      <tbody>
        {#if rows.length === 0}
          <tr>
            <td colspan={isAdmin ? 6 : 5} class="muted" style="text-align: center; padding: 18px">
              Tidak ada resource yang sedang di-lock.
            </td>
          </tr>
        {:else}
          {#each rows as { c, rem }}
            <tr>
              <td class="mono">{c.project}</td>
              <td class="mono"><strong>{c.resource}</strong></td>
              <td class="mono">{c.owner}</td>
              <td class="muted">{c.purpose || '—'}</td>
              <td class="mono">
                <span class={`badge ${rem < 30 ? 'badge-warn' : 'badge-ok'}`}>{rem}s</span>
              </td>
              {#if isAdmin}
                <td>
                  <button class="btn btn-danger btn-sm" onclick={() => release(c)}>
                    Force Release
                  </button>
                </td>
              {/if}
            </tr>
          {/each}
        {/if}
      </tbody>
    </table>
  </div>
</div>
