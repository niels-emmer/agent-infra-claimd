//! MCP dispatch-layer integration tests (real SQLite, no mocks).

use agent_infra_kit::sqlite::Db;
use claimd::server::ClaimdServer;
use claimd::store::Store;
use rmcp::model::CallToolResult;
use serde_json::{json, Map, Value};
use std::collections::BTreeSet;
use std::sync::Arc;

fn server() -> (ClaimdServer, tempfile::TempDir) {
    let dir = tempfile::tempdir().expect("tempdir");
    let db = Db::open(dir.path().join("claimd.db")).expect("open db");
    let store = Arc::new(Store::new(db).expect("store"));
    (ClaimdServer::new(store), dir)
}

fn as_args(v: Value) -> Map<String, Value> {
    v.as_object().cloned().unwrap_or_default()
}

fn structured(result: CallToolResult) -> Value {
    result
        .structured_content
        .unwrap_or_else(|| json!({"error": "no structured content"}))
}

#[test]
fn tool_defs_cover_the_public_surface() {
    let names: BTreeSet<String> = ClaimdServer::tool_defs()
        .iter()
        .map(|t| t.name.to_string())
        .collect();
    let expected: BTreeSet<String> = [
        "help",
        "claim",
        "renew",
        "release",
        "who",
        "list_leases",
        "await_claim",
    ]
    .iter()
    .map(|s| s.to_string())
    .collect();
    assert_eq!(names, expected);
}

#[tokio::test]
async fn dispatch_help_claim_conflict_release() {
    let (server, _dir) = server();

    let help = structured(server.dispatch("help", &as_args(json!({}))).await);
    assert!(help["help"].as_str().unwrap_or("").contains("claimd"));

    let claim = structured(
        server
            .dispatch(
                "claim",
                &as_args(
                    json!({"key": "repo:~/repositories/demo", "owner": "alice", "reason": "edit"}),
                ),
            )
            .await,
    );
    assert_eq!(claim["granted"], true);
    let lease_id = claim["lease"]["id"].as_str().unwrap().to_string();

    let conflict = structured(
        server
            .dispatch(
                "claim",
                &as_args(json!({"key": "repo:~/repositories/demo", "owner": "bob"})),
            )
            .await,
    );
    assert_eq!(conflict["granted"], false);
    assert_eq!(conflict["conflicts"][0]["owner"], "alice");

    let who = structured(
        server
            .dispatch("who", &as_args(json!({"key": "repo:~/repositories/demo"})))
            .await,
    );
    assert_eq!(who["count"], 1);

    let renewed = structured(
        server
            .dispatch(
                "renew",
                &as_args(json!({"lease_id": lease_id, "owner": "alice", "ttl_seconds": 120})),
            )
            .await,
    );
    assert_eq!(renewed["renewed"], true);

    let listed = structured(server.dispatch("list_leases", &as_args(json!({}))).await);
    assert_eq!(listed["count"], 1);

    let released = structured(
        server
            .dispatch(
                "release",
                &as_args(json!({"lease_id": lease_id, "owner": "alice"})),
            )
            .await,
    );
    assert_eq!(released["released"], true);
    assert_eq!(released["lease"]["active"], false);
}

#[tokio::test]
async fn dispatch_unknown_tool_and_bad_args_are_structured_errors() {
    let (server, _dir) = server();
    let unknown = server.dispatch("nope", &as_args(json!({}))).await;
    assert_eq!(unknown.is_error, Some(true));
    let unknown_json = structured(unknown);
    assert!(unknown_json["error"]
        .as_str()
        .unwrap_or("")
        .contains("unknown tool"));

    let bad = structured(
        server
            .dispatch("claim", &as_args(json!({"owner": "alice"})))
            .await,
    );
    assert!(bad["error"].as_str().unwrap_or("").contains("key"));

    let bad_ttl = structured(
        server
            .dispatch(
                "claim",
                &as_args(json!({"key": "repo:ok", "owner": "alice", "ttl_seconds": 3})),
            )
            .await,
    );
    assert!(bad_ttl["error"]
        .as_str()
        .unwrap_or("")
        .contains("ttl_seconds"));
}

#[tokio::test]
async fn await_claim_times_out_while_busy() {
    let (server, _dir) = server();
    let _first = structured(
        server
            .dispatch(
                "claim",
                &as_args(json!({"key": "stack:homeserver:demo", "owner": "alice"})),
            )
            .await,
    );
    let result = structured(
        server
            .dispatch(
                "await_claim",
                &as_args(
                    json!({"key": "stack:homeserver:demo", "owner": "bob", "wait_seconds": 1}),
                ),
            )
            .await,
    );
    assert_eq!(result["granted"], false);
    assert_eq!(result["timed_out"], true);
}
