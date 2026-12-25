# Security Policy

## Reporting a Vulnerability
If you discover a security vulnerability in `noctis-mcp-gw`, please report it privately via email to **fauzan.skd@gmail.com** instead of opening a public issue. Include steps to reproduce and impact details so it can be fixed promptly.

## Safe Deployment Guidelines
- **Keep `policy.json`, `memory.db`, and `audit.jsonl` private:** never commit them to version control.
- **Bind `--http` to loopback (`127.0.0.1`) by default:** if you expose the Streamable HTTP daemon across machines, always place it behind a TLS reverse proxy (such as Caddy or Nginx) and restrict network access via firewall/VPN.
- **Store only SHA-256 token hashes** in `policy.json` (generate via `noctis-mcp-gw --hash-token <SECRET>`).
- **Restrict `allowed_ports`** to local UI development ports only, excluding sensitive local admin or financial APIs.
- **Least privilege:** assign `"role": "read"` and explicit `allowed_projects` to read-only reviewer agents.
