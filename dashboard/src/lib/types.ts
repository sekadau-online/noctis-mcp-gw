export type MonitorRole = 'read' | 'admin';

export interface MonitorCaller {
  agent_id: string;
  role: MonitorRole;
  allowed_projects: string[];
}

export interface MeResponse {
  caller: MonitorCaller;
  gateway: string;
  version: string;
  update_enabled: boolean;
}

export interface TimeBucket {
  ts_ms: number;
  ok: number;
  err: number;
  avg_ms: number;
}

export interface ToolMetric {
  tool: string;
  total: number;
  ok: number;
  err: number;
  avg_ms: number;
  p95_ms: number;
  max_ms: number;
  response_bytes: number;
  est_tokens: number;
}

export interface CountMetric {
  name: string;
  total: number;
  ok: number;
  err: number;
}

export interface AuditEvent {
  ts_ms: number;
  tool: string;
  agent: string;
  project: string | null;
  ok: boolean;
  duration_ms: number;
  response_bytes: number;
  truncated: boolean;
  summary: string;
  args: unknown;
}

export interface OverviewPayload {
  gateway: string;
  version: string;
  generated_at_ms: number;
  browser_running: boolean;
  available_page_slots: number;
  max_concurrent_pages: number;
  update_enabled: boolean;
  total_calls: number;
  ok_calls: number;
  err_calls: number;
  error_rate_pct: number;
  avg_ms: number;
  p95_ms: number;
  total_response_bytes: number;
  est_tokens: number;
  truncated_calls: number;
  active_memories: number;
  archived_memories: number;
  active_claims: number;
  buckets: TimeBucket[];
  tools: ToolMetric[];
  agents: CountMetric[];
  projects: CountMetric[];
  recent: AuditEvent[];
  filter_projects: string[];
  filter_agents: string[];
  filter_tools: string[];
}

export interface ClaimRecord {
  project: string;
  resource: string;
  owner: string;
  purpose: string;
  acquired_at: number;
  expires_at: number;
  remaining_secs: number;
  lease_epoch: number;
  state: 'active' | 'draining' | string;
  max_expires_at: number;
  hard_cap_remaining_secs: number;
  progress_step: number;
  progress_hash?: string;
  last_heartbeat_at: number;
  require_progress: boolean;
  drain_by?: string;
  drain_reason?: string;
  server_now: number;
}

export interface MemoryRecord {
  project: string;
  key: string;
  kind: string;
  content: string;
  source: string;
  status: string;
  version: number;
  updated_by: string;
  updated_at: number;
  expires_at?: number | null;
}

export interface OutputItem {
  project: string;
  path: string;
  size_bytes: number;
  modified_ms: number;
  mime: string;
}

export interface UpdateCheckInfo {
  current_version: string;
  latest_version: string;
  update_available: boolean;
  update_enabled: boolean;
  signature_required: boolean;
  has_signature_asset: boolean;
  has_rollback: boolean;
  target: string;
  asset_name: string | null;
  asset_size: number;
  release_url: string;
  release_notes: string;
}

export interface UpdateApplyResult {
  updated_to: string;
  verified_signature: boolean;
  verified_sha256: boolean;
  backup_path: string;
  message: string;
}

export interface OverviewFilter {
  range_mins: number;
  project: string;
  agent: string;
  tool: string;
  status: '' | 'ok' | 'err';
}

export interface SetupPublicInfo {
  setup_required: boolean;
  requires_code?: boolean;
  policy_path?: string;
  policy_exists?: boolean;
  default_mcp_config?: string;
  mcp_registered?: boolean;
  chromium_bin?: string;
  chromium_detected?: boolean;
}

export interface MonitorTokenSummary {
  agent_id: string;
  role: MonitorRole;
  allowed_projects: string[];
}

export interface McpTokenSummary {
  agent_id: string;
  role: 'read' | 'write';
  allowed_projects: string[];
}

export interface ServiceStatus {
  supported: boolean;
  platform: string;
  installed: boolean;
  service_path: string;
}

export interface AdminSetupStatus {
  policy_path: string;
  policy_exists: boolean;
  memory_db: string;
  output_dir: string;
  audit_log: string | null;
  binary_path: string;
  mcp_config_path: string;
  mcp_registered: boolean;
  chromium_bin: string;
  chromium_detected: boolean;
  update_enabled: boolean;
  update_public_key_configured: boolean;
  alert_webhook_url: string | null;
  alert_error_threshold: number;
  service: ServiceStatus;
  monitor_tokens: MonitorTokenSummary[];
  auth_tokens: McpTokenSummary[];
}
