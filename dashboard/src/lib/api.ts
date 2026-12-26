import type {
  AdminSetupStatus,
  ClaimRecord,
  MeResponse,
  MemoryRecord,
  MonitorRole,
  OutputItem,
  OverviewFilter,
  OverviewPayload,
  SetupPublicInfo,
  UpdateApplyResult,
  UpdateCheckInfo,
} from './types';

async function reqJson<T>(url: string, init?: RequestInit): Promise<T> {
  const res = await fetch(url, {
    credentials: 'same-origin',
    headers: { 'Content-Type': 'application/json', ...(init?.headers ?? {}) },
    ...init,
  });
  const text = await res.text();
  let data: unknown = {};
  try {
    data = text ? JSON.parse(text) : {};
  } catch {
    data = { error: text || `HTTP ${res.status}` };
  }
  if (!res.ok) {
    const err = (data as { error?: string })?.error || `HTTP ${res.status}`;
    throw Object.assign(new Error(err), { status: res.status });
  }
  return data as T;
}

export const api = {
  me: () => reqJson<MeResponse>('/api/monitor/me'),
  login: (token: string) =>
    reqJson<{ ok: boolean; caller: MeResponse['caller'] }>('/monitor/login', {
      method: 'POST',
      body: JSON.stringify({ token }),
    }),
  logout: () => reqJson<{ ok: boolean }>('/monitor/logout', { method: 'POST' }),

  overview: (f: OverviewFilter) => {
    const qs = buildFilterQuery(f);
    return reqJson<OverviewPayload>(`/api/monitor/overview?${qs}`);
  },
  streamUrl: (f: OverviewFilter) => `/api/monitor/stream?${buildFilterQuery(f)}`,

  claims: (project?: string) => {
    const qs = project ? `?project=${encodeURIComponent(project)}` : '';
    return reqJson<{ claims: ClaimRecord[] }>(`/api/monitor/claims${qs}`);
  },
  releaseClaim: (project: string, resource: string, reason = '') =>
    reqJson<{ released: boolean }>('/api/monitor/claims/release', {
      method: 'POST',
      body: JSON.stringify({ project, resource, reason }),
    }),
  drainClaim: (project: string, resource: string, reason = '', grace_secs = 30) =>
    reqJson<{ draining: boolean }>('/api/monitor/claims/drain', {
      method: 'POST',
      body: JSON.stringify({ project, resource, reason, grace_secs }),
    }),

  memories: (q: string, project: string, kind: string) => {
    const qs = new URLSearchParams();
    if (q.trim()) qs.set('q', q.trim());
    if (project) qs.set('project', project);
    if (kind) qs.set('kind', kind);
    qs.set('limit', '30');
    return reqJson<{ records: MemoryRecord[] }>(`/api/monitor/memories?${qs.toString()}`);
  },
  upsertMemory: (payload: {
    project: string;
    key: string;
    kind: string;
    content: string;
    source: string;
    expected_version?: number;
  }) =>
    reqJson<{ record: MemoryRecord }>('/api/monitor/memories/upsert', {
      method: 'POST',
      body: JSON.stringify(payload),
    }),
  archiveMemory: (project: string, key: string) =>
    reqJson<{ archived: boolean }>('/api/monitor/memories/archive', {
      method: 'POST',
      body: JSON.stringify({ project, key }),
    }),

  outputs: (project?: string) => {
    const qs = project ? `?project=${encodeURIComponent(project)}` : '';
    return reqJson<{ files: OutputItem[] }>(`/api/monitor/outputs${qs}`);
  },
  outputFileUrl: (project: string, path: string) =>
    `/api/monitor/outputs/file?project=${encodeURIComponent(project)}&path=${encodeURIComponent(path)}`,

  vacuum: () =>
    reqJson<{ expired_memories: number; expired_claims: number }>('/api/monitor/vacuum', {
      method: 'POST',
    }),
  shutdownBrowser: () =>
    reqJson<{ ok: boolean }>('/api/monitor/browser/shutdown', { method: 'POST' }),
  exportUrl: (project?: string) =>
    project ? `/api/monitor/export?project=${encodeURIComponent(project)}` : '/api/monitor/export',

  checkUpdate: () => reqJson<UpdateCheckInfo>('/api/monitor/update/check'),
  applyUpdate: () => reqJson<UpdateApplyResult>('/api/monitor/update/apply', { method: 'POST' }),
  rollbackUpdate: () =>
    reqJson<{ message: string }>('/api/monitor/update/rollback', { method: 'POST' }),

  setupInfo: () => reqJson<SetupPublicInfo>('/api/monitor/setup/info'),
  completeSetup: (payload: {
    setup_code?: string;
    admin_id: string;
    admin_token: string;
    init_data: boolean;
    register_agy: boolean;
    agy_agent_id: string;
    mcp_config_path?: string;
    update_enabled: boolean;
  }) =>
    reqJson<{ ok: boolean; policy_path: string; mcp_config_path?: string }>('/api/monitor/setup/complete', {
      method: 'POST',
      body: JSON.stringify(payload),
    }),
  setupStatus: () => reqJson<AdminSetupStatus>('/api/monitor/setup/status'),
  setupInit: (force: boolean) =>
    reqJson<{ ok: boolean; data_dir: string; policy_path: string; created_policy: boolean }>(
      '/api/monitor/setup/init',
      { method: 'POST', body: JSON.stringify({ force }) },
    ),
  setupRegisterAgy: (agent_id: string, mcp_config_path?: string) =>
    reqJson<{ ok: boolean; mcp_config_path: string; agent_id: string }>(
      '/api/monitor/setup/register-agy',
      { method: 'POST', body: JSON.stringify({ agent_id, mcp_config_path }) },
    ),
  addMonitorToken: (payload: {
    agent_id: string;
    token: string;
    role: MonitorRole;
    allowed_projects: string[];
  }) =>
    reqJson<{ ok: boolean; agent_id: string; role: MonitorRole }>('/api/monitor/setup/tokens/add', {
      method: 'POST',
      body: JSON.stringify(payload),
    }),
  deleteMonitorToken: (agent_id: string) =>
    reqJson<{ ok: boolean; deleted: string }>('/api/monitor/setup/tokens/delete', {
      method: 'POST',
      body: JSON.stringify({ agent_id }),
    }),
  toggleUpdateEnabled: (enabled: boolean) =>
    reqJson<{ ok: boolean; update_enabled: boolean }>('/api/monitor/setup/update-toggle', {
      method: 'POST',
      body: JSON.stringify({ enabled }),
    }),
  addMcpToken: (payload: {
    agent_id: string;
    token: string;
    role: 'read' | 'write';
    allowed_projects: string[];
  }) =>
    reqJson<{ ok: boolean; agent_id: string; role: string }>('/api/monitor/setup/mcp-tokens/add', {
      method: 'POST',
      body: JSON.stringify(payload),
    }),
  deleteMcpToken: (agent_id: string) =>
    reqJson<{ ok: boolean; deleted: string }>('/api/monitor/setup/mcp-tokens/delete', {
      method: 'POST',
      body: JSON.stringify({ agent_id }),
    }),
  saveAlertConfig: (webhook_url: string | null, error_threshold: number) =>
    reqJson<{ ok: boolean; alert_webhook_url: string | null; alert_error_threshold: number }>(
      '/api/monitor/alerts/config',
      { method: 'POST', body: JSON.stringify({ webhook_url, error_threshold }) },
    ),
  testAlert: () => reqJson<{ ok: boolean; message: string }>('/api/monitor/alerts/test', { method: 'POST' }),
  installService: (bind_addr: string) =>
    reqJson<{ ok: boolean; service_path: string; activated: boolean; message: string }>(
      '/api/monitor/service/install',
      { method: 'POST', body: JSON.stringify({ bind_addr }) },
    ),
  uninstallService: () =>
    reqJson<{ ok: boolean; removed: boolean; service_path: string }>('/api/monitor/service/uninstall', {
      method: 'POST',
    }),
  restartDaemon: () =>
    reqJson<{ ok: boolean; message: string }>('/api/monitor/restart', { method: 'POST' }),
};

function buildFilterQuery(f: OverviewFilter): string {
  const qs = new URLSearchParams();
  qs.set('range_mins', String(f.range_mins));
  if (f.project) qs.set('project', f.project);
  if (f.agent) qs.set('agent', f.agent);
  if (f.tool) qs.set('tool', f.tool);
  if (f.status) qs.set('status', f.status);
  return qs.toString();
}

export function generateRandomToken(prefix = 'noctis-mon-'): string {
  const arr = new Uint8Array(32);
  crypto.getRandomValues(arr);
  return prefix + Array.from(arr, (b) => b.toString(16).padStart(2, '0')).join('');
}

export function fmtTime(tsMs: number): string {
  if (!tsMs) return '—';
  const d = new Date(tsMs);
  return d.toLocaleTimeString([], { hour: '2-digit', minute: '2-digit', second: '2-digit' });
}

export function fmtDateTime(tsMs: number): string {
  if (!tsMs) return '—';
  const d = new Date(tsMs);
  return `${d.toLocaleDateString()} ${d.toLocaleTimeString([], { hour: '2-digit', minute: '2-digit', second: '2-digit' })}`;
}

export function fmtBytes(bytes: number): string {
  if (bytes < 1024) return `${bytes} B`;
  if (bytes < 1024 * 1024) return `${(bytes / 1024).toFixed(1)} KB`;
  return `${(bytes / (1024 * 1024)).toFixed(2)} MB`;
}
