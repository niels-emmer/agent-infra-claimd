<!-- agent-infra:claimd:start -->
# claimd — when your agent should use it

claimd is a claim & lease broker: TTL-bounded leases on named resources so parallel agents do not collide. This block is the always-on usage contract — copy it into your agent's global instructions (see [INSTALL.md](INSTALL.md)).

## When to use

- BEFORE editing files in a repo, creating a branch, deploying a stack, binding a port, or touching a device/db: claim the narrowest applicable key.
- Coordinate across agents: `claim` → work → `release`; use `who`/`list_leases` to inspect; `renew` before the TTL expires on long tasks.
- Read-only queries need no lease.
- If `granted: false`, read `conflicts`; use `await_claim` or stop — never steal. Always release in a `finally`, even on failure.

## Tool flow

1. `claim(key, owner, reason?, mode?, ttl_seconds?)` — `exclusive` (default) conflicts with ANY active lease on the key; `shared` conflicts only with an exclusive. Returns `{granted: true, lease}` or `{granted: false, conflicts}`. Keep `lease.id`.
2. `renew(lease_id, owner, ttl_seconds?)` — extend an active lease you own before its TTL expires (long tasks).
3. `release(lease_id, owner)` — free the lease when the work ends; always call in a `finally`, even on failure (idempotent for the same owner).
4. `who(key)` — check which agents hold a key before starting long work.
5. `list_leases(owner?, key_prefix?, active_only?, limit?)` — browse leases.
6. `await_claim(..., wait_seconds<=30)` — use instead of retrying `claim` in a loop; waits for a conflicting lease to clear.
7. `help` — the full guide.

## Key conventions

- `repo:<path>` — e.g. `repo:~/repositories/example.com`
- `branch:<repo>:<branch>` — e.g. `branch:example.com:feat/tags-filter`
- `port:<host>:<port>` — e.g. `port:server:3456`
- `stack:<host>:<name>` — e.g. `stack:server:example-stack`
- `device:<name>` — e.g. `device:cyd4agents`
- `db:<name>`

Keys allow ASCII letters, digits and `_ - . : / @ ~` (max 200 chars). TTL 10–86400 s (default 300). `owner` = your agent/session id (max 100 chars).

## Rules

- **Never steal.** On `granted: false`, read `conflicts`; use `await_claim`, pick another task, or stop and report the holder.
- **Release in a `finally`**, even on failure. Never leave a lease behind.
- **Never put secrets in `reason`** (or any lease field) — leases are readable by every agent holding the token.
- Read-only queries need no lease.

## If claimd is not connected

Say claimd is unavailable and do not pretend to hold a lease. Do not proceed as if you had claimed the resource; report the gap and use your fallback (ask the user, or wait).
<!-- agent-infra:claimd:end -->
