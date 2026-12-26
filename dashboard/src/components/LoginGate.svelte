<script lang="ts">
  import { api } from '../lib/api';

  interface Props {
    onSuccess: () => void;
  }
  let { onSuccess }: Props = $props();

  let token = $state('');
  let loading = $state(false);
  let error = $state('');

  async function submit(e: SubmitEvent) {
    e.preventDefault();
    if (!token.trim()) {
      error = 'Masukkan monitor token';
      return;
    }
    loading = true;
    error = '';
    try {
      await api.login(token.trim());
      token = '';
      onSuccess();
    } catch (err) {
      error = err instanceof Error ? err.message : 'Login gagal';
    } finally {
      loading = false;
    }
  }
</script>

<div class="login-wrap">
  <form class="card login-card stack" onsubmit={submit}>
    <div class="stack" style="gap: 4px">
      <div class="row">
        <span class="badge badge-accent">Noctis MCP Gateway</span>
        <span class="badge">HttpOnly Session Auth</span>
      </div>
      <h1 style="margin: 6px 0 0; font-size: 20px">Monitor &amp; Control Console</h1>
    </div>

    <input
      class="input mono"
      type="password"
      bind:value={token}
      placeholder="Masukkan monitor token..."
      aria-label="Monitor Token"
      autocomplete="current-password"
      disabled={loading}
    />

    {#if error}
      <div class="badge badge-err" style="border-radius: 7px; padding: 8px 10px">{error}</div>
    {/if}

    <button class="btn btn-primary" type="submit" disabled={loading} style="justify-content: center">
      {loading ? 'Memverifikasi...' : 'Masuk Dashboard'}
    </button>
  </form>
</div>

<style>
  .login-wrap {
    min-height: 100vh;
    display: flex;
    align-items: center;
    justify-content: center;
    padding: 20px;
  }
  .login-card {
    width: 100%;
    max-width: 420px;
    padding: 24px;
  }
</style>
