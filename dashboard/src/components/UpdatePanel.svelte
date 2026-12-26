<script lang="ts">
  import { api, fmtBytes } from '../lib/api';
  import type { UpdateApplyResult, UpdateCheckInfo } from '../lib/types';

  interface Props {
    isAdmin: boolean;
    browserRunning: boolean;
    onNotify: (msg: string) => void;
    onChanged: () => void;
  }
  let { isAdmin, browserRunning, onNotify, onChanged }: Props = $props();

  let info = $state<UpdateCheckInfo | null>(null);
  let applyRes = $state<UpdateApplyResult | null>(null);
  let checking = $state(false);
  let applying = $state(false);
  let restarting = $state(false);
  let error = $state('');

  async function check() {
    checking = true;
    error = '';
    try {
      info = await api.checkUpdate();
    } catch (err) {
      error = err instanceof Error ? err.message : 'Gagal cek update';
    } finally {
      checking = false;
    }
  }

  async function install() {
    if (!info) return;
    if (!confirm(`Pasang update ${info.latest_version}? Binary lama akan dicadangkan ke .prev.`)) return;
    applying = true;
    error = '';
    try {
      applyRes = await api.applyUpdate();
      onNotify(applyRes.message);
      await check();
    } catch (err) {
      error = err instanceof Error ? err.message : 'Gagal memasang update';
    } finally {
      applying = false;
    }
  }

  async function rollback() {
    if (!confirm('Kembalikan binary ke backup versi sebelumnya (.prev)?')) return;
    applying = true;
    error = '';
    try {
      const res = await api.rollbackUpdate();
      onNotify(res.message);
      await check();
    } catch (err) {
      error = err instanceof Error ? err.message : 'Rollback gagal';
    } finally {
      applying = false;
    }
  }

  async function restartNow() {
    if (!confirm('Restart proses daemon sekarang untuk mengaktifkan binary terbaru?')) return;
    restarting = true;
    try {
      await api.restartDaemon();
      onNotify('Daemon sedang restart, menyambung ulang otomatis...');
      for (let i = 0; i < 15; i++) {
        await new Promise((r) => setTimeout(r, 700));
        try {
          const res = await fetch('/health');
          if (res.ok) {
            location.reload();
            return;
          }
        } catch {
          // tunggu proses naik kembali
        }
      }
      onNotify('Restart dipicu. Refresh halaman bila daemon sudah menyala.');
    } catch (err) {
      onNotify(err instanceof Error ? err.message : 'Gagal restart daemon');
    } finally {
      restarting = false;
    }
  }

  async function stopBrowser() {
    try {
      await api.shutdownBrowser();
      onNotify('Chromium pool dimatikan.');
      onChanged();
    } catch (err) {
      onNotify(err instanceof Error ? err.message : 'Gagal mematikan Chromium');
    }
  }
</script>

<div class="stack">
  <div class="card stack" style="gap: 12px">
    <div class="between">
      <div>
        <strong>Safe Binary Self-Update (GitHub Releases)</strong>
        <div class="muted" style="font-size: 12px">
          Verifikasi kriptografis SHA-256 + Ed25519 signature (bila public key aktif) + smoke test + rollback `.prev`.
        </div>
      </div>
      {#if isAdmin}
        <button class="btn btn-primary" onclick={check} disabled={checking || applying}>
          {checking ? 'Memeriksa...' : 'Cek Update'}
        </button>
      {/if}
    </div>

    {#if !isAdmin}
      <div class="badge badge-warn" style="border-radius: 7px; padding: 8px 10px">
        Khusus akun monitor dengan role <strong>admin</strong>.
      </div>
    {:else}
      {#if error}
        <div class="badge badge-err" style="border-radius: 7px; padding: 8px 10px">{error}</div>
      {/if}

      {#if info}
        <div class="meta-grid">
          <div><span class="muted">Versi aktif</span><div class="mono"><strong>v{info.current_version}</strong></div></div>
          <div><span class="muted">Rilis terbaru</span><div class="mono"><strong>{info.latest_version}</strong></div></div>
          <div><span class="muted">Target OS</span><div class="mono">{info.target}</div></div>
          <div><span class="muted">Aset</span><div class="mono">{info.asset_name ?? 'tidak tersedia'} ({fmtBytes(info.asset_size)})</div></div>
        </div>

        <div class="row">
          <span class={`badge ${info.update_available ? 'badge-warn' : 'badge-ok'}`}>
            {info.update_available ? 'Update tersedia' : 'Sudah versi terbaru'}
          </span>
          <span class={`badge ${info.update_enabled ? 'badge-ok' : 'badge-err'}`}>
            update_enabled: {String(info.update_enabled)}
          </span>
          <span class={`badge ${info.signature_required ? 'badge-accent' : ''}`}>
            Ed25519: {info.signature_required ? 'WAJIB' : 'opsional (min SHA-256)'}
          </span>
          <span class={`badge ${info.has_signature_asset ? 'badge-ok' : 'badge-warn'}`}>
            SHA256SUMS.sig: {info.has_signature_asset ? 'ada' : 'tidak ada'}
          </span>
        </div>

        {#if info.release_notes}
          <pre class="notes">{info.release_notes}</pre>
        {/if}

        <div class="row">
          <button
            class="btn btn-primary"
            onclick={install}
            disabled={applying || !info.update_enabled || !info.asset_name}
          >
            {applying ? 'Mengunduh & Memverifikasi...' : `Install ${info.latest_version}`}
          </button>
          {#if info.has_rollback}
            <button class="btn btn-danger" onclick={rollback} disabled={applying}>
              Rollback ke .prev
            </button>
          {/if}
          <button class="btn" onclick={restartNow} disabled={restarting || applying}>
            {restarting ? 'Menyambung ulang...' : 'Restart Daemon'}
          </button>
          {#if info.release_url}
            <a class="btn" href={info.release_url} target="_blank" rel="noopener" style="text-decoration: none">
              Lihat di GitHub
            </a>
          {/if}
        </div>
      {/if}

      {#if applyRes}
        <div class="badge badge-ok" style="border-radius: 8px; padding: 10px 12px; display: block">
          <strong>Update {applyRes.updated_to} selesai!</strong> {applyRes.message}
          (SHA-256: {applyRes.verified_sha256 ? 'OK' : '—'}, Ed25519: {applyRes.verified_signature ? 'OK' : 'N/A'})
        </div>
      {/if}
    {/if}
  </div>

  <div class="card between">
    <div>
      <strong>Chromium Browser Pool</strong>
      <div class="muted" style="font-size: 12px">
        Status saat ini: {browserRunning ? 'Berjalan (aktif)' : 'Idle / mati'}
      </div>
    </div>
    {#if isAdmin}
      <button class="btn btn-danger" onclick={stopBrowser} disabled={!browserRunning}>
        Matikan Chromium Idle
      </button>
    {/if}
  </div>
</div>

<style>
  .meta-grid {
    display: grid;
    grid-template-columns: repeat(auto-fit, minmax(180px, 1fr));
    gap: 10px;
    padding: 11px 13px;
    background: rgba(6, 11, 24, 0.58);
    border-radius: 12px;
    border: 1px solid rgba(148, 163, 184, 0.11);
  }
  .notes {
    margin: 0;
    padding: 10px 12px;
    background: #090e1c;
    border: 1px solid var(--border);
    border-radius: 7px;
    max-height: 220px;
    overflow: auto;
    font-size: 12px;
    white-space: pre-wrap;
  }
</style>
