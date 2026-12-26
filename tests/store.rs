//! Lease-store integration tests against a real SQLite database (no mocks).

use agent_infra_kit::sqlite::Db;
use claimd::store::{Store, MAX_TTL_SECONDS, MIN_TTL_SECONDS};
use rusqlite::params;
use serde_json::Value;
use std::time::{SystemTime, UNIX_EPOCH};

fn new_store() -> (Store, tempfile::TempDir) {
    let dir = tempfile::tempdir().expect("tempdir");
    let db = Db::open(dir.path().join("claimd.db")).expect("open db");
    (Store::new(db).expect("store"), dir)
}

fn lease_id(v: &Value) -> String {
    v["lease"]["id"]
        .as_str()
        .expect("lease id in claim result")
        .to_string()
}

fn now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_secs() as i64
}

#[test]
fn exclusive_claim_grants_and_blocks_other_owner() {
    let (store, _dir) = new_store();
    let first = store
        .claim("repo:demo", "alice", Some("edit"), "exclusive", None)
        .unwrap();
    assert_eq!(first["granted"], true);
    assert_eq!(first["lease"]["owner"], "alice");
    assert_eq!(first["lease"]["mode"], "exclusive");

    let second = store
        .claim("repo:demo", "bob", Some("also edit"), "exclusive", None)
        .unwrap();
    assert_eq!(second["granted"], false);
    let conflicts = second["conflicts"].as_array().expect("conflicts");
    assert_eq!(conflicts.len(), 1);
    assert_eq!(conflicts[0]["owner"], "alice");
}

#[test]
fn shared_leases_coexist_but_block_exclusive() {
    let (store, _dir) = new_store();
    let a = store
        .claim("stack:homeserver:demo", "alice", None, "shared", None)
        .unwrap();
    assert_eq!(a["granted"], true);
    let b = store
        .claim("stack:homeserver:demo", "bob", None, "shared", None)
        .unwrap();
    assert_eq!(b["granted"], true);
    let c = store
        .claim("stack:homeserver:demo", "carol", None, "exclusive", None)
        .unwrap();
    assert_eq!(c["granted"], false);
    assert_eq!(c["conflicts"].as_array().unwrap().len(), 2);

    // Exclusive first blocks any shared claim.
    let ex = store
        .claim("port:homeserver:3456", "carol", None, "exclusive", None)
        .unwrap();
    assert_eq!(ex["granted"], true);
    let sh = store
        .claim("port:homeserver:3456", "dave", None, "shared", None)
        .unwrap();
    assert_eq!(sh["granted"], false);
}

#[test]
fn release_frees_the_key_and_is_idempotent_for_the_owner() {
    let (store, _dir) = new_store();
    let claim = store
        .claim("device:cyd4agents", "alice", None, "exclusive", None)
        .unwrap();
    let id = lease_id(&claim);
    assert!(store.release(&id, "bob").is_err());
    let released = store.release(&id, "alice").unwrap();
    assert_eq!(released["released"], true);
    assert_eq!(released["lease"]["active"], false);

    let again = store.release(&id, "alice").unwrap();
    assert_eq!(again["already_released"], true);

    let next = store
        .claim("device:cyd4agents", "bob", None, "exclusive", None)
        .unwrap();
    assert_eq!(next["granted"], true);
}

#[test]
fn renew_extends_and_requires_the_owner() {
    let (store, _dir) = new_store();
    let claim = store
        .claim("branch:demo:main", "alice", None, "exclusive", Some(60))
        .unwrap();
    let id = lease_id(&claim);
    let before = claim["lease"]["expires_at"].as_i64().unwrap();

    assert!(store.renew(&id, "bob", Some(120)).is_err());
    let renewed = store.renew(&id, "alice", Some(120)).unwrap();
    assert_eq!(renewed["renewed"], true);
    let after = renewed["lease"]["expires_at"].as_i64().unwrap();
    assert!(after > before, "renew should push expires_at out");
    assert_eq!(renewed["lease"]["ttl_seconds"], 120);

    // An expired lease cannot be renewed.
    store
        .db()
        .with(|conn| {
            conn.execute(
                "UPDATE leases SET expires_at = ?1 WHERE id = ?2",
                params![now() - 5, id],
            )?;
            Ok(())
        })
        .unwrap();
    assert!(store.renew(&id, "alice", None).is_err());
}

#[test]
fn expired_lease_does_not_block_a_new_claim() {
    let (store, _dir) = new_store();
    let claim = store
        .claim("db:test", "alice", None, "exclusive", Some(MIN_TTL_SECONDS))
        .unwrap();
    let id = lease_id(&claim);
    store
        .db()
        .with(|conn| {
            conn.execute(
                "UPDATE leases SET expires_at = ?1 WHERE id = ?2",
                params![now() - 1, id],
            )?;
            Ok(())
        })
        .unwrap();

    let who = store.who("db:test").unwrap();
    assert_eq!(who["count"], 0);

    let other = store
        .claim("db:test", "bob", None, "exclusive", None)
        .unwrap();
    assert_eq!(other["granted"], true);
}

#[test]
fn rejects_invalid_input() {
    let (store, _dir) = new_store();
    assert!(store.claim("", "alice", None, "exclusive", None).is_err());
    assert!(store
        .claim("has space", "alice", None, "exclusive", None)
        .is_err());
    assert!(store.claim("repo:ok", "", None, "exclusive", None).is_err());
    assert!(store
        .claim("repo:ok", "alice", None, "weird", None)
        .is_err());
    assert!(store
        .claim("repo:ok", "alice", None, "exclusive", Some(1))
        .is_err());
    assert!(store
        .claim(
            "repo:ok",
            "alice",
            None,
            "exclusive",
            Some(MAX_TTL_SECONDS + 1)
        )
        .is_err());
    let long = "x".repeat(201);
    assert!(store
        .claim(&long, "alice", None, "exclusive", None)
        .is_err());
}

#[test]
fn leases_persist_across_reopen() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("persist.db");
    {
        let db = Db::open(&path).unwrap();
        let store = Store::new(db).unwrap();
        let claim = store
            .claim("repo:persist", "alice", None, "exclusive", None)
            .unwrap();
        assert_eq!(claim["granted"], true);
    }
    let db = Db::open(&path).unwrap();
    let store = Store::new(db).unwrap();
    let blocked = store
        .claim("repo:persist", "bob", None, "exclusive", None)
        .unwrap();
    assert_eq!(blocked["granted"], false);
    assert_eq!(blocked["conflicts"][0]["owner"], "alice");
    assert!(store.db().integrity_check().is_ok());
}

#[test]
fn list_filters_and_limit() {
    let (store, _dir) = new_store();
    store
        .claim("repo:a", "alice", None, "exclusive", None)
        .unwrap();
    store
        .claim("repo:b", "bob", None, "exclusive", None)
        .unwrap();
    store
        .claim("port:c", "alice", None, "exclusive", None)
        .unwrap();

    let all = store.list(None, None, true, None).unwrap();
    assert_eq!(all["count"], 3);
    let alice = store.list(Some("alice"), None, true, None).unwrap();
    assert_eq!(alice["count"], 2);
    let repo_prefix = store.list(None, Some("repo:"), true, None).unwrap();
    assert_eq!(repo_prefix["count"], 2);
    let limited = store.list(None, None, true, Some(1)).unwrap();
    assert_eq!(limited["count"], 1);
    let who = store.who("repo:a").unwrap();
    assert_eq!(who["count"], 1);
}
