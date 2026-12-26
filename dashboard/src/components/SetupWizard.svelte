<script lang="ts">
  import { api, generateRandomToken } from '../lib/api';
  import type { SetupPublicInfo } from '../lib/types';

  interface Props {
    info: SetupPublicInfo;
    onDone: () => void;
  }
  let { info, onDone }: Props = $props();

  let setupCode = $state('');
  let adminId = $state('ops-admin');
  let adminToken = $state(generateRandomToken());
  let showToken = $state(true);
  let copied = $state(false);
  let initData = $state(true);
  let registerAgy = $state(true);
  let agyAgentId = $state('agy-main');
  let updateEnabled = $state(true);
  let submitting = $state(false);
  let error = $state('');

  function regenToken() {
    adminToken = generateRandomToken();
    copied = false;
  }

  async function copyToken() {
    try {
      await navigator.clipboard.writeText(adminToken);
      copied = true;
      setTimeout(() => (copied = false), 2500);
    } catch {
      copied = false;
    }
  }

  async function submit(e: SubmitEvent) {
    e.preventDefault();
    if (info.requires_code && !setupCode.trim()) {
      error = 'Masukkan Kode Setup 1x pakai dari terminal.';
      return;
    }
    if (adminToken.trim().length < 16) {
      error = 'Token admin minimal 16 karakter (disarankan klik Generate Acak 256-bit).';
      return;
    }
    submitting = true;
    error = '';
    try {
      await api.completeSetup({
        setup_code: info.requires_code ? setupCode.trim() : undefined,
        admin_id: adminId.trim() || 'ops-admin',
        admin_token: adminToken.trim(),
        init_data: initData,
        register_agy: registerAgy,
        agy_agent_id: agyAgentId.trim() || 'agy-main',
        update_enabled: updateEnabled,
      });
      onDone();
    } catch (err) {
      error = err instanceof Error ? err.message : 'Instalasi gagal';
    } finally {
      submitting = false;
    }
  }
</script>

<div class="wizard-wrap">
  <form class="card wizard-card stack" onsubmit={submit}>
    <div class="stack" style="gap: 6px">
      <div class="row">
        <span class="badge badge-accent">First-Run Setup Wizard</span>
        {#if info.requires_code}
          <span class="badge badge-warn">Verifikasi Kode Setup (Aman)</span>
        {:else}
          <span class="badge badge-ok">Quick-Setup Lokal (127.0.0.1)</span>
        {/if}
      </div>
      <h1 style="margin: 4px 0 0; font-size: 21px">Instalasi Awal Noctis MCP Gateway</h1>
      <p class="muted" style="margin: 0">
        Siapkan folder data privat, akun admin dashboard, dan integrasi Antigravity dalam 1 langkah tanpa mengedit JSON manual.
      </p>
    </div>

    <div class="env-box stack" style="gap: 6px">
      <div class="between" style="font-size: 12px">
        <span class="muted">Lokasi Policy</span>
        <span class="mono">{info.policy_path || '—'}</span>
      </div>
      <div class="between" style="font-size: 12px">
        <span class="muted">Antigravity MCP Config</span>
        <span class="mono">{info.default_mcp_config || '—'}</span>
      </div>
      <div class="between" style="font-size: 12px">
        <span class="muted">Chromium (Visual QA)</span>
        <span class={`badge ${info.chromium_detected ? 'badge-ok' : 'badge-warn'}`}>
          {info.chromium_detected ? `Terdeteksi (${info.chromium_bin})` : 'Belum terdeteksi'}
        </span>
      </div>
    </div>

    {#if info.requires_code}
      <label class="stack" style="gap: 5px">
        <span style="font-size: 13px"><strong>1. Kode Setup 1x Pakai</strong> <span class="muted">(lihat output terminal)</span></span>
        <input
          class="input mono"
          placeholder="SETUP-XXXX-XXXX"
          bind:value={setupCode}
          disabled={submitting}
          required
        />
      </label>
    {/if}

    <div class="stack" style="gap: 8px">
      <strong style="font-size: 13px">{info.requires_code ? '2.' : '1.'} Buat Akun &amp; Token Admin Dashboard</strong>
      <div class="row">
        <input
          class="input mono"
          style="width: 170px"
          placeholder="Nama admin"
          bind:value={adminId}
          disabled={submitting}
        />
        <input
          class="input mono"
          style="flex: 1; min-width: 210px"
          type={showToken ? 'text' : 'password'}
          bind:value={adminToken}
          disabled={submitting}
          required
        />
      </div>
      <div class="row">
        <button type="button" class="btn btn-sm" onclick={regenToken}>Generate Acak</button>
        <button type="button" class="btn btn-sm" onclick={copyToken}>
          {copied ? 'Tersalin!' : 'Salin Token'}
        </button>
        <button type="button" class="btn btn-sm" onclick={() => (showToken = !showToken)}>
          {showToken ? 'Sembunyikan' : 'Tampilkan'}
        </button>
        <span class="muted" style="font-size: 11px">Simpan token ini — server hanya menyimpan hash SHA-256.</span>
      </div>
    </div>

    <div class="stack" style="gap: 8px">
      <strong style="font-size: 13px">{info.requires_code ? '3.' : '2.'} Opsi Instalasi Otomatis</strong>
      <label class="chk">
        <input type="checkbox" bind:checked={initData} disabled={submitting} />
        <span>Buat folder data privat (<code class="mono">chmod 700</code>) &amp; <code class="mono">policy.json</code> (<code class="mono">chmod 600</code>)</span>
      </label>
      <label class="chk">
        <input type="checkbox" bind:checked={registerAgy} disabled={submitting} />
        <span>Daftarkan otomatis ke Antigravity (<code class="mono">mcp_config.json</code>) tanpa menghapus server lain</span>
      </label>
      {#if registerAgy}
        <div class="row" style="padding-left: 24px">
          <span class="muted" style="font-size: 12px">Nama Agent Stdio:</span>
          <input class="input mono" style="width: 180px" bind:value={agyAgentId} disabled={submitting} />
        </div>
      {/if}
      <label class="chk">
        <input type="checkbox" bind:checked={updateEnabled} disabled={submitting} />
        <span>Aktifkan fitur Safe Self-Update binary dari UI (SHA-256 + Ed25519)</span>
      </label>
    </div>

    {#if error}
      <div class="badge badge-err" style="border-radius: 7px; padding: 8px 10px">{error}</div>
    {/if}

    <button class="btn btn-primary" type="submit" disabled={submitting} style="justify-content: center; padding: 10px">
      {submitting ? 'Memasang & Mengaktifkan...' : 'Pasang & Masuk Dashboard'}
    </button>
  </form>
</div>

<style>
  .wizard-wrap {
    min-height: 100vh;
    display: flex;
    align-items: center;
    justify-content: center;
    padding: 20px;
  }
  .wizard-card {
    width: 100%;
    max-width: 600px;
    padding: 24px;
  }
  .env-box {
    background: #0d1426;
    border: 1px solid var(--border);
    border-radius: 8px;
    padding: 10px 12px;
  }
  .chk {
    display: flex;
    align-items: center;
    gap: 8px;
    cursor: pointer;
    font-size: 13px;
  }
</style>
