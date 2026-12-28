# claimd — working contract

Claim & lease broker for agents: TTL-bounded leases on named resources (repos, branches, ports, stacks, devices, DBs) so parallel OpenCode sessions and NanoClaw agents get mutual exclusion. **MCP over Streamable HTTP + HTTP API, LAN-only, bearer-token protected.** No UI, no user accounts.

Suite context: `agent-infra` (https://github.com/niels-emmer/agent-infra) — shared conventions in its `docs/CONVENTIONS.md`; shared crate `agent-infra-kit` pinned in `Cargo.toml`.

## Commands

```sh
cargo fmt --check
cargo clippy --all-targets -- -D warnings
cargo test
cargo build --release --locked
cargo run -- serve          # needs MCP_TOKEN (>=16 chars), PORT (default 8789), DB_PATH
```

Local run: `cp .env.example .env`, set `MCP_TOKEN`, `set -a; . ./.env; set +a; cargo run -- serve`. The service refuses to start without a token.

## Architecture map

- `src/store.rs` — SQLite lease store: schema, validation, `claim`/`renew`/`release`/`who`/`get`/`list`/`prune`; atomic claims via `BEGIN IMMEDIATE`.
- `src/server.rs` — `ClaimdServer` (rmcp `ServerHandler`), `tool_defs()` (shared with OpenAPI), `HELP`, async `dispatch`.
- `src/app.rs` — axum router: `/healthz` (open), `/openapi.json` + `/mcp` + `/` (bearer), `/v1/leases…` REST; security headers; request body cap.
- `src/config.rs` — env config (`PORT`, `BIND_HOST`, `PUBLIC_BASE_URL`, `DB_PATH`, `MCP_TOKEN`/`MCP_TOKEN_FILE`).
- `src/main.rs` — clap CLI: `serve`, `healthcheck`, `version`, HTTP client subcommands (`claim`, `renew`, `release`, `who`, `list`).
- `tests/store.rs` — real-SQLite store semantics; `tests/dispatch.rs` — MCP dispatch round-trips.
- `AGENT-USAGE.md` — the agent usage contract (when to use claimd, tool flow, key conventions, rules), wrapped in `agent-infra:claimd:start`/`end` markers so it can be copied into any agent's global instructions.

## Invariants / traps

- **Bearer on everything except `GET /healthz`** (including `/openapi.json`, `/`, `/mcp`, `/v1/*`). `MCP_TOKEN_FILE` wins over `MCP_TOKEN`; fail-closed; constant-time compare.
- `selected events`: lease semantics — `exclusive` conflicts with ANY active lease on the key; `shared` conflicts only with `exclusive`; expired/released never block. `claim` is atomic (`BEGIN IMMEDIATE`). Owner mismatch on renew/release is an error; release by the same owner is idempotent.
- TTL 10–86400 s (default 300). Key: 1–200 chars `[A-Za-z0-9_.:/@~-]`. Owner 1–100 chars. Reason ≤ 500 chars. Active-lease cap 10 000.
- Expiry is computed on read (`expires_at > now`) plus an hourly prune of rows older than 7 days.
- `GET /healthz` → `{"status":"ok","version":"<v>","uptime_s":N}`; keep this shape.
- `/mcp` is stateless: `GET`/`DELETE` → 405; JSON responses (`with_json_response(true)`, `legacy_session_mode(false)`).
- Never log tokens, Authorization headers, query strings or request bodies.
- The owner field is self-declared (single shared bearer token); claims are advisory coordination, not authentication. Accepted risk AR-1 in `docs/threat-models/claimd.md`.
- Start scripts/README/API.md must stay true; update them in the same change that alters a tool, arg or endpoint.
- **Agent usage contract stays in sync:** the MCP server `instructions` (`src/server.rs` `with_instructions`), the `HELP` text, the tool descriptions (`tool_defs`) and `AGENT-USAGE.md` must carry the same when-to-use triggers; change them together.
- Commit messages: `[ai]` + lifecycle report for non-trivial changes. Do not commit `.env`.

## Deploy (summary — full runbook in `docs/DEPLOYMENT.md`)

Server (`ssh server`, 192.0.2.10, user `deploy`) — verified 2026-12-26 it reaches docker.io/crates.io/GitHub, so the image is built **natively on the host**: rsync the repo (exclude `.git`, `target`, `.env`), `docker build -t agent-infra-claimd:latest .`, `docker compose up -d --no-build`. Fallback if registry access is lost: build `linux/amd64` on the Mac + `docker save | gzip` → `docker load`. Host `.env` (mode 600): `MCP_TOKEN`, `PORT=8789`, `PUBLIC_BASE_URL`. LAN-only bind `192.0.2.10:8789:8789`. Full runbook: `docs/DEPLOYMENT.md`.

## Pointers

- API contract: `API.md` · Install prompt: `INSTALL.md` · Agent usage: `AGENT-USAGE.md` · Decisions: `docs/decision-log.md`
- Threat model: `docs/threat-models/claimd.md`
- Suite conventions: https://github.com/niels-emmer/agent-infra/blob/main/docs/CONVENTIONS.md
