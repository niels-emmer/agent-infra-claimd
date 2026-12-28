//! MCP server implementation for claimd (rmcp `ServerHandler` + tool dispatch).

use crate::store::Store;
use agent_infra_kit::args::{self, Args};
use agent_infra_kit::mcp::{err_json, ok_json, schema, tool};
use rmcp::model::*;
use rmcp::service::{RequestContext, RoleServer};
use rmcp::{ErrorData, ServerHandler};
use serde_json::{json, Value};
use std::sync::Arc;
use std::time::{Duration, Instant};

pub const HELP: &str = r#"# claimd — claim & lease broker

Coordinate exclusive or shared access to named resources across agents.

## When to use
- BEFORE editing files in a repo, creating a branch, deploying a stack, binding a port, or touching a device/db: claim the narrowest applicable key.
- Coordinate across agents: `claim` → work → `release`; use `who`/`list_leases` to inspect; `renew` before the TTL expires on long tasks.
- Read-only queries need no lease.
- If `granted: false`, read `conflicts`; use `await_claim` or stop — never steal. Always release in a `finally`, even on failure.

## Tool flow
1. `claim(key, owner, reason?, mode?, ttl_seconds?)`
   - `mode: exclusive` (default) conflicts with ANY active lease on the key.
   - `mode: shared` conflicts only with an exclusive lease.
   - Returns `{"granted": true, "lease": {...}}` or `{"granted": false, "conflicts": [...]}`.
2. `renew(lease_id, owner, ttl_seconds?)` — extend an active lease you own.
3. `release(lease_id, owner)` — free it when done (do this in a `finally` you can).
4. `who(key)` — who holds the key right now.
5. `list_leases(owner?, key_prefix?, active_only?, limit?)` — browse leases.
6. `await_claim(..., wait_seconds<=30)` — claim or wait for the conflict to clear.
7. `help` — this guide.

## Key conventions
- `repo:<path>` — e.g. `repo:~/repositories/example.com`
- `branch:<repo>:<branch>` — e.g. `branch:example.com:feat/tags-filter`
- `port:<host>:<port>` — e.g. `port:server:3456`
- `stack:<host>:<name>` — e.g. `stack:server:example-stack`
- `device:<name>` — e.g. `device:cyd4agents`
- `db:<name>`

Keys may contain letters, digits and `_-.:/@~`, max 200 chars.
TTL: 10–86400 s (default 300). `owner` is your agent/session id (max 100 chars).
Leases expire automatically; expired/released leases never block.

## REST (same bearer token)
- `POST /v1/leases` · `POST /v1/leases/{id}/renew` · `DELETE /v1/leases/{id}?owner=…`
- `GET /v1/leases` · `GET /v1/leases/{id}`
- `GET /healthz` (open) · `GET /openapi.json`
"#;

#[derive(Clone)]
pub struct ClaimdServer {
    pub store: Arc<Store>,
}

impl ClaimdServer {
    pub fn new(store: Arc<Store>) -> Self {
        Self { store }
    }

    /// Tool definitions — shared by `tools/list` and `/openapi.json`.
    pub fn tool_defs() -> Vec<Tool> {
        vec![
            tool(
                "help",
                "Return the onboarding and usage guide for claimd.",
                schema(json!({}), &[]),
            ),
            tool(
                "claim",
                "Use BEFORE editing files, deploying, binding a port, or touching a device/db. Claim the narrowest resource key; exclusive conflicts with any active lease, shared only with an exclusive. Returns {granted, lease} or {granted:false, conflicts}. Keep lease.id and release in a finally.",
                schema(
                    json!({
                        "key": {"type": "string", "description": "Resource key, e.g. repo:~/repositories/example.com, branch:example.com:main, port:server:3456, stack:server:example-stack, device:cyd4agents"},
                        "owner": {"type": "string", "description": "Agent or session id (1-100 chars)"},
                        "reason": {"type": "string", "description": "Why you need it (optional, <=500 chars)"},
                        "mode": {"type": "string", "enum": ["exclusive", "shared"], "description": "Default exclusive"},
                        "ttl_seconds": {"type": "integer", "description": "Lease TTL in seconds, 10-86400 (default 300)"}
                    }),
                    &["key", "owner"],
                ),
            ),
            tool(
                "renew",
                "Extend an active lease you own BEFORE its TTL expires (long tasks).",
                schema(
                    json!({
                        "lease_id": {"type": "string"},
                        "owner": {"type": "string"},
                        "ttl_seconds": {"type": "integer", "description": "New TTL 10-86400 (default: current TTL)"}
                    }),
                    &["lease_id", "owner"],
                ),
            ),
            tool(
                "release",
                "Free a lease when the work ends — always call in a finally, even on failure (idempotent for the same owner).",
                schema(
                    json!({"lease_id": {"type": "string"}, "owner": {"type": "string"}}),
                    &["lease_id", "owner"],
                ),
            ),
            tool(
                "who",
                "Check which agents hold a key before starting long work.",
                schema(json!({"key": {"type": "string"}}), &["key"]),
            ),
            tool(
                "list_leases",
                "List leases, newest first, with optional filters.",
                schema(
                    json!({
                        "owner": {"type": "string"},
                        "key_prefix": {"type": "string"},
                        "active_only": {"type": "boolean", "description": "Default true"},
                        "limit": {"type": "integer", "description": "Max rows, default 200 (cap 1000)"}
                    }),
                    &[],
                ),
            ),
            tool(
                "await_claim",
                "Use instead of retrying claim in a loop: waits up to wait_seconds (max 30) for a conflicting lease to clear. Returns the claim result, with timed_out:true if still busy.",
                schema(
                    json!({
                        "key": {"type": "string"},
                        "owner": {"type": "string"},
                        "reason": {"type": "string"},
                        "mode": {"type": "string", "enum": ["exclusive", "shared"]},
                        "ttl_seconds": {"type": "integer"},
                        "wait_seconds": {"type": "integer", "description": "Max wait 1-30s (default 10)"}
                    }),
                    &["key", "owner"],
                ),
            ),
        ]
    }

    fn arg_err(e: String) -> anyhow::Error {
        anyhow::anyhow!(e)
    }

    /// Dispatch a tool call. Public so integration tests can exercise it directly.
    pub async fn dispatch(&self, name: &str, args: &Args) -> CallToolResult {
        match self.dispatch_inner(name, args).await {
            Ok(value) => ok_json(value),
            Err(err) => err_json(err.to_string()),
        }
    }

    async fn dispatch_inner(&self, name: &str, args: &Args) -> anyhow::Result<Value> {
        match name {
            "help" => Ok(json!({ "help": HELP })),
            "claim" => {
                let key = args::require_str(args, "key").map_err(Self::arg_err)?;
                let owner = args::require_str(args, "owner").map_err(Self::arg_err)?;
                let reason = args::opt_str(args, "reason").map_err(Self::arg_err)?;
                let mode = args::opt_str(args, "mode").map_err(Self::arg_err)?;
                let ttl = args::opt_u64(args, "ttl_seconds")
                    .map_err(Self::arg_err)?
                    .map(|v| v as i64);
                self.store.claim(
                    &key,
                    &owner,
                    reason.as_deref(),
                    mode.as_deref().unwrap_or("exclusive"),
                    ttl,
                )
            }
            "renew" => {
                let lease_id = args::require_str(args, "lease_id").map_err(Self::arg_err)?;
                let owner = args::require_str(args, "owner").map_err(Self::arg_err)?;
                let ttl = args::opt_u64(args, "ttl_seconds")
                    .map_err(Self::arg_err)?
                    .map(|v| v as i64);
                self.store.renew(&lease_id, &owner, ttl)
            }
            "release" => {
                let lease_id = args::require_str(args, "lease_id").map_err(Self::arg_err)?;
                let owner = args::require_str(args, "owner").map_err(Self::arg_err)?;
                self.store.release(&lease_id, &owner)
            }
            "who" => {
                let key = args::require_str(args, "key").map_err(Self::arg_err)?;
                self.store.who(&key)
            }
            "list_leases" => {
                let owner = args::opt_str(args, "owner").map_err(Self::arg_err)?;
                let key_prefix = args::opt_str(args, "key_prefix").map_err(Self::arg_err)?;
                let active_only = args::opt_bool(args, "active_only")
                    .map_err(Self::arg_err)?
                    .unwrap_or(true);
                let limit = args::opt_u64(args, "limit").map_err(Self::arg_err)?;
                self.store
                    .list(owner.as_deref(), key_prefix.as_deref(), active_only, limit)
            }
            "await_claim" => {
                let key = args::require_str(args, "key").map_err(Self::arg_err)?;
                let owner = args::require_str(args, "owner").map_err(Self::arg_err)?;
                let reason = args::opt_str(args, "reason").map_err(Self::arg_err)?;
                let mode = args::opt_str(args, "mode").map_err(Self::arg_err)?;
                let ttl = args::opt_u64(args, "ttl_seconds")
                    .map_err(Self::arg_err)?
                    .map(|v| v as i64);
                let wait_seconds = args::opt_u64(args, "wait_seconds")
                    .map_err(Self::arg_err)?
                    .unwrap_or(10)
                    .clamp(1, 30);
                let deadline = Instant::now() + Duration::from_secs(wait_seconds);
                let mode = mode.as_deref().unwrap_or("exclusive").to_string();
                loop {
                    let mut result =
                        self.store
                            .claim(&key, &owner, reason.as_deref(), &mode, ttl)?;
                    let granted = result
                        .get("granted")
                        .and_then(Value::as_bool)
                        .unwrap_or(false);
                    if granted || Instant::now() >= deadline {
                        if !granted {
                            if let Some(obj) = result.as_object_mut() {
                                obj.insert("timed_out".into(), json!(true));
                            }
                        }
                        return Ok(result);
                    }
                    tokio::time::sleep(Duration::from_millis(250)).await;
                }
            }
            other => Err(anyhow::anyhow!("unknown tool: {other}")),
        }
    }
}

impl ServerHandler for ClaimdServer {
    fn get_info(&self) -> ServerConfig {
        ServerConfig::new(ServerCapabilities::builder().enable_tools().build())
            .with_server_info(Implementation::new("claimd", env!("CARGO_PKG_VERSION")))
            .with_instructions(
                "Claim & lease broker for agents. Call `help` first. Use BEFORE editing files, creating a branch, deploying, binding a port, or touching a device/db: claim the narrowest key (repo:/branch:/stack:/port:/device:/db:), renew before the TTL expires, and release in a finally block when done. Never proceed on granted:false.",
            )
    }

    async fn list_tools(
        &self,
        _request: Option<PaginatedRequestParams>,
        _context: RequestContext<RoleServer>,
    ) -> Result<ListToolsResult, ErrorData> {
        Ok(ListToolsResult::with_all_items(Self::tool_defs()))
    }

    async fn call_tool(
        &self,
        request: CallToolRequestParams,
        _context: RequestContext<RoleServer>,
    ) -> Result<CallToolResponse, ErrorData> {
        let args = request.arguments.unwrap_or_default();
        let result = self.dispatch(&request.name, &args).await;
        Ok(result.into())
    }
}
