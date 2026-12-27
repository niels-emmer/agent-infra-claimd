# Deployment — server

Target: `server` (`ssh server`, 192.0.2.10, user `deploy`, amd64).

Placeholders: `server` = host alias, `deploy` = deploy user, `192.0.2.10` = host LAN IP.
Compose dir: `/home/deploy/docker/agent-infra-claimd/`.
URL: `http://192.0.2.10:8789` — LAN only, never behind nginx-proxy-manager.

## Build

Verified **2026-12-26**: the host reaches `docker.io`, `crates.io` and GitHub, so the image is built
natively on the host (amd64, no emulation):

```sh
ssh server 'cd /home/deploy/docker/agent-infra-claimd && docker build -t agent-infra-claimd:latest .'
ssh server 'cd /home/deploy/docker/agent-infra-claimd && docker compose up -d --no-build'
```

Fallback if the host loses registry access: build `linux/amd64` on the Mac
(`docker buildx build --platform linux/amd64 -t agent-infra-claimd:latest --load .`), `docker save | gzip`,
rsync the archive, `docker load`, then `docker compose up -d --no-build`.

## What runs

- One container `agent-infra-claimd`, image `agent-infra-claimd:latest`.
- Port: `192.0.2.10:${PORT:-8789}:8789` (LAN IP only; never `0.0.0.0`).
- Network: own bridge `agent-infra-claimd-net`. Not `proxy-net`.
- Volume: `agent-infra-claimd-data` → `/data` (SQLite WAL at `/data/claimd.db`).
- Hardening: non-root uid 10001, `read_only: true`, tmpfs `/tmp` (64 MB, noexec/nosuid/nodev), `cap_drop: ALL`, `no-new-privileges`, `mem_limit: 256m`, `pids_limit: 128`, `cpus: 1.0`, healthcheck `claimd healthcheck` on `/healthz`, `restart: unless-stopped`, json-file logs 10m×3.

## Host `.env`

`/home/deploy/docker/agent-infra-claimd/.env` (mode 600, gitignored, created once, never rsynced):

```
MCP_TOKEN=<64 hex from `openssl rand -hex 32`>
LAN_IP=192.0.2.10
PORT=8789
PUBLIC_BASE_URL=http://192.0.2.10:8789
```

## Deploy / update flow

1. **Gate locally** — `cargo fmt --check && cargo clippy --all-targets -- -D warnings && cargo test`.
2. **Check disk** — `ssh server 'df -h / | tail -1'`; keep ≥1.5 GB free.
3. **Sync the repo** (never `.env`):
   ```sh
   rsync -a --delete --include '.env.example' --exclude '.env' --exclude '.env.*' \
     --exclude '.git' --exclude 'target' ./ server:/home/deploy/docker/agent-infra-claimd/
   ```
   The host `.env` must already exist; verify its mtime is unchanged after the sync.
4. **Record the previous image id**, build, and start:
   ```sh
   ssh server 'cd /home/deploy/docker/agent-infra-claimd && \
     docker image inspect agent-infra-claimd:latest --format "{{.Id}}" > /tmp/agent-infra-claimd-prev-image-id 2>/dev/null || true; \
     docker build -t agent-infra-claimd:latest . && docker compose up -d --no-build'
   ```
5. **Verify** (see checklist).

## Verification checklist

```sh
ssh server 'docker ps --filter name=agent-infra-claimd --format "{{.Names}} {{.Status}} {{.Ports}}"'
ssh server 'docker inspect agent-infra-claimd --format "user={{.Config.User}} read_only={{.HostConfig.ReadonlyRootfs}} cap_drop={{.HostConfig.CapDrop}} sec={{.HostConfig.SecurityOpt}} nets={{range $k,$v := .NetworkSettings.Networks}}{{$k}} {{end}}"'
ssh server 'ss -tlnp | grep 8789'                    # 192.0.2.10:8789 only
curl -fsS http://192.0.2.10:8789/healthz
curl -s -o /dev/null -w '%{http_code}\n' -X POST http://192.0.2.10:8789/mcp -H 'Content-Type: application/json' -d '{}'   # 401
curl -s -o /dev/null -w '%{http_code}\n' http://192.0.2.10:8789/openapi.json                                              # 401
```

With the token: `initialize` + `tools/list` (7 tools), a `tools/call` (`list_leases`), `/openapi.json` → 200.

## Rollback

`docker tag <prev-image-id> agent-infra-claimd:latest && cd /home/deploy/docker/agent-infra-claimd && docker compose up -d --no-build`.
The 0.1.0 SQLite schema is additive-only, so rollback needs no migration.
