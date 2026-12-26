<script lang="ts">
  import { api, generateRandomToken } from '../lib/api';
  import type { AdminSetupStatus, MonitorRole } from '../lib/types';

  interface Props {
    isAdmin: boolean;
    onNotify: (msg: string) => void;
    onChanged: () => void;
  }
  let { isAdmin, onNotify, onChanged }: Props = $props();

  let status = $state<AdminSetupStatus | null>(null);
  let loading = $state(false);
  let busy = $state(false);
  let agyAgent = $state('agy-main');
  let customMcpPath = $state('');
  let svcBind = $state('127.0.0.1:8788');

  let webhookUrl = $state('');
  let errThreshold = $state(5);

  let newId = $state('');
  let newRole = $state<MonitorRole>('read');
  let newProjects = $state('*');
  let newToken = $state(generateRandomToken('noctis-ro-'));

  let mcpId = $state('');
  let mcpRole = $state<'read' | 'write'>('write');
  let mcpProjects = $state('*');
  let mcpToken = $state(generateRandomToken('noctis-mcp-'));

  let lastCreatedToken = $state('');

  async function load() {
    if (!isAdmin) return;
    loading = true;
    try {
      const s = await api.setupStatus();
      status = s;
      webhookUrl = s.alert_webhook_url ?? '';
      errThreshold = s.alert_error_threshold;
    } catch (err) {
      onNotify(err instanceof Error ? err.message : 'Gagal memuat status setup');
    } finally {
      loading = false;
    }
  }

  $effect(() => {
    if (isAdmin) load();
  });

  async function triggerInit() {
    busy = true;
    try {
      const res = await api.setupInit(false);
      onNotify(res.created_policy ? `Policy dibuat di ${res.policy_path}` : `Folder data siap (${res.data_dir}).`);
      await load();
      onChanged();
    } catch (err) {
      onNotify(err instanceof Error ? err.message : 'Init gagal');
    } finally {
      busy = false;
    }
  }

  async function triggerRegisterAgy() {
    busy = true;
    try {
      const res = await api.setupRegisterAgy(agyAgent.trim() || 'agy-main', customMcpPath.trim() || undefined);
      onNotify(`Terdaftar ke ${res.mcp_config_path} (agent: ${res.agent_id})`);
      await load();
    } catch (err) {
      onNotify(err instanceof Error ? err.message : 'Registrasi Antigravity gagal');
    } finally {
      busy = false;
    }
  }

  async function toggleUpdate() {
    if (!status) return;
    busy = true;
    try {
      const next = !status.update_enabled;
      await api.toggleUpdateEnabled(next);
      onNotify(`Self-update UI ${next ? 'diaktifkan' : 'dinonaktifkan'}.`);
      await load();
      onChanged();
    } catch (err) {
      onNotify(err instanceof Error ? err.message : 'Gagal ubah update_enabled');
    } finally {
      busy = false;
    }
  }

  async function installSvc() {
    busy = true;
    try {
      const res = await api.installService(svcBind.trim() || '127.0.0.1:8788');
      onNotify(res.message);
      await load();
    } catch (err) {
      onNotify(err instanceof Error ? err.message : 'Gagal pasang service OS');
    } finally {
      busy = false;
    }
  }

  async function uninstallSvc() {
    if (!confirm('Hapus background service monitor dari OS?')) return;
    busy = true;
    try {
      await api.uninstallService();
      onNotify('Background service monitor dihapus.');
      await load();
    } catch (err) {
      onNotify(err instanceof Error ? err.message : 'Gagal hapus service OS');
    } finally {
      busy = false;
    }
  }

  async function saveAlerts(e: SubmitEvent) {
    e.preventDefault();
    busy = true;
    try {
      await api.saveAlertConfig(webhookUrl.trim() || null, errThreshold);
      onNotify('Konfigurasi webhook alert disimpan.');
      await load();
    } catch (err) {
      onNotify(err instanceof Error ? err.message : 'Gagal simpan webhook alert');
    } finally {
      busy = false;
    }
  }

  async function sendTestAlert() {
    busy = true;
    try {
      const res = await api.testAlert();
      onNotify(res.message);
    } catch (err) {
      onNotify(err instanceof Error ? err.message : 'Tes webhook gagal');
    } finally {
      busy = false;
    }
  }

  async function addMonitor(e: SubmitEvent) {
    e.preventDefault();
    if (!newId.trim() || newToken.trim().length < 16) {
      onNotify('Token monitor minimal 16 karakter.');
      return;
    }
    busy = true;
    try {
      const projs = newProjects.split(',').map((s) => s.trim()).filter(Boolean);
      await api.addMonitorToken({ agent_id: newId.trim(), token: newToken.trim(), role: newRole, allowed_projects: projs.length ? projs : ['*'] });
      lastCreatedToken = `[Monitor ${newRole}] ${newId.trim()}: ${newToken.trim()}`;
      onNotify(`Token monitor '${newId.trim()}' disimpan & langsung aktif.`);
      newId = '';
      newToken = generateRandomToken(newRole === 'admin' ? 'noctis-mon-' : 'noctis-ro-');
      await load();
    } catch (err) {
      onNotify(err instanceof Error ? err.message : 'Gagal menambah token monitor');
    } finally {
      busy = false;
    }
  }

  async function delMonitor(agentId: string) {
    if (!confirm(`Hapus token monitor '${agentId}'?`)) return;
    busy = true;
    try {
      await api.deleteMonitorToken(agentId);
      onNotify(`Token monitor '${agentId}' dihapus.`);
      await load();
    } catch (err) {
      onNotify(err instanceof Error ? err.message : 'Gagal menghapus token monitor');
    } finally {
      busy = false;
    }
  }

  async function addMcp(e: SubmitEvent) {
    e.preventDefault();
    if (!mcpId.trim() || mcpToken.trim().length < 16) {
      onNotify('Token MCP minimal 16 karakter.');
      return;
    }
    busy = true;
    try {
      const projs = mcpProjects.split(',').map((s) => s.trim()).filter(Boolean);
      await api.addMcpToken({ agent_id: mcpId.trim(), token: mcpToken.trim(), role: mcpRole, allowed_projects: projs.length ? projs : ['*'] });
      lastCreatedToken = `[MCP ${mcpRole}] ${mcpId.trim()}: ${mcpToken.trim()}`;
      onNotify(`Token MCP '${mcpId.trim()}' disimpan (berlaku pada mode --http).`);
      mcpId = '';
      mcpToken = generateRandomToken('noctis-mcp-');
      await load();
    } catch (err) {
      onNotify(err instanceof Error ? err.message : 'Gagal menambah token MCP');
    } finally {
      busy = false;
    }
  }

  async function delMcp(agentId: string) {
    if (!confirm(`Hapus token MCP '${agentId}'?`)) return;
    busy = true;
    try {
      await api.deleteMcpToken(agentId);
      onNotify(`Token MCP '${agentId}' dihapus.`);
      await load();
    } catch (err) {
      onNotify(err instanceof Error ? err.message : 'Gagal menghapus token MCP');
    } finally {
      busy = false;
    }
  }
</script>

{#if isAdmin}
  <div class="stack">
    <div class="card stack" style="gap: 14px">
      <div class="between">
        <div>
          <strong>Instalasi, Service OS, Integrasi Antigravity &amp; Alerting</strong>
          <div class="muted" style="font-size: 12px">
            Kelola instalasi lokal, auto-start service OS, webhook alert, dan token monitor/MCP tanpa edit JSON.
          </div>
        </div>
        <button class="btn btn-sm" onclick={load} disabled={loading}>Refresh</button>
      </div>

      {#if status}
        <div class="status-grid">
          <div class="st-item">
            <span class="muted">Policy JSON</span>
            <div class="row">
              <span class={`badge ${status.policy_exists ? 'badge-ok' : 'badge-warn'}`}>{status.policy_exists ? 'Aktif' : 'Belum ada'}</span>
              <span class="mono muted" style="font-size: 11px">{status.policy_path}</span>
            </div>
          </div>
          <div class="st-item">
            <span class="muted">Antigravity MCP Config</span>
            <div class="row">
              <span class={`badge ${status.mcp_registered ? 'badge-ok' : 'badge-warn'}`}>{status.mcp_registered ? 'Terdaftar' : 'Belum'}</span>
              <span class="mono muted" style="font-size: 11px">{status.mcp_config_path || '—'}</span>
            </div>
          </div>
          <div class="st-item">
            <span class="muted">Background Service ({status.service.platform})</span>
            <div class="row">
              <span class={`badge ${status.service.installed ? 'badge-ok' : ''}`}>{status.service.installed ? 'Terpasang' : 'Manual'}</span>
              <span class="mono muted" style="font-size: 11px">{status.service.service_path || '—'}</span>
            </div>
          </div>
          <div class="st-item">
            <span class="muted">Self-Update &amp; Ed25519</span>
            <div class="row">
              <span class={`badge ${status.update_enabled ? 'badge-ok' : 'badge-err'}`}>{status.update_enabled ? 'Aktif' : 'Nonaktif'}</span>
              <span class={`badge ${status.update_public_key_configured ? 'badge-accent' : ''}`}>
                {status.update_public_key_configured ? 'Ed25519 ON' : 'SHA-256 only'}
              </span>
              <button class="btn btn-sm" onclick={toggleUpdate} disabled={busy}>Toggle</button>
            </div>
          </div>
        </div>

        <div class="action-box stack" style="gap: 10px">
          <strong style="font-size: 13px">Aksi Instalasi 1-Klik</strong>
          <div class="row">
            <input class="input mono" style="width: 140px" placeholder="agent_id" bind:value={agyAgent} />
            <input class="input mono" style="flex: 1; min-width: 200px" placeholder="Path mcp_config.json (kosong = default)" bind:value={customMcpPath} />
            <button class="btn btn-primary btn-sm" onclick={triggerRegisterAgy} disabled={busy}>Daftarkan ke Antigravity</button>
            <button class="btn btn-sm" onclick={triggerInit} disabled={busy}>Init Folder Data</button>
          </div>
          {#if status.service.supported}
            <div class="row">
              <span class="muted" style="font-size: 12px">Auto-start Service:</span>
              <input class="input mono" style="width: 170px" bind:value={svcBind} />
              <button class="btn btn-sm" onclick={installSvc} disabled={busy}>Pasang Background Service</button>
              {#if status.service.installed}
                <button class="btn btn-danger btn-sm" onclick={uninstallSvc} disabled={busy}>Hapus Service</button>
              {/if}
            </div>
          {/if}
        </div>

        <form class="action-box stack" style="gap: 8px" onsubmit={saveAlerts}>
          <strong style="font-size: 13px">Webhook Alert (Discord / Slack / Generic HTTPS)</strong>
          <div class="row">
            <input
              class="input mono"
              style="flex: 1; min-width: 240px"
              placeholder="https://discord.com/api/webhooks/... (kosongkan untuk nonaktif)"
              bind:value={webhookUrl}
            />
            <span class="muted" style="font-size: 12px">Ambang error:</span>
            <input class="input mono" style="width: 72px" type="number" min="1" max="500" bind:value={errThreshold} />
            <button class="btn btn-primary btn-sm" type="submit" disabled={busy}>Simpan Alert</button>
            <button class="btn btn-sm" type="button" onclick={sendTestAlert} disabled={busy || !status.alert_webhook_url}>Kirim Tes</button>
          </div>
        </form>

        {#if lastCreatedToken}
          <div class="badge badge-ok mono" style="border-radius: 7px; padding: 8px 10px">
            Salin sekarang (tidak ditampilkan lagi): {lastCreatedToken}
          </div>
        {/if}

        <div class="grid-2">
          <div class="stack" style="gap: 8px">
            <strong style="font-size: 13px">Akun Monitor Dashboard ({status.monitor_tokens.length})</strong>
            <div class="table-wrap">
              <table>
                <thead><tr><th>Akun</th><th>Role</th><th>Projects</th><th>Aksi</th></tr></thead>
                <tbody>
                  {#each status.monitor_tokens as t}
                    <tr>
                      <td class="mono"><strong>{t.agent_id}</strong></td>
                      <td><span class={`badge ${t.role === 'admin' ? 'badge-warn' : 'badge-ok'}`}>{t.role}</span></td>
                      <td class="mono muted">{t.allowed_projects.length ? t.allowed_projects.join(', ') : '*'}</td>
                      <td><button class="btn btn-danger btn-sm" onclick={() => delMonitor(t.agent_id)} disabled={busy}>Hapus</button></td>
                    </tr>
                  {/each}
                </tbody>
              </table>
            </div>
            <form class="row" onsubmit={addMonitor}>
              <input class="input mono" style="width: 120px" placeholder="nama" bind:value={newId} required />
              <select class="select" bind:value={newRole}><option value="read">read</option><option value="admin">admin</option></select>
              <input class="input mono" style="width: 100px" placeholder="*" bind:value={newProjects} />
              <input class="input mono" style="flex: 1; min-width: 150px" bind:value={newToken} required />
              <button type="submit" class="btn btn-primary btn-sm" disabled={busy}>+ Monitor</button>
            </form>
          </div>

          <div class="stack" style="gap: 8px">
            <strong style="font-size: 13px">Token Agen MCP HTTP ({status.auth_tokens.length})</strong>
            <div class="table-wrap">
              <table>
                <thead><tr><th>Agent</th><th>Role</th><th>Projects</th><th>Aksi</th></tr></thead>
                <tbody>
                  {#if status.auth_tokens.length === 0}
                    <tr><td colspan="4" class="muted" style="text-align: center">Belum ada token MCP HTTP.</td></tr>
                  {:else}
                    {#each status.auth_tokens as t}
                      <tr>
                        <td class="mono"><strong>{t.agent_id}</strong></td>
                        <td><span class={`badge ${t.role === 'write' ? 'badge-accent' : 'badge-ok'}`}>{t.role}</span></td>
                        <td class="mono muted">{t.allowed_projects.length ? t.allowed_projects.join(', ') : '*'}</td>
                        <td><button class="btn btn-danger btn-sm" onclick={() => delMcp(t.agent_id)} disabled={busy}>Hapus</button></td>
                      </tr>
                    {/each}
                  {/if}
                </tbody>
              </table>
            </div>
            <form class="row" onsubmit={addMcp}>
              <input class="input mono" style="width: 120px" placeholder="agent-id" bind:value={mcpId} required />
              <select class="select" bind:value={mcpRole}><option value="write">write</option><option value="read">read</option></select>
              <input class="input mono" style="width: 100px" placeholder="*" bind:value={mcpProjects} />
              <input class="input mono" style="flex: 1; min-width: 150px" bind:value={mcpToken} required />
              <button type="submit" class="btn btn-primary btn-sm" disabled={busy}>+ MCP</button>
            </form>
          </div>
        </div>
      {/if}
    </div>
  </div>
{/if}

<style>
  .status-grid { display: grid; grid-template-columns: repeat(auto-fit, minmax(220px, 1fr)); gap: 10px; }
  .st-item, .action-box { background: rgba(6, 11, 24, 0.58); border: 1px solid rgba(148, 163, 184, 0.11); border-radius: 12px; padding: 11px 13px; font-size: 12px; }
  .st-item { display: flex; flex-direction: column; gap: 6px; }
</style>
