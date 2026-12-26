# Threat model — claimd

Scope: a LAN-only, single-bearer-token claim/lease broker for local agents. No PII, no user accounts.

## Assets
- The bearer token (grants full control: claim/renew/release any owner's lease).
- Lease metadata (key, owner, reason, timestamps) — coordination data.
- Availability (agents rely on claims to avoid collisions).
- The SQLite DB at `/data/claimd.db`.

## Trust boundaries
- Internet ↔ LAN: not exposed; compose binds only `192.168.101.252:8789`, no NPM/public.
- Any LAN host ↔ claimd: bearer token required on every path except `/healthz`.
- Container ↔ host: non-root, read-only rootfs, cap_drop ALL, no-new-privileges, own bridge network.

## STRIDE

| Threat | Vector | Mitigation |
| --- | --- | --- |
| Spoofing | Stolen/leaked bearer token | Random 256-bit token (`openssl rand -hex 32`); never logged; constant-time compare; token in host `.env` + client env file (0600). No per-agent identity (single token) — AR-1. |
| Tampering | Unauthenticated write to leases | Bearer on `/mcp` and `/v1`; no route without auth except `/healthz`. |
| Repudiation | Who claimed/released? | `owner` is self-declared and lease history is kept; advisory coordination only (AR-1). |
| Information disclosure | Lease keys/owners visible to any token holder | Acceptable: coordination metadata; no secrets in lease fields. |
| Denial of service | Lease flooding / huge bodies / long waits | Body cap 1 MiB; active-lease cap 10 000; TTL bounds 10–86400; `await_claim` max 30 s; `mem_limit`/`pids_limit`/`cpus`; lease cap error. |
| Elevation of privilege | — | No shell, no file endpoints; container isolated. |

## Accepted risks

- **AR-1** — One shared bearer token and self-declared `owner`: any token holder can act as any owner (renew/release/claim). Accepted for v1 because the token is only given to trusted local agents and claims are advisory coordination, not access control. Future: per-agent tokens (Keyward).
- **AR-2** — Lease data is not backed up automatically (coordination state; expiry makes loss low-impact). The SQLite volume survives container rebuilds.
- **AR-3** — `await_claim` is polling (250 ms) and holds a tool call up to 30 s; no queue fairness. Accepted for v1.

## Residual
No authentication of individual agents, no audit trail of claim history beyond the lease rows.
