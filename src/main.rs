use anyhow::{anyhow, Result};
use claimd::app::{build_router, build_state};
use claimd::config::Config;
use claimd::store::Store;
use clap::{Parser, Subcommand};
use serde_json::{json, Value};
use std::sync::Arc;
use std::time::Duration;

#[derive(Parser)]
#[command(
    name = "claimd",
    version,
    about = "Claim & lease broker for agents — mutual exclusion for repos, branches, ports, stacks and devices"
)]
struct Cli {
    #[command(subcommand)]
    command: Option<Command>,
}

#[derive(Subcommand)]
enum Command {
    /// Run the HTTP + MCP server (default).
    Serve,
    /// Probe the local health endpoint (container healthcheck).
    Healthcheck,
    /// Print the version.
    Version,
    /// Claim a lease via the HTTP API.
    Claim {
        key: String,
        #[arg(long)]
        owner: String,
        #[arg(long)]
        reason: Option<String>,
        #[arg(long, default_value = "exclusive")]
        mode: String,
        #[arg(long)]
        ttl_seconds: Option<i64>,
        #[arg(long)]
        base_url: Option<String>,
    },
    /// Renew a lease via the HTTP API.
    Renew {
        lease_id: String,
        #[arg(long)]
        owner: String,
        #[arg(long)]
        ttl_seconds: Option<i64>,
        #[arg(long)]
        base_url: Option<String>,
    },
    /// Release a lease via the HTTP API.
    Release {
        lease_id: String,
        #[arg(long)]
        owner: String,
        #[arg(long)]
        base_url: Option<String>,
    },
    /// Show the active leases on one key.
    Who {
        key: String,
        #[arg(long)]
        base_url: Option<String>,
    },
    /// List leases.
    List {
        #[arg(long)]
        owner: Option<String>,
        #[arg(long)]
        key_prefix: Option<String>,
        #[arg(long)]
        all: bool,
        #[arg(long)]
        limit: Option<u64>,
        #[arg(long)]
        base_url: Option<String>,
    },
}

#[tokio::main]
async fn main() -> Result<()> {
    agent_infra_kit::cli::init_logging("claimd=info,tower_http=warn");
    let cli = Cli::parse();
    match cli.command.unwrap_or(Command::Serve) {
        Command::Serve => serve(Config::from_env()?).await,
        Command::Healthcheck => {
            let port = agent_infra_kit::cli::port(8789);
            agent_infra_kit::cli::healthcheck(port)
        }
        Command::Version => {
            println!("{}", env!("CARGO_PKG_VERSION"));
            Ok(())
        }
        Command::Claim {
            key,
            owner,
            reason,
            mode,
            ttl_seconds,
            base_url,
        } => {
            let mut body = json!({"key": key, "owner": owner, "mode": mode});
            if let Some(r) = reason {
                body["reason"] = Value::String(r);
            }
            if let Some(ttl) = ttl_seconds {
                body["ttl_seconds"] = json!(ttl);
            }
            api_call(
                "POST",
                &format!("{}/v1/leases", base(base_url)),
                Some(&body),
            )
        }
        Command::Renew {
            lease_id,
            owner,
            ttl_seconds,
            base_url,
        } => {
            let mut body = json!({"owner": owner});
            if let Some(ttl) = ttl_seconds {
                body["ttl_seconds"] = json!(ttl);
            }
            api_call(
                "POST",
                &format!("{}/v1/leases/{}/renew", base(base_url), lease_id),
                Some(&body),
            )
        }
        Command::Release {
            lease_id,
            owner,
            base_url,
        } => api_call(
            "DELETE",
            &format!(
                "{}/v1/leases/{}?owner={}",
                base(base_url),
                lease_id,
                percent_encode(&owner)
            ),
            None,
        ),
        Command::Who { key, base_url } => api_call(
            "GET",
            &format!("{}/v1/leases?key={}", base(base_url), percent_encode(&key)),
            None,
        ),
        Command::List {
            owner,
            key_prefix,
            all,
            limit,
            base_url,
        } => {
            let mut query: Vec<String> = Vec::new();
            if let Some(owner) = owner {
                query.push(format!("owner={}", percent_encode(&owner)));
            }
            if let Some(prefix) = key_prefix {
                query.push(format!("key_prefix={}", percent_encode(&prefix)));
            }
            query.push(format!("active={}", !all));
            if let Some(limit) = limit {
                query.push(format!("limit={limit}"));
            }
            api_call(
                "GET",
                &format!("{}/v1/leases?{}", base(base_url), query.join("&")),
                None,
            )
        }
    }
}

fn base(flag: Option<String>) -> String {
    flag.or_else(|| std::env::var("CLAIMD_BASE_URL").ok())
        .map(|s| s.trim().trim_end_matches('/').to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| format!("http://127.0.0.1:{}", agent_infra_kit::cli::port(8789)))
}

fn api_call(method: &str, url: &str, body: Option<&Value>) -> Result<()> {
    let token = agent_infra_kit::token::load_token()?;
    let resp = agent_infra_kit::simple_http::request(method, url, Some(&token), body)
        .map_err(|e| anyhow!("request failed: {e}"))?;
    println!(
        "{}",
        serde_json::to_string_pretty(&resp.body).unwrap_or(resp.text.clone())
    );
    if !(200..300).contains(&resp.status) {
        anyhow::bail!("HTTP {}", resp.status);
    }
    Ok(())
}

fn percent_encode(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for byte in input.bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(byte as char)
            }
            other => out.push_str(&format!("%{other:02X}")),
        }
    }
    out
}

async fn serve(cfg: Config) -> Result<()> {
    let db = agent_infra_kit::sqlite::Db::open(&cfg.db_path)?;
    let store = Arc::new(Store::new(db)?);
    let prune_store = store.clone();
    tokio::spawn(async move {
        let mut interval = tokio::time::interval(Duration::from_secs(3600));
        loop {
            interval.tick().await;
            match prune_store.prune() {
                Ok(deleted) if deleted > 0 => {
                    tracing::info!(deleted, "pruned old leases");
                }
                Ok(_) => {}
                Err(err) => tracing::warn!(%err, "lease prune failed"),
            }
        }
    });

    let state = build_state(store, cfg.token.clone(), &cfg.public_base_url);
    let app = build_router(state);
    let listener = tokio::net::TcpListener::bind(&cfg.bind).await?;
    tracing::info!(bind = %cfg.bind, db = %cfg.db_path, "claimd listening");
    axum::serve(listener, app)
        .with_graceful_shutdown(agent_infra_kit::http::shutdown_signal())
        .await?;
    Ok(())
}
