# claimd

Claim & lease broker for AI agents. Named, TTL-bounded leases give parallel OpenCode sessions and NanoClaw agents **mutual exclusion** on shared resources — repos, branches, ports, stacks, devices, databases — instead of colliding in the same working tree or deploying the same stack at once.

One small Rust service. MCP server over Streamable HTTP (`POST /mcp`) plus an HTTP API. LAN-only, bearer-token protected, no UI, no user accounts.

Part of the [agent-infra](https://github.com/niels-emmer/agent-infra) suite.

Examples use `192.0.2.10` as a placeholder for your server's LAN address.

## Tools (MCP)

| Tool | What it does |
| --- | --- |
| `help` | Onboarding and usage guide. |
| `claim(key, owner, reason?, mode?, ttl_seconds?)` | Claim a lease. `exclusive` (default) conflicts with any active lease on the key; `shared` conflicts only with an exclusive. Returns `{granted:true, lease}` or `{granted:false, conflicts:[…]}`. |
| `renew(lease_id, owner, ttl_seconds?)` | Extend an active lease you own (default: current TTL). |
| `release(lease_id, owner)` | Release a lease you own. Idempotent for the same owner. |
| `who(key)` | Active leases on one key. |
| `list_leases(owner?, key_prefix?, active_only?, limit?)` | Browse leases, newest first. |
| `await_claim(key, owner, reason?, mode?, ttl_seconds?, wait_seconds?)` | Claim or wait up to 30 s for a conflict to clear (`timed_out:true` if still busy). |

**Key conventions:** `repo:<path>`, `branch:<repo>:<branch>`, `port:<host>:<port>`, `stack:<host>:<name>`, `device:<name>`, `db:<name>`. Keys allow ASCII letters, digits and `_ - . : / @ ~` (max 200 chars). TTL 10–86400 s (default 300). `owner` = your agent/session id.

**When to use:** before editing files, creating a branch, deploying, binding a port, or touching a device/db — claim the narrowest key, renew before the TTL expires, release in a `finally`. The always-on contract is [AGENT-USAGE.md](AGENT-USAGE.md) (mirrored in the MCP `instructions` and tool descriptions).

## HTTP endpoints

| Method & path | Auth | Purpose |
| --- | --- | --- |
| `GET /healthz` | none (the only open path) | `{"status":"ok","version":"0.1.0","uptime_s":N}` |
| `POST /mcp` | `Authorization: Bearer <token>` | MCP Streamable HTTP (JSON-RPC 2.0, stateless) |
| `GET /openapi.json` | Bearer | OpenAPI 3.1 + `x-mcp-tools` |
| `GET /` | Bearer | Service info JSON |
| `POST /v1/leases` · `POST /v1/leases/{id}/renew` · `DELETE /v1/leases/{id}?owner=…` · `GET /v1/leases` · `GET /v1/leases/{id}` | Bearer | REST API for scripts/CLI |

The full agent-facing contract is in [API.md](API.md).

## Stack

Rust 1.91 · axum 0.8 · rmcp 3.17 (MCP Streamable HTTP) · rusqlite (bundled SQLite, WAL) · shared [`agent-infra-kit`](https://github.com/niels-emmer/agent-infra/tree/main/kit). One container, one SQLite file.

## Quick start (local)

```sh
cp .env.example .env           # set MCP_TOKEN=$(openssl rand -hex 32)
set -a; . ./.env; set +a
cargo run -- serve             # http://127.0.0.1:8789
curl -fsS http://127.0.0.1:8789/healthz
```

Fails closed: no `MCP_TOKEN` / `MCP_TOKEN_FILE` (≥ 16 chars) → exits.

## Configuration

| Variable | Default | Notes |
| --- | --- | --- |
| `MCP_TOKEN` / `MCP_TOKEN_FILE` | — (required) | Bearer token; `MCP_TOKEN_FILE` wins; fail-closed. |
| `LAN_IP` | `192.0.2.10` | Host LAN address the compose port binding publishes on; override in `.env`. |
| `PORT` | `8789` | Container listen port; compose maps `${PORT:-8789}` on `LAN_IP`. |
| `BIND_HOST` | `0.0.0.0` | Keep `0.0.0.0` in the container; LAN-only is enforced by compose `ports:`. |
| `PUBLIC_BASE_URL` | `http://192.0.2.10:8789` | Advertised in `/openapi.json`. |
| `DB_PATH` | `/data/claimd.db` | SQLite path (volume `agent-infra-claimd-data`). |

## Install into your agent

See [INSTALL.md](INSTALL.md) — it has the copy-paste prompt to give your agent. Or:

```json
{
  "mcp": { "servers": { "claimd": {
    "type": "remote",
    "url": "http://192.0.2.10:8789/mcp",
    "headers": { "Authorization": "Bearer {env:CLAIMD_MCP_TOKEN}" },
    "disabled": false
  } } }
}
```

## CLI

```sh
claimd serve | healthcheck | version
claimd claim <key> --owner <id> [--reason …] [--ttl-seconds …] [--mode exclusive|shared] [--base-url …]
claimd renew <lease-id> --owner <id> [--ttl-seconds …]
claimd release <lease-id> --owner <id>
claimd who <key>
claimd list [--owner …] [--key-prefix …] [--all] [--limit …]
```

The HTTP commands use `CLAIMD_BASE_URL` (default `http://127.0.0.1:$PORT`) and the token from `MCP_TOKEN`/`MCP_TOKEN_FILE` — run them on the server or via `docker exec`.

## Testing

`cargo test` — 13 tests: store semantics (8: conflict matrix, expiry, renew, release, persistence, validation, list) and MCP dispatch (5, including the usage-contract trigger phrases). CI: fmt, clippy `-D warnings`, tests, release build, `cargo audit` (one allowed warning: `chrono` is unmaintained per RUSTSEC-2026-0543, transitive via `rmcp`).

## Deploy

Server LAN-only on `192.0.2.10:8789`; build the `linux/amd64` image on the Mac and ship it (`docs/DEPLOYMENT.md`).

## Licence

MIT — see [LICENSE](LICENSE).
