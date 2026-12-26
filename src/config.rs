//! Environment configuration for claimd.

use anyhow::Result;

pub const DEFAULT_PORT: u16 = 8789;
pub const DEFAULT_PUBLIC_BASE_URL: &str = "http://192.168.101.252:8789";
pub const DEFAULT_DB_PATH: &str = "/data/claimd.db";

#[derive(Debug, Clone)]
pub struct Config {
    pub port: u16,
    pub bind: String,
    pub public_base_url: String,
    pub db_path: String,
    pub token: String,
}

impl Config {
    /// Read configuration from the environment. Fails closed without a token.
    pub fn from_env() -> Result<Self> {
        let port = agent_infra_kit::cli::port(DEFAULT_PORT);
        let bind = format!("{}:{}", agent_infra_kit::cli::bind_host(), port);
        let public_base_url = agent_infra_kit::cli::public_base_url(DEFAULT_PUBLIC_BASE_URL);
        let db_path = std::env::var("DB_PATH")
            .ok()
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| DEFAULT_DB_PATH.to_string());
        let token = agent_infra_kit::token::load_token()?;
        Ok(Self {
            port,
            bind,
            public_base_url,
            db_path,
            token,
        })
    }
}
