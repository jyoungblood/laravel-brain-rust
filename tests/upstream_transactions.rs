use laravel_brain::{graph::Scan, scan};
use serde_json::Value;
use std::fs;
fn analyze(body: &str, config: &str) -> Scan {
    let p = tempfile::tempdir().unwrap();
    fs::create_dir(p.path().join("src")).unwrap();
    fs::write(p.path().join("Cargo.toml"),format!("[package]\nname='transaction-parity'\nversion='0.1.0'\nedition='2024'\n[dependencies]\nlaravel-rust='=0.2.0'\n{config}")).unwrap();
    fs::write(p.path().join("src/lib.rs"),format!("pub fn write_ledger(){{}} pub fn afterwards(){{}} pub fn notify_failure(){{}}pub async fn handle(){{{body}}}")).unwrap();
    scan(p.path()).unwrap()
}
fn data<'a>(s: &'a Scan, name: &str) -> &'a Value {
    &s.graph
        .nodes
        .iter()
        .find(|n| n.id == format!("fn::crate::{name}"))
        .unwrap()
        .data
}
fn has(s: &Scan, name: &str, kind: &str) -> bool {
    data(s, name)["regions"]
        .as_array()
        .is_some_and(|rs| rs.iter().any(|r| r["kind"] == kind))
}
// Upstream: TransactionScopesTest.php | puts the body of a closure transaction inside the span
// Upstream: TransactionSpanReachesTheNodeTest.php | carries the span identity from a controller hop onto its edge
// Upstream: TransactionScopeStampingTest.php | marks a node with the span it was reached from
// Port: Rust records provenance in cached trace region membership and stamps graph nodes at publication.
#[test]
fn closure_transaction_carries_identified_span() {
    let s = analyze(
        "laravel::db::transaction(async |_| {write_ledger();Ok(())}).await?;",
        "",
    );
    assert!(has(&s, "write_ledger", "transaction"));
    assert_eq!(data(&s, "write_ledger")["inTransaction"], true);
    let region = &data(&s, "write_ledger")["regions"][0];
    assert!(!region["id"].as_str().unwrap().is_empty());
    assert_eq!(region["owner"], "fn::crate::handle");
    let facts = &s.analysis_cache.as_ref().unwrap().functions["crate::handle"].trace;
    assert!(
        facts
            .edges
            .iter()
            .any(|e| e.target == "fn::crate::write_ledger")
    );
    assert!(
        facts
            .regions
            .values()
            .any(|(_, members)| members.contains(&"fn::crate::write_ledger".into()))
    );
}
// Upstream: TransactionScopesTest.php | reads an arrow function the same way
#[test]
fn expression_callback_has_span() {
    let s = analyze(
        "laravel::db::transaction(async |_| write_ledger()).await?;",
        "",
    );
    assert!(has(&s, "write_ledger", "transaction"));
}
// Upstream: TransactionScopesTest.php | follows a transaction opened on a named connection
#[test]
fn named_connection_transaction_has_span() {
    let s = analyze(
        "laravel::db::connection(\"tenant\").transaction(async |_| {write_ledger();Ok(())}).await?;",
        "",
    );
    assert!(has(&s, "write_ledger", "transaction"));
}
// Upstream: TransactionScopesTest.php | takes the statements between beginTransaction and commit
// Upstream: TransactionSpanReachesTheNodeTest.php | leaves a hop outside the transaction with neither the flag nor an id
// Port: Rust transaction handles own commit/rollback; global beginTransaction/commit facade is not used.
#[test]
fn manual_commit_ends_span() {
    let s = analyze(
        "let tx=laravel::db::begin().await?;write_ledger();tx.commit().await?;afterwards();",
        "",
    );
    assert!(has(&s, "write_ledger", "transaction"));
    assert!(!has(&s, "afterwards", "transaction"));
    assert_ne!(data(&s, "afterwards")["inTransaction"], true);
    assert!(
        data(&s, "afterwards")["regions"]
            .as_array()
            .is_none_or(|r| r.is_empty())
    );
}
// Upstream: TransactionScopesTest.php | closes the span at a rollback as well as at a commit
#[test]
fn rollback_ends_transaction() {
    let s = analyze(
        "let tx=laravel::db::begin().await?;write_ledger();tx.rollback().await?;afterwards();",
        "",
    );
    assert!(has(&s, "write_ledger", "transaction"));
    assert!(!has(&s, "afterwards", "transaction"));
}
// Upstream: TransactionScopesTest.php | marks a catch block that rolls back as the compensation path
// Port: Rust handles failure in a Result arm, followed by explicit rollback and compensation.
#[test]
fn failure_arm_has_compensation_span() {
    let s = analyze(
        "match work().await {Ok(())=>{},Err(e)=>{let tx=laravel::db::begin().await?;write_ledger();tx.rollback().await?;notify_failure();}}",
        "",
    );
    assert!(has(&s, "notify_failure", "rollback"));
    assert!(!has(&s, "write_ledger", "rollback"));
    assert_eq!(data(&s, "notify_failure")["inRollback"], true);
}
// Upstream: TransactionScopesTest.php | does not treat some other object's transaction() as a database one
#[test]
fn unrelated_transaction_method_is_not_database() {
    let s = analyze("ledger_service.transaction(async |_| write_ledger());", "");
    assert!(!has(&s, "write_ledger", "transaction"));
}
// Upstream: TransactionScopesTest.php | leaves a method with no transaction entirely unmarked
#[test]
fn no_transaction_has_no_span() {
    let s = analyze("write_ledger();", "");
    assert!(
        s.graph
            .nodes
            .iter()
            .all(|n| n.data["regions"].as_array().is_none_or(|r| r.is_empty()))
    );
}
// Upstream: TransactionScopesTest.php | does not run a span past the end of the block that opened it
#[test]
fn manual_span_ends_with_its_lexical_block() {
    let s = analyze(
        "if flag {let tx=laravel::db::begin().await?;write_ledger();}afterwards();",
        "",
    );
    assert!(has(&s, "write_ledger", "transaction"));
    assert!(!has(&s, "afterwards", "transaction"));
}
// Upstream: TransactionSpanReachesTheNodeTest.php | stamps that identity onto the node the builder makes
#[test]
fn every_transaction_flag_has_matching_identity() {
    let s = analyze(
        "laravel::db::transaction(async |_|{write_ledger();Ok(())}).await?;let tx=laravel::db::begin().await?;tx.rollback().await?;notify_failure();",
        "",
    );
    let flagged: Vec<_> = s
        .graph
        .nodes
        .iter()
        .filter(|n| n.data["inTransaction"] == true || n.data["inRollback"] == true)
        .collect();
    assert!(!flagged.is_empty());
    for n in flagged {
        assert!(n.data["regions"].as_array().unwrap().iter().any(|r| {
            ["transaction", "rollback"].contains(&r["kind"].as_str().unwrap())
                && !r["id"].as_str().unwrap().is_empty()
        }));
    }
}
// Upstream: TransactionSpanReachesTheNodeTest.php | reads no spans at all when the detector is switched off
#[test]
fn disabled_transactions_keep_calls_without_spans() {
    let s = analyze(
        "laravel::db::transaction(async |_|{write_ledger();Ok(())}).await?;let tx=laravel::db::begin().await?;tx.rollback().await?;notify_failure();",
        "[package.metadata.laravel-brain.transactions]\nenabled=false\n",
    );
    assert!(
        s.graph
            .edges
            .iter()
            .any(|e| e.target == "fn::crate::write_ledger")
    );
    assert!(
        s.graph
            .nodes
            .iter()
            .all(|n| n.data["regions"].as_array().is_none_or(|r| r.is_empty()))
    );
}
// Upstream: TransactionScopeStampingTest.php | does not dress a node in a rollback flag belonging to another span
// Upstream: TransactionScopeStampingTest.php | reads the same whichever span reached the node first
#[test]
fn transaction_and_rollback_identities_do_not_cross() {
    for body in [
        "{let tx=laravel::db::begin().await?;tx.rollback().await?;write_ledger();}laravel::db::transaction(async |_|{write_ledger();Ok(())}).await?;",
        "laravel::db::transaction(async |_|{write_ledger();Ok(())}).await?;{let tx=laravel::db::begin().await?;tx.rollback().await?;write_ledger();}",
    ] {
        let s = analyze(body, "");
        let rs = data(&s, "write_ledger")["regions"].as_array().unwrap();
        assert_eq!(rs.len(), 2);
        assert_ne!(rs[0]["id"], rs[1]["id"]);
        assert!(has(&s, "write_ledger", "transaction"));
        assert!(has(&s, "write_ledger", "rollback"));
        assert_eq!(data(&s, "write_ledger")["inRollback"], true);
    }
}
