# claimd — Agent API

Machine-readable spec: `GET /openapi.json` (bearer token required; includes `x-mcp-tools` with JSON Schemas for every tool).

- **Base URL (LAN):** `http://192.0.2.10:8789`
- **MCP endpoint:** `POST http://192.0.2.10:8789/mcp` (MCP Streamable HTTP, stateless, JSON-RPC 2.0, JSON responses)
- **Auth:** `Authorization: Bearer $CLAIMD_MCP_TOKEN` on every path except `GET /healthz`
- **Liveness:** `GET /healthz` → `{"status":"ok","version":"0.1.0","uptime_s":123}` (no auth)

## Connect

OpenCode (`opencode.json`, under `mcp.servers`):

```json
{
  "mcp": {
    "servers": {
      "claimd": {
        "type": "remote",
        "url": "http://192.0.2.10:8789/mcp",
        "headers": { "Authorization": "Bearer {env:CLAIMD_MCP_TOKEN}" },
        "disabled": false
      }
    }
  }
}
```

Token file: `~/.config/opencode/agent-infra.env` (`CLAIMD_MCP_TOKEN=...`, mode 600, sourced from `~/.zshenv`).

Generic MCP Streamable HTTP client: URL `http://192.0.2.10:8789/mcp`, header `Authorization: Bearer <token>`, protocol `2025-06-18`, transport `streamable-http`, no session handling needed.

### Raw JSON-RPC examples

The Streamable HTTP transport needs `Accept: application/json, text/event-stream`; a request without it is answered `406`.

```sh
TOKEN="$CLAIMD_MCP_TOKEN"
BASE="http://192.0.2.10:8789"
ACCEPT='Accept: application/json, text/event-stream'

# initialize
curl -fsS "$BASE/mcp" -H "Authorization: Bearer $TOKEN" -H "$ACCEPT" -H 'Content-Type: application/json' \
  -d '{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-06-18","capabilities":{},"clientInfo":{"name":"agent","version":"1.0"}}}'

# tools/list
curl -fsS "$BASE/mcp" -H "Authorization: Bearer $TOKEN" -H "$ACCEPT" -H 'Content-Type: application/json' \
  -d '{"jsonrpc":"2.0","id":2,"method":"tools/list"}'

# tools/call — claim
curl -fsS "$BASE/mcp" -H "Authorization: Bearer $TOKEN" -H "$ACCEPT" -H 'Content-Type: application/json' \
  -d '{"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"claim","arguments":{"key":"repo:~/repositories/example.com","owner":"opencode-session-1","reason":"edit"}}}'
```

## Tools

When to call these (the usage contract): [AGENT-USAGE.md](AGENT-USAGE.md) — also mirrored in the MCP server `instructions` and each tool description.

Every tool returns `structuredContent` plus the same JSON in `content[0].text`.

### `help`
No arguments. Returns the usage guide (`{"help":"..."}`).

### `claim`
| Arg | Type | Notes |
| --- | --- | --- |
| `key` | string | required; 1–200 chars, `[A-Za-z0-9_.:/@~-]` |
| `owner` | string | required; 1–100 chars (agent/session id) |
| `reason` | string | optional, ≤500 chars |
| `mode` | string | `exclusive` (default) or `shared` |
| `ttl_seconds` | integer | 10–86400, default 300 |

Returns `{"granted": true, "lease": {id, key, owner, reason, mode, ttl_seconds, created_at, renewed_at, expires_at, released_at, active, expired}}` or `{"granted": false, "key": ..., "conflicts": [lease, …]}`.

### `renew`
`lease_id` (required), `owner` (required), `ttl_seconds` (optional; default current). Returns `{"renewed": true, "lease": …}`. Errors: `lease not found`, `lease is not owned by this owner`, `lease has been released`, `lease has expired`.

### `release`
`lease_id` (required), `owner` (required). Returns `{"released": true, "lease": …}` (adds `already_released: true` if the same owner already released it).

### `who`
`key` (required). Returns `{"key": ..., "leases": [active leases], "count": N}`.

### `list_leases`
`owner` (optional), `key_prefix` (optional), `active_only` (boolean, default true), `limit` (default 200, cap 1000). Returns `{"leases": […], "count": N, "active_only": bool}`.

### `await_claim`
Same args as `claim` plus `wait_seconds` (1–30, default 10). Polls every 250 ms until granted or timeout. On timeout returns the conflict result plus `"timed_out": true`.

## REST API (bearer)

All `/v1` endpoints accept the same bearer token; errors are `{"error":"…"}` (400 on validation, 404 for unknown lease on `GET /v1/leases/{id}`).

```sh
# claim (200 granted or conflicts)
curl -fsS -X POST "$BASE/v1/leases" -H "Authorization: Bearer $TOKEN" -H 'Content-Type: application/json' \
  -d '{"key":"port:server:3456","owner":"agent-1","reason":"deploy"}'

# renew
curl -fsS -X POST "$BASE/v1/leases/<id>/renew" -H "Authorization: Bearer $TOKEN" -H 'Content-Type: application/json' \
  -d '{"owner":"agent-1","ttl_seconds":600}'

# release
curl -fsS -X DELETE "$BASE/v1/leases/<id>?owner=agent-1" -H "Authorization: Bearer $TOKEN"

# list / who
curl -fsS "$BASE/v1/leases?owner=agent-1&active=true&limit=50" -H "Authorization: Bearer $TOKEN"
curl -fsS "$BASE/v1/leases?key=port%3Aserver%3A3456" -H "Authorization: Bearer $TOKEN"
curl -fsS "$BASE/v1/leases/<id>" -H "Authorization: Bearer $TOKEN"
```

## Limits / errors

- Body cap 1 MiB. Active-lease cap 10 000.
- Validation errors: machine-readable `{"error":"…"}` in `structuredContent` / JSON body.
- Unknown tool → `isError: true` with `{"error":"unknown tool: …"}`.
