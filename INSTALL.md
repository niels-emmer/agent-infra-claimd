# Install claimd into your agent

## Ask your agent

Copy this prompt (replace `192.0.2.10` with your server's LAN address):

```
Install the agent-infra claimd MCP server for me.

Read these first:
- https://raw.githubusercontent.com/niels-emmer/agent-infra-claimd/main/INSTALL.md
- https://raw.githubusercontent.com/niels-emmer/agent-infra-claimd/main/API.md

Server: http://192.0.2.10:8789/mcp  (MCP Streamable HTTP)
Auth:   Authorization: Bearer $CLAIMD_MCP_TOKEN   (token in ~/.config/opencode/agent-infra.env)

Add it to my OpenCode MCP config as mcp.servers.claimd (type remote), then verify
with initialize + tools/list and call the `help` tool. Tell me what it can do.
```

## Manual steps

1. On the Mac, make sure the token is in `~/.config/opencode/agent-infra.env` (mode 600):
   `CLAIMD_MCP_TOKEN=<the host MCP_TOKEN>`.
   `~/.zshenv` sources `agent-infra.env` (`set -a; . …; set +a`) so the OpenCode service sees it.
2. Add to `~/.config/opencode/opencode.json` under `mcp.servers`:

   ```json
   "claimd": {
     "type": "remote",
     "url": "http://192.0.2.10:8789/mcp",
     "headers": { "Authorization": "Bearer {env:CLAIMD_MCP_TOKEN}" },
     "disabled": false
   }
   ```

3. Restart the OpenCode service from a fresh shell (`opencode service restart`) when convenient — the
   running session is unaffected by config edits until then.
4. Verify:

   ```sh
   curl -fsS http://192.0.2.10:8789/healthz
   curl -s -o /dev/null -w '%{http_code}\n' -X POST http://192.0.2.10:8789/mcp -H 'Content-Type: application/json' -d '{}'   # 401
   ```

   Then `initialize` + `tools/list` with the bearer token (see API.md) should list 7 tools.

5. Ask your agent to call the `help` tool and try `who` / `list_leases` before claiming anything.

## Notes for agents

- Only `GET /healthz` is unauthenticated.
- Token is sent as `Authorization: Bearer …`; never log it.
- Tool list: `help`, `claim`, `renew`, `release`, `who`, `list_leases`, `await_claim`.
- Calls are stateless; no session handling required.

## Offboarding (removing the service)

1. **OpenCode:** remove `mcp.servers.claimd` from `~/.config/opencode/opencode.json`; delete the `CLAIMD_MCP_TOKEN` line from `~/.config/opencode/agent-infra.env`; restart the OpenCode service.
2. **NanoClaw:** `ncl groups config remove-mcp-server --id <group-id> --name claimd`; delete `claimd.token` from the group folder; sync `container.json`; restart the group.
3. **Keyward:** remove the `claimd` backend from `KEYWARD_BACKENDS` and delete `/run/secrets/claimd_token`; restart keyward. Scoped principals that reference `claimd:*` or `claimd:<tool>` are revoked or updated.
4. **Atlas:** unregister the service (`DELETE /v1/services/{id}`).
5. **Host:** `cd /home/deploy/docker/agent-infra-claimd && docker compose down`; delete the deploy dir; `docker volume rm agent-infra-claimd-data` (delete the data first if you want it gone); `docker rmi agent-infra-claimd:latest`.
6. **Bookkeeping:** remove the rows from gbrain `notes/home-lan-services` and the `agent-infra-claimd` entry from the environment snapshot.
