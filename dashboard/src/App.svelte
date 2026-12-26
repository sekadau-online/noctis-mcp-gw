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
  let streamMode = $state<'sse' | 'poll' | 'paused'>('sse');
  let toast = $state('');
  let selectedBucketTs = $state<number | null>(null);

  let filter = $state<OverviewFilter>({
    range_mins: 1440,
    project: '',
    agent: '',
    tool: '',
    status: '',
  });

  const ranges = [
    { label: '15m', mins: 15 },
    { label: '1j', mins: 60 },
    { label: '24j', mins: 1440 },
    { label: 'All', mins: 0 },
  ];

  let isAdmin = $derived(me?.caller.role === 'admin');

  function sparkPath(values: number[], w = 88, h = 24): string {
    if (values.length < 2) return '';
    const max = Math.max(1, ...values);
    const step = w / (values.length - 1);
    const pts = values.map((v, i) => ({ x: i * step, y: h - 3 - (v / max) * (h - 6) }));
    let d = `M${pts[0].x.toFixed(1)},${pts[0].y.toFixed(1)}`;
    for (let i = 0; i < pts.length - 1; i++) {
      const mx = ((pts[i].x + pts[i + 1].x) / 2).toFixed(1);
      d += ` Q${pts[i].x.toFixed(1)},${pts[i].y.toFixed(1)} ${mx},${((pts[i].y + pts[i + 1].y) / 2).toFixed(1)}`;
    }
    const last = pts[pts.length - 1];
    d += ` T${last.x.toFixed(1)},${last.y.toFixed(1)}`;
    return d;
  }

  let callsSpark = $derived(sparkPath((overview?.buckets ?? []).map((b) => b.ok + b.err)));
  let msSpark = $derived(sparkPath((overview?.buckets ?? []).map((b) => b.avg_ms)));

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
    if (paused) {
      streamMode = 'paused';
      return;
    }
    const url = api.streamUrl({
      range_mins: filter.range_mins,
      project: filter.project,
      agent: filter.agent,
      tool: filter.tool,
      status: filter.status,
    });
    selectedBucketTs = null;

    let pollId: ReturnType<typeof setInterval> | null = null;
    const startPollFallback = () => {
      if (pollId) return;
      streamMode = 'poll';
      pollId = setInterval(() => {
        fetchOverview();
      }, 4000);
    };

    if (typeof EventSource === 'undefined') {
      fetchOverview();
      startPollFallback();
      return () => {
        if (pollId) clearInterval(pollId);
      };
    }

    const es = new EventSource(url, { withCredentials: true });
    es.addEventListener('overview', (ev) => {
      try {
        overview = JSON.parse((ev as MessageEvent).data) as OverviewPayload;
        streamMode = 'sse';
        if (pollId) {
          clearInterval(pollId);
          pollId = null;
        }
      } catch {
        // abaikan frame rusak
      }
    });
    es.onerror = () => {
      startPollFallback();
    };
    return () => {
      es.close();
      if (pollId) clearInterval(pollId);
    };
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
    <header class="topbar card">
      <div class="topbar-main">
        <div class="row" style="gap: 8px">
          <div class="brand-mark">N</div>
          <strong style="font-size: 15px; letter-spacing: -0.01em">{me.gateway}</strong>
          <span class="badge badge-accent mono">v{me.version}</span>
          <span class={`badge hide-sm ${overview?.browser_running ? 'badge-ok' : ''}`}>
            Chromium: {overview?.browser_running ? 'ON' : 'IDLE'}
            ({overview?.available_page_slots ?? 0}/{overview?.max_concurrent_pages ?? 0})
          </span>
        </div>

        <nav class="nav-strip" aria-label="Navigasi utama">
          <button class={['btn btn-sm btn-ghost', tab === 'overview' && 'active']} onclick={() => (tab = 'overview')}>
            Overview
          </button>
          <button class={['btn btn-sm btn-ghost', tab === 'audit' && 'active']} onclick={() => (tab = 'audit')}>
            Audit ({filteredRecent.length})
          </button>
          <button class={['btn btn-sm btn-ghost', tab === 'memory' && 'active']} onclick={() => (tab = 'memory')}>
            Claims &amp; Memori
          </button>
          <button class={['btn btn-sm btn-ghost', tab === 'outputs' && 'active']} onclick={() => (tab = 'outputs')}>
            QA Outputs
          </button>
          <button class={['btn btn-sm btn-ghost', tab === 'system' && 'active']} onclick={() => (tab = 'system')}>
            System &amp; Update
          </button>
        </nav>

        <div class="row" style="gap: 6px; margin-left: auto">
          <span
            class={`badge hide-sm ${streamMode === 'sse' ? 'badge-ok' : streamMode === 'paused' ? 'badge-warn' : 'badge-accent'}`}
            title="Mode pembaruan real-time"
          >
            {streamMode === 'sse' ? 'SSE LIVE' : streamMode === 'paused' ? 'PAUSED' : 'POLL'}
          </span>
          <span class="muted mono hide-md" style="font-size: 11.5px">
            {overview ? fmtTime(overview.generated_at_ms) : '—'}
          </span>
          <span class={`badge ${isAdmin ? 'badge-warn' : 'badge-ok'}`}>
            {me.caller.agent_id}
          </span>
          <a class="btn btn-sm hide-sm" href="/metrics" target="_blank" rel="noopener">/metrics</a>
          <button class="btn btn-sm" onclick={logout}>Logout</button>
        </div>
      </div>

      <div class="filter-bar">
        <div class="seg" role="group" aria-label="Rentang waktu">
          {#each ranges as r}
            <button
              type="button"
              class={filter.range_mins === r.mins ? 'active' : ''}
              onclick={() => (filter.range_mins = r.mins)}
            >
              {r.label}
            </button>
          {/each}
        </div>

        <div class="filter-selects">
          <select class="select" aria-label="Filter project" bind:value={filter.project}>
            <option value="">Semua project</option>
            {#each overview?.filter_projects ?? [] as p}
              <option value={p}>{p}</option>
            {/each}
          </select>
          <select class="select" aria-label="Filter agent" bind:value={filter.agent}>
            <option value="">Semua agent</option>
            {#each overview?.filter_agents ?? [] as a}
              <option value={a}>{a}</option>
            {/each}
          </select>
          <select class="select" aria-label="Filter status" bind:value={filter.status}>
            <option value="">Semua status</option>
            <option value="ok">OK saja</option>
            <option value="err">Error saja</option>
          </select>
          <button class="btn btn-sm" onclick={fetchOverview}>Refresh</button>
        </div>
      </div>
    </header>

    {#if overview}
      <section class="grid-kpi">
        <div class="card kpi-card kpi-cyan">
          <div class="between" style="gap: 6px">
            <div class="kpi-lbl-row"><i class="kpi-dot" style="background: #22d3ee; box-shadow: 0 0 8px #22d3ee"></i><span class="muted kpi-lbl">Total Panggilan</span></div>
            {#if callsSpark}
              <svg class="kpi-spark" viewBox="0 0 88 24" aria-hidden="true">
                <path d={callsSpark} fill="none" stroke="#22d3ee" stroke-width="1.8" stroke-linecap="round" />
              </svg>
            {/if}
          </div>
          <div class="kpi mono">{overview.total_calls}</div>
          <div class="muted kpi-sub">{overview.ok_calls} ok • {overview.err_calls} err</div>
        </div>
        <div class={`card kpi-card ${overview.error_rate_pct > 10 ? 'kpi-err' : 'kpi-ok'}`}>
          <div class="kpi-lbl-row">
            <i class="kpi-dot" style={`background: ${overview.error_rate_pct > 10 ? '#fb7185' : '#34d399'}; box-shadow: 0 0 8px ${overview.error_rate_pct > 10 ? '#fb7185' : '#34d399'}`}></i>
            <span class="muted kpi-lbl">Error Rate</span>
          </div>
          <div class="kpi mono" style={`color: ${overview.error_rate_pct > 10 ? 'var(--err)' : 'var(--ok)'}`}>
            {overview.error_rate_pct}%
          </div>
          <div class="muted kpi-sub">pada filter aktif</div>
        </div>
        <div class="card kpi-card kpi-indigo">
          <div class="between" style="gap: 6px">
            <div class="kpi-lbl-row"><i class="kpi-dot" style="background: #818cf8; box-shadow: 0 0 8px #818cf8"></i><span class="muted kpi-lbl">Latensi Avg / P95</span></div>
            {#if msSpark}
              <svg class="kpi-spark" viewBox="0 0 88 24" aria-hidden="true">
                <path d={msSpark} fill="none" stroke="#818cf8" stroke-width="1.8" stroke-linecap="round" />
              </svg>
            {/if}
          </div>
          <div class="kpi mono">{overview.avg_ms}<span class="kpi-unit muted">/{overview.p95_ms}ms</span></div>
          <div class="muted kpi-sub">eksekusi tool</div>
        </div>
        <div class="card kpi-card kpi-purple">
          <div class="kpi-lbl-row"><i class="kpi-dot" style="background: #a78bfa; box-shadow: 0 0 8px #a78bfa"></i><span class="muted kpi-lbl">Est. Token Payload</span></div>
          <div class="kpi mono" style="color: var(--purple)">~{overview.est_tokens}</div>
          <div class="muted kpi-sub">{fmtBytes(overview.total_response_bytes)} • {overview.truncated_calls} dipangkas</div>
        </div>
        <div class="card kpi-card kpi-cyan">
          <div class="kpi-lbl-row"><i class="kpi-dot" style="background: #38bdf8; box-shadow: 0 0 8px #38bdf8"></i><span class="muted kpi-lbl">Active Claims</span></div>
          <div class="kpi mono" style="color: var(--accent)">{overview.active_claims}</div>
          <div class="muted kpi-sub">resource ter-lock</div>
        </div>
        <div class="card kpi-card kpi-ok">
          <div class="kpi-lbl-row"><i class="kpi-dot" style="background: #34d399; box-shadow: 0 0 8px #34d399"></i><span class="muted kpi-lbl">Memori SQLite</span></div>
          <div class="kpi mono">{overview.active_memories}</div>
          <div class="muted kpi-sub">{overview.archived_memories} arsip</div>
        </div>
      </section>
    {/if}

    {#if tab === 'overview' && overview}
      <div class="overview-split">
        <div class="analytics-col stack">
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
        </div>

        <aside class="feed-col">
          <AuditTable
            events={filteredRecent}
            {paused}
            compact={true}
            onTogglePause={() => (paused = !paused)}
          />
        </aside>
      </div>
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
    max-width: 1760px;
    margin: 0 auto;
    padding: 12px 16px 24px;
  }
  .topbar {
    padding: 11px 16px;
    display: flex;
    flex-direction: column;
    gap: 9px;
    background: linear-gradient(135deg, rgba(14, 24, 46, 0.78), rgba(7, 13, 27, 0.88));
  }
  .topbar-main {
    display: flex;
    align-items: center;
    gap: 12px;
    flex-wrap: wrap;
  }
  .brand-mark {
    width: 28px;
    height: 28px;
    border-radius: 9px;
    background: linear-gradient(135deg, #22d3ee 0%, #0284c7 55%, #6366f1 100%);
    color: #fff;
    font-weight: 800;
    font-size: 13px;
    display: grid;
    place-items: center;
    flex-shrink: 0;
    box-shadow: 0 0 18px rgba(34, 211, 238, 0.36);
  }
  .nav-strip {
    display: flex;
    align-items: center;
    gap: 4px;
    overflow-x: auto;
    max-width: 100%;
    padding-bottom: 1px;
  }
  .filter-bar {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 8px;
    flex-wrap: wrap;
    padding-top: 9px;
    border-top: 1px solid rgba(148, 163, 184, 0.1);
  }
  .filter-selects {
    display: flex;
    align-items: center;
    gap: 6px;
    flex-wrap: wrap;
  }
  .filter-selects .select { font-size: 12px; padding: 5px 8px; }

  .kpi-card {
    padding: 12px 14px;
    overflow: hidden;
  }
  .kpi-cyan { background: radial-gradient(circle at 92% 10%, rgba(34, 211, 238, 0.12), transparent 58%), linear-gradient(155deg, rgba(17, 27, 50, 0.68), rgba(9, 15, 29, 0.86)); }
  .kpi-ok { background: radial-gradient(circle at 92% 10%, rgba(52, 211, 153, 0.12), transparent 58%), linear-gradient(155deg, rgba(17, 27, 50, 0.68), rgba(9, 15, 29, 0.86)); }
  .kpi-err { background: radial-gradient(circle at 92% 10%, rgba(251, 113, 133, 0.14), transparent 58%), linear-gradient(155deg, rgba(17, 27, 50, 0.68), rgba(9, 15, 29, 0.86)); }
  .kpi-indigo { background: radial-gradient(circle at 92% 10%, rgba(129, 140, 248, 0.13), transparent 58%), linear-gradient(155deg, rgba(17, 27, 50, 0.68), rgba(9, 15, 29, 0.86)); }
  .kpi-purple { background: radial-gradient(circle at 92% 10%, rgba(167, 139, 250, 0.13), transparent 58%), linear-gradient(155deg, rgba(17, 27, 50, 0.68), rgba(9, 15, 29, 0.86)); }
  .kpi-lbl-row { display: inline-flex; align-items: center; gap: 6px; min-width: 0; }
  .kpi-dot { width: 6px; height: 6px; border-radius: 99px; flex-shrink: 0; display: inline-block; }
  .kpi-lbl { font-size: 10.5px; text-transform: uppercase; letter-spacing: 0.06em; white-space: nowrap; overflow: hidden; text-overflow: ellipsis; }
  .kpi-spark { width: 64px; height: 18px; flex-shrink: 0; opacity: 0.88; }
  .kpi { font-size: 23px; font-weight: 700; line-height: 1.2; margin-top: 5px; letter-spacing: -0.02em; }
  .kpi-unit { font-size: 12.5px; font-weight: 500; margin-left: 2px; }
  .kpi-sub { font-size: 11px; margin-top: 3px; white-space: nowrap; overflow: hidden; text-overflow: ellipsis; }

  .overview-split {
    display: grid;
    grid-template-columns: minmax(0, 1.55fr) minmax(350px, 0.92fr);
    gap: 12px;
    align-items: start;
  }
  .analytics-col, .feed-col { min-width: 0; }

  @media (min-width: 1520px) {
    .overview-split { grid-template-columns: minmax(0, 1.65fr) minmax(420px, 0.95fr); }
  }
  @media (max-width: 1179px) {
    .overview-split { grid-template-columns: 1fr; }
    .hide-md { display: none; }
  }
  @media (max-width: 639px) {
    .shell { padding: 8px 10px 20px; }
    .hide-sm { display: none; }
    .filter-selects { width: 100%; display: grid; grid-template-columns: 1fr 1fr; }
    .kpi { font-size: 19px; }
  }
</style>
