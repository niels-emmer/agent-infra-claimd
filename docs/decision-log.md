# Decision log — claimd

## 2026-12-26 — initial design

- **SQLite + single mutex connection.** Lease data is tiny; a single `Mutex<Connection>` with `BEGIN IMMEDIATE` gives atomic claims without a pool. Rejected: Postgres (overkill for one SQLite file).
- **Semantics:** exclusive (default) conflicts with any active lease on the key; shared conflicts only with an exclusive. Rejected: key-level modes with queues (too complex for v1; `await_claim` polls).
- **Key validation:** `[A-Za-z0-9_.:/@~-]`, 1–200 chars. Added `~` after the first test run rejected `repo:~/…` paths.
- **TTL 10–86400 s, default 300.** Expiry checked lazily + hourly prune of rows older than 7 days. Active-lease cap 10 000.
- **Owner is self-declared.** One shared bearer token = one principal; `owner` is coordination metadata, not authentication. Accepted risk AR-1.
- **Tool surface:** `help`, `claim`, `renew`, `release`, `who`, `list_leases`, `await_claim` (poll loop, max 30 s).
- **REST parity:** `/v1/leases*` mirrors the tools for scripts; `?key=` view reuses `who`.
- **OpenAPI from `tool_defs()`** — one list feeds `tools/list` and `x-mcp-tools`; no drift.
- **Shared kit** `agent-infra-kit` pinned at `kit-v0.1.1` (added `simple_http` so the CLI client needs no extra HTTP dependency).
- **Container:** multi-stage Rust 1.91 → debian-bookworm-slim, uid 10001, read-only rootfs, tmpfs /tmp, cap_drop ALL, no-new-privileges, LAN-only port publish.
- **Deploy host build:** verified 2026-12-26 the homeserver now reaches docker.io/crates.io/GitHub, so the image is built natively on the host (`docker build`) instead of the Mac `buildx --platform linux/amd64` path (which hit qemu segfaults in rustc). Mac build/ship kept as fallback.
- **Security audit (2026-12-26, @security-auditor): PASSED, no blocking findings.** Fixed the two medium advisories: `list_leases` now filters/limits in SQL; `mcp_handler` returns a generic 500 body (detail logged server-side). Low advisories recorded as accepted: no rate limiting (LAN + bearer), tag-pinned base images (Dependabot bumps), `dtolnay/rust-toolchain@stable`/`Swatinem/rust-cache@v2` unpinned, LAN IP/username visible in public docs (needed for the install prompt).
- **cargo audit:** one allowed unmaintained warning (`chrono` RUSTSEC-2026-0543), transitive via `rmcp` 3.17/schemars; cannot be removed without dropping rmcp. Kit's own chrono use was removed in kit v0.1.2.
