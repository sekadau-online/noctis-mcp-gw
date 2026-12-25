<script lang="ts">
  import AuditTable from './components/AuditTable.svelte';
  import BreakdownChart from './components/BreakdownChart.svelte';
  import ClaimsPanel from './components/ClaimsPanel.svelte';
  import LatencyChart from './components/LatencyChart.svelte';
  import LoginGate from './components/LoginGate.svelte';
  import MemoryPanel from './components/MemoryPanel.svelte';
  import OutputsPanel from './components/OutputsPanel.svelte';
  import SetupAdminPanel from './components/SetupAdminPanel.svelte';
  import SetupWizard from './components/SetupWizard.svelte';
  import TrafficChart from './components/TrafficChart.svelte';
  import UpdatePanel from './components/UpdatePanel.svelte';
  import { api, fmtBytes, fmtTime } from './lib/api';
  import type { MeResponse, OverviewFilter, OverviewPayload, SetupPublicInfo } from './lib/types';

  type Tab = 'overview' | 'audit' | 'memory' | 'outputs' | 'system';

  let me = $state<MeResponse | null>(null);
  let setupInfo = $state<SetupPublicInfo | null>(null);
  let booting = $state(true);
  let tab = $state<Tab>('overview');
  let overview = $state<OverviewPayload | null>(null);
  let paused = $state(false);
  let toast = $state('');
  let selectedBucketTs = $state<number | null>(null);

  let filter = $state<OverviewFilter>({
    range_mins: 1440,
    project: '',
    agent: '',
    tool: '',
    status: '',
  });

  let isAdmin = $derived(me?.caller.role === 'admin');

  let filteredRecent = $derived.by(() => {
    const rows = overview?.recent ?? [];
    if (selectedBucketTs === null || !overview || overview.buckets.length === 0) return rows;
    const idx = overview.buckets.findIndex((b) => b.ts_ms === selectedBucketTs);
    if (idx < 0) return rows;
    const start = overview.buckets[idx].ts_ms;
    const next = overview.buckets[idx + 1]?.ts_ms ?? overview.generated_at_ms + 1;
    return rows.filter((e) => e.ts_ms >= start && e.ts_ms < next);
  });

  function notify(msg: string) {
    toast = msg;
    setTimeout(() => {
      if (toast === msg) toast = '';
    }, 4000);
  }

  async function checkAuth() {
    booting = true;
    try {
      const s = await api.setupInfo();
      setupInfo = s;
      if (s.setup_required) {
        me = null;
        return;
      }
      me = await api.me();
      await fetchOverview();
    } catch {
      me = null;
    } finally {
      booting = false;
    }
  }

  async function fetchOverview() {
    if (!me) return;
    try {
      overview = await api.overview(filter);
    } catch (err) {
      if ((err as { status?: number })?.status === 401) {
        me = null;
      }
    }
  }

  async function logout() {
    await api.logout().catch(() => {});
    me = null;
    overview = null;
  }

  $effect(() => {
    checkAuth();
  });

  $effect(() => {
    if (!me) return;
    void filter.range_mins;
    void filter.project;
    void filter.agent;
    void filter.tool;
    void filter.status;
    selectedBucketTs = null;
    fetchOverview();
  });

  $effect(() => {
    if (!me || paused) return;
    const id = setInterval(() => {
      fetchOverview();
    }, 4000);
    return () => clearInterval(id);
  });
</script>

{#if booting}
  <div style="min-height: 100vh; display: grid; place-items: center" class="muted">
    Memuat sesi monitor...
  </div>
{:else if setupInfo?.setup_required}
  <SetupWizard info={setupInfo} onDone={checkAuth} />
{:else if !me}
  <LoginGate onSuccess={checkAuth} />
{:else}
  <div class="shell stack">
    <header class="card between">
      <div class="row">
        <strong style="font-size: 16px">{me.gateway}</strong>
        <span class="badge badge-accent mono">v{me.version}</span>
        <span class={`badge ${overview?.browser_running ? 'badge-ok' : ''}`}>
          Chromium: {overview?.browser_running ? 'ON' : 'IDLE'}
          ({overview?.available_page_slots ?? 0}/{overview?.max_concurrent_pages ?? 0} slot)
        </span>
      </div>

      <div class="row">
        <span class="muted mono" style="font-size: 12px">
          Update: {overview ? fmtTime(overview.generated_at_ms) : '—'}
        </span>
        <span class={`badge ${isAdmin ? 'badge-warn' : 'badge-ok'}`}>
          {me.caller.agent_id} ({me.caller.role})
        </span>
        <a class="btn btn-sm" href="/metrics" target="_blank" rel="noopener" style="text-decoration: none">
          /metrics
        </a>
        <button class="btn btn-sm" onclick={logout}>Logout</button>
      </div>
    </header>

    <section class="card between">
      <nav class="row">
        <button class={`btn btn-sm ${tab === 'overview' ? 'btn-primary' : ''}`} onclick={() => (tab = 'overview')}>
          Overview &amp; Grafik
        </button>
        <button class={`btn btn-sm ${tab === 'audit' ? 'btn-primary' : ''}`} onclick={() => (tab = 'audit')}>
          Audit Live ({filteredRecent.length})
        </button>
        <button class={`btn btn-sm ${tab === 'memory' ? 'btn-primary' : ''}`} onclick={() => (tab = 'memory')}>
          Claims &amp; Memori
        </button>
        <button class={`btn btn-sm ${tab === 'outputs' ? 'btn-primary' : ''}`} onclick={() => (tab = 'outputs')}>
          QA Outputs
        </button>
        <button class={`btn btn-sm ${tab === 'system' ? 'btn-primary' : ''}`} onclick={() => (tab = 'system')}>
          System &amp; Update
        </button>
      </nav>

      <div class="row">
        <select class="select" bind:value={filter.range_mins}>
          <option value={15}>15 menit</option>
          <option value={60}>1 jam</option>
          <option value={1440}>24 jam</option>
          <option value={0}>Semua waktu</option>
        </select>
        <select class="select" bind:value={filter.project}>
          <option value="">Semua project</option>
          {#each overview?.filter_projects ?? [] as p}
            <option value={p}>{p}</option>
          {/each}
        </select>
        <select class="select" bind:value={filter.agent}>
          <option value="">Semua agent</option>
          {#each overview?.filter_agents ?? [] as a}
            <option value={a}>{a}</option>
          {/each}
        </select>
        <select class="select" bind:value={filter.status}>
          <option value="">Semua status</option>
          <option value="ok">OK saja</option>
          <option value="err">Error saja</option>
        </select>
        <button class="btn btn-sm" onclick={fetchOverview}>Refresh</button>
      </div>
    </section>

    {#if overview}
      <section class="grid-kpi">
        <div class="card">
          <div class="muted" style="font-size: 12px">Total Panggilan</div>
          <div class="kpi mono">{overview.total_calls}</div>
          <div class="muted" style="font-size: 11px">{overview.ok_calls} ok • {overview.err_calls} err</div>
        </div>
        <div class="card">
          <div class="muted" style="font-size: 12px">Error Rate</div>
          <div class="kpi mono" style={`color: ${overview.error_rate_pct > 10 ? 'var(--err)' : 'var(--ok)'}`}>
            {overview.error_rate_pct}%
          </div>
          <div class="muted" style="font-size: 11px">pada filter aktif</div>
        </div>
        <div class="card">
          <div class="muted" style="font-size: 12px">Latensi Avg / P95</div>
          <div class="kpi mono">{overview.avg_ms} <span style="font-size: 14px" class="muted">/ {overview.p95_ms} ms</span></div>
          <div class="muted" style="font-size: 11px">durasi eksekusi tool</div>
        </div>
        <div class="card">
          <div class="muted" style="font-size: 12px">Est. Token Payload</div>
          <div class="kpi mono" style="color: var(--purple)">~{overview.est_tokens}</div>
          <div class="muted" style="font-size: 11px">
            {fmtBytes(overview.total_response_bytes)} • {overview.truncated_calls} dipangkas
          </div>
        </div>
        <div class="card">
          <div class="muted" style="font-size: 12px">Active Claims</div>
          <div class="kpi mono" style="color: var(--accent)">{overview.active_claims}</div>
          <div class="muted" style="font-size: 11px">resource ter-lock</div>
        </div>
        <div class="card">
          <div class="muted" style="font-size: 12px">Memori SQLite</div>
          <div class="kpi mono">{overview.active_memories}</div>
          <div class="muted" style="font-size: 11px">{overview.archived_memories} arsip</div>
        </div>
      </section>
    {/if}

    {#if tab === 'overview' && overview}
      <TrafficChart
        buckets={overview.buckets}
        {selectedBucketTs}
        onSelectBucket={(ts) => (selectedBucketTs = ts)}
      />
      <div class="grid-2">
        <LatencyChart
          tools={overview.tools}
          selectedTool={filter.tool}
          onSelectTool={(t) => (filter.tool = t)}
        />
        <div class="stack">
          <BreakdownChart
            title="Aktivitas per Agent"
            items={overview.agents}
            selected={filter.agent}
            onSelect={(a) => (filter.agent = a)}
          />
          <BreakdownChart
            title="Aktivitas per Project"
            items={overview.projects}
            selected={filter.project}
            onSelect={(p) => (filter.project = p)}
          />
        </div>
      </div>
      <AuditTable
        events={filteredRecent.slice(0, 25)}
        {paused}
        onTogglePause={() => (paused = !paused)}
      />
    {:else if tab === 'audit'}
      <AuditTable events={filteredRecent} {paused} onTogglePause={() => (paused = !paused)} />
    {:else if tab === 'memory'}
      <ClaimsPanel project={filter.project} {isAdmin} onNotify={notify} onChanged={fetchOverview} />
      <MemoryPanel
        project={filter.project}
        projects={overview?.filter_projects ?? []}
        {isAdmin}
        onNotify={notify}
        onChanged={fetchOverview}
      />
    {:else if tab === 'outputs'}
      <OutputsPanel project={filter.project} onNotify={notify} />
    {:else if tab === 'system'}
      <SetupAdminPanel {isAdmin} onNotify={notify} onChanged={fetchOverview} />
      <UpdatePanel
        {isAdmin}
        browserRunning={overview?.browser_running ?? false}
        onNotify={notify}
        onChanged={fetchOverview}
      />
    {/if}
  </div>
{/if}

{#if toast}
  <div class="toast">{toast}</div>
{/if}

<style>
  .shell {
    max-width: 1320px;
    margin: 0 auto;
    padding: 16px;
  }
  .kpi {
    font-size: 24px;
    font-weight: 700;
    margin-top: 2px;
  }
</style>
