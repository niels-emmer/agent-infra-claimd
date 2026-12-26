# Architecture

```
agent client ──POST /mcp (bearer)──┐
CLI / script ──/v1 (bearer)───────┤  axum app (src/app.rs)
                                  ├─ /healthz  (open)
                                  ├─ /openapi.json, /  (bearer)
                                  ├─ /v1/leases…  (bearer)
                                  └─ /mcp  →  StreamableHttpService<ClaimdServer>  (rmcp)
                                                   │
                                             ClaimdServer::dispatch  (src/server.rs)
                                                   │
                                             Store (src/store.rs)  →  SQLite /data/claimd.db
```

- **Store**: one `rusqlite::Connection` behind a mutex (single writer). Claims run in a
  `BEGIN IMMEDIATE` transaction: read active leases on the key, decide conflict, insert.
  Active = `released_at IS NULL AND expires_at > now`.
- **Expiry** is lazy (checked on read) plus an hourly background prune of rows older than 7 days.
- **MCP**: the stateless rmcp `StreamableHttpService` gets a fresh `ClaimdServer` per request;
  the bearer check runs in the axum handler; `RequestAuth` is inserted into request extensions
  (unused by claimd today, kept uniform for the suite).
- **OpenAPI**: `tool_defs()` is the single source for both `tools/list` and `x-mcp-tools`.
- **State**: `AppState { store, token, started, openapi, mcp }` — built once in `build_state`.
- **CLI**: `serve`/`healthcheck`/`version` are local; `claim`/`renew`/`release`/`who`/`list` are
  thin HTTP clients over `/v1`.
