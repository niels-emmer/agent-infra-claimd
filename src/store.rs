//! SQLite-backed lease store.
//!
//! A lease is a TTL-bounded claim on a resource key. `exclusive` conflicts with any
//! active lease on the same key; `shared` conflicts only with an exclusive. Expired or
//! released leases never conflict. Claim is atomic (`BEGIN IMMEDIATE`).

use agent_infra_kit::sqlite::Db;
use anyhow::{anyhow, bail, Result};
use rusqlite::{params, OptionalExtension, TransactionBehavior};
use serde_json::{json, Value};
use std::time::{SystemTime, UNIX_EPOCH};

pub const DEFAULT_TTL_SECONDS: i64 = 300;
pub const MIN_TTL_SECONDS: i64 = 10;
pub const MAX_TTL_SECONDS: i64 = 86_400;
pub const MAX_ACTIVE_LEASES: i64 = 10_000;
pub const MAX_KEY_LEN: usize = 200;
pub const MAX_OWNER_LEN: usize = 100;
pub const MAX_REASON_LEN: usize = 500;
/// Expired/released rows older than this are pruned by the background task.
pub const RETENTION_SECONDS: i64 = 7 * 24 * 3600;

pub const SCHEMA: &[&str] = &["CREATE TABLE IF NOT EXISTS leases (
        id TEXT PRIMARY KEY,
        key TEXT NOT NULL,
        owner TEXT NOT NULL,
        reason TEXT,
        mode TEXT NOT NULL CHECK (mode IN ('exclusive','shared')),
        ttl_seconds INTEGER NOT NULL,
        created_at INTEGER NOT NULL,
        renewed_at INTEGER NOT NULL,
        expires_at INTEGER NOT NULL,
        released_at INTEGER,
        release_reason TEXT
    );
    CREATE INDEX IF NOT EXISTS idx_leases_key ON leases(key);
    CREATE INDEX IF NOT EXISTS idx_leases_owner ON leases(owner);
    CREATE INDEX IF NOT EXISTS idx_leases_expires ON leases(expires_at);"];

const SELECT_COLUMNS: &str =
    "id, key, owner, reason, mode, ttl_seconds, created_at, renewed_at, expires_at, released_at";

#[derive(Debug, Clone)]
pub struct Lease {
    pub id: String,
    pub key: String,
    pub owner: String,
    pub reason: Option<String>,
    pub mode: String,
    pub ttl_seconds: i64,
    pub created_at: i64,
    pub renewed_at: i64,
    pub expires_at: i64,
    pub released_at: Option<i64>,
}

impl Lease {
    pub fn active(&self, now: i64) -> bool {
        self.released_at.is_none() && self.expires_at > now
    }

    pub fn to_json(&self, now: i64) -> Value {
        json!({
            "id": self.id,
            "key": self.key,
            "owner": self.owner,
            "reason": self.reason,
            "mode": self.mode,
            "ttl_seconds": self.ttl_seconds,
            "created_at": self.created_at,
            "renewed_at": self.renewed_at,
            "expires_at": self.expires_at,
            "released_at": self.released_at,
            "active": self.active(now),
            "expired": self.released_at.is_none() && self.expires_at <= now
        })
    }
}

fn now_epoch() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

fn validate_key(key: &str) -> Result<()> {
    if key.is_empty() || key.len() > MAX_KEY_LEN {
        bail!("key must be 1-{MAX_KEY_LEN} characters");
    }
    if !key
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.' | ':' | '/' | '@' | '~'))
    {
        bail!("key may contain only ASCII letters, digits and _ - . : / @ ~");
    }
    Ok(())
}

fn validate_owner(owner: &str) -> Result<()> {
    if owner.trim().is_empty() || owner.len() > MAX_OWNER_LEN {
        bail!("owner must be 1-{MAX_OWNER_LEN} characters");
    }
    if owner.chars().any(char::is_control) {
        bail!("owner must not contain control characters");
    }
    Ok(())
}

fn validate_reason(reason: Option<&str>) -> Result<()> {
    if let Some(r) = reason {
        if r.len() > MAX_REASON_LEN {
            bail!("reason must be at most {MAX_REASON_LEN} characters");
        }
    }
    Ok(())
}

fn validate_mode(mode: &str) -> Result<()> {
    match mode {
        "exclusive" | "shared" => Ok(()),
        _ => bail!("mode must be 'exclusive' or 'shared'"),
    }
}

fn validate_ttl(ttl_seconds: i64) -> Result<()> {
    if !(MIN_TTL_SECONDS..=MAX_TTL_SECONDS).contains(&ttl_seconds) {
        bail!("ttl_seconds must be between {MIN_TTL_SECONDS} and {MAX_TTL_SECONDS}");
    }
    Ok(())
}

fn row_to_lease(row: &rusqlite::Row<'_>) -> rusqlite::Result<Lease> {
    Ok(Lease {
        id: row.get(0)?,
        key: row.get(1)?,
        owner: row.get(2)?,
        reason: row.get(3)?,
        mode: row.get(4)?,
        ttl_seconds: row.get(5)?,
        created_at: row.get(6)?,
        renewed_at: row.get(7)?,
        expires_at: row.get(8)?,
        released_at: row.get(9)?,
    })
}

#[derive(Clone)]
pub struct Store {
    db: Db,
}

impl Store {
    pub fn new(db: Db) -> Result<Self> {
        db.migrate(SCHEMA)?;
        Ok(Self { db })
    }

    pub fn db(&self) -> &Db {
        &self.db
    }

    fn get_lease(conn: &rusqlite::Connection, id: &str) -> Result<Option<Lease>> {
        let sql = format!("SELECT {SELECT_COLUMNS} FROM leases WHERE id = ?1");
        Ok(conn.query_row(&sql, params![id], row_to_lease).optional()?)
    }

    /// Claim a lease. Returns `{"granted": true, "lease": …}` or
    /// `{"granted": false, "conflicts": […]}`.
    pub fn claim(
        &self,
        key: &str,
        owner: &str,
        reason: Option<&str>,
        mode: &str,
        ttl_seconds: Option<i64>,
    ) -> Result<Value> {
        validate_key(key)?;
        validate_owner(owner)?;
        validate_reason(reason)?;
        validate_mode(mode)?;
        let ttl = ttl_seconds.unwrap_or(DEFAULT_TTL_SECONDS);
        validate_ttl(ttl)?;
        let now = now_epoch();

        self.db.with(|conn| {
            let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
            let sql = format!("SELECT {SELECT_COLUMNS} FROM leases WHERE key = ?1");
            let mut stmt = tx.prepare(&sql)?;
            let rows = stmt.query_map(params![key], row_to_lease)?;
            let mut active = Vec::new();
            for row in rows {
                let lease = row?;
                if lease.active(now) {
                    active.push(lease);
                }
            }
            drop(stmt);

            let conflict = active
                .iter()
                .any(|l| l.mode == "exclusive" || mode == "exclusive");
            if conflict {
                let conflicts: Vec<Value> = active.iter().map(|l| l.to_json(now)).collect();
                tx.commit()?;
                return Ok(json!({"granted": false, "key": key, "conflicts": conflicts}));
            }

            let active_count: i64 = tx.query_row(
                "SELECT count(*) FROM leases WHERE released_at IS NULL AND expires_at > ?1",
                params![now],
                |row| row.get(0),
            )?;
            if active_count >= MAX_ACTIVE_LEASES {
                bail!("lease cap reached ({MAX_ACTIVE_LEASES} active leases)");
            }

            let id = uuid::Uuid::new_v4().to_string();
            let expires_at = now + ttl;
            tx.execute(
                "INSERT INTO leases (id, key, owner, reason, mode, ttl_seconds, created_at, renewed_at, expires_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?7, ?8)",
                params![id, key, owner, reason, mode, ttl, now, expires_at],
            )?;
            let lease = Lease {
                id: id.clone(),
                key: key.to_string(),
                owner: owner.to_string(),
                reason: reason.map(str::to_string),
                mode: mode.to_string(),
                ttl_seconds: ttl,
                created_at: now,
                renewed_at: now,
                expires_at,
                released_at: None,
            };
            let value = json!({"granted": true, "lease": lease.to_json(now)});
            tx.commit()?;
            Ok(value)
        })
    }

    /// Renew a lease you own.
    pub fn renew(&self, lease_id: &str, owner: &str, ttl_seconds: Option<i64>) -> Result<Value> {
        validate_owner(owner)?;
        let now = now_epoch();
        self.db.with(|conn| {
            let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
            let lease = Self::get_lease(&tx, lease_id)?.ok_or_else(|| anyhow!("lease not found"))?;
            if lease.owner != owner {
                bail!("lease is not owned by this owner");
            }
            if lease.released_at.is_some() {
                bail!("lease has been released");
            }
            if lease.expires_at <= now {
                bail!("lease has expired");
            }
            let ttl = ttl_seconds.unwrap_or(lease.ttl_seconds);
            validate_ttl(ttl)?;
            tx.execute(
                "UPDATE leases SET renewed_at = ?1, expires_at = ?2, ttl_seconds = ?3 WHERE id = ?4",
                params![now, now + ttl, ttl, lease_id],
            )?;
            let updated = Self::get_lease(&tx, lease_id)?
                .ok_or_else(|| anyhow!("lease disappeared after renew"))?;
            let value = json!({"renewed": true, "lease": updated.to_json(now)});
            tx.commit()?;
            Ok(value)
        })
    }

    /// Release a lease you own. Releasing an already-released lease you own is idempotent.
    pub fn release(&self, lease_id: &str, owner: &str) -> Result<Value> {
        validate_owner(owner)?;
        let now = now_epoch();
        self.db.with(|conn| {
            let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
            let lease = Self::get_lease(&tx, lease_id)?.ok_or_else(|| anyhow!("lease not found"))?;
            if lease.owner != owner {
                bail!("lease is not owned by this owner");
            }
            if lease.released_at.is_some() {
                tx.commit()?;
                return Ok(json!({"released": true, "already_released": true, "lease": lease.to_json(now)}));
            }
            tx.execute(
                "UPDATE leases SET released_at = ?1, release_reason = 'released' WHERE id = ?2",
                params![now, lease_id],
            )?;
            let updated = Self::get_lease(&tx, lease_id)?
                .ok_or_else(|| anyhow!("lease disappeared after release"))?;
            let value = json!({"released": true, "lease": updated.to_json(now)});
            tx.commit()?;
            Ok(value)
        })
    }

    /// Active leases on one key.
    pub fn who(&self, key: &str) -> Result<Value> {
        validate_key(key)?;
        let now = now_epoch();
        let leases: Vec<Value> = self.db.with(|conn| {
            let sql = format!("SELECT {SELECT_COLUMNS} FROM leases WHERE key = ?1");
            let mut stmt = conn.prepare(&sql)?;
            let rows = stmt.query_map(params![key], row_to_lease)?;
            let mut out = Vec::new();
            for row in rows {
                let lease = row?;
                if lease.active(now) {
                    out.push(lease.to_json(now));
                }
            }
            Ok(out)
        })?;
        let count = leases.len();
        Ok(json!({"key": key, "leases": leases, "count": count}))
    }

    /// One lease by id (active or not).
    pub fn get(&self, lease_id: &str) -> Result<Option<Value>> {
        let now = now_epoch();
        self.db
            .with(|conn| Ok(Self::get_lease(conn, lease_id)?.map(|l| l.to_json(now))))
    }

    /// List leases, newest first, with optional filters.
    pub fn list(
        &self,
        owner: Option<&str>,
        key_prefix: Option<&str>,
        active_only: bool,
        limit: Option<u64>,
    ) -> Result<Value> {
        let now = now_epoch();
        let limit = limit.unwrap_or(200).min(1000) as i64;
        let owner_filter = owner.map(str::to_string);
        let prefix_filter = key_prefix.map(str::to_string);
        let leases: Vec<Value> = self.db.with(|conn| {
            // All filtering and the LIMIT happen in SQL so a list call never loads the
            // whole table into memory (security review advisory).
            let sql = format!(
                "SELECT {SELECT_COLUMNS} FROM leases
                 WHERE (?1 IS NULL OR owner = ?1)
                   AND (?2 IS NULL OR substr(key, 1, length(?2)) = ?2)
                   AND (?3 = 0 OR (released_at IS NULL AND expires_at > ?4))
                 ORDER BY created_at DESC, id
                 LIMIT ?5"
            );
            let mut stmt = conn.prepare(&sql)?;
            let iter = stmt.query_map(
                params![owner_filter, prefix_filter, active_only as i64, now, limit],
                row_to_lease,
            )?;
            let mut out = Vec::new();
            for row in iter {
                let lease = row?;
                out.push(lease.to_json(now));
            }
            Ok(out)
        })?;
        let count = leases.len();
        Ok(json!({"leases": leases, "count": count, "active_only": active_only}))
    }

    /// Delete expired/released rows older than [`RETENTION_SECONDS`].
    pub fn prune(&self) -> Result<usize> {
        let cutoff = now_epoch() - RETENTION_SECONDS;
        self.db.with(|conn| {
            let deleted = conn.execute(
                "DELETE FROM leases
                 WHERE (released_at IS NOT NULL AND released_at < ?1)
                    OR (released_at IS NULL AND expires_at < ?1)",
                params![cutoff],
            )?;
            Ok(deleted)
        })
    }
}
