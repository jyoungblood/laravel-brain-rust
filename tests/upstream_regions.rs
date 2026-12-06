use laravel_brain::{graph::Scan, scan};
use serde_json::Value;
use std::fs;
fn group(body: &str, enabled: Option<bool>) -> Scan {
    let p = group_fixture(body, enabled);
    scan(p.path()).unwrap()
}
fn group_fixture(body: &str, enabled: Option<bool>) -> tempfile::TempDir {
    let p = tempfile::tempdir().unwrap();
    fs::create_dir(p.path().join("src")).unwrap();
    fs::write(p.path().join("Cargo.toml"),format!("[package]\nname='region-parity'\nversion='0.1.0'\nedition='2024'\n[dependencies]\nlaravel-rust='=0.2.0'\n{}",enabled.map(|v|format!("[package.metadata.laravel-brain.job-groups]\nenabled={v}\n")).unwrap_or_default())).unwrap();
    fs::write(p.path().join("src/lib.rs"),format!("pub mod jobs{{#[derive(laravel::queue::Queueable)]pub struct ChargeOrder;#[derive(laravel::queue::Queueable)]pub struct NotifyWarehouse;#[derive(laravel::queue::Queueable)]pub struct ReindexOrder;}}pub async fn handle(){{{body}}}")).unwrap();
    p
}
fn regions<'a>(s: &'a Scan, job: &str) -> Vec<&'a Value> {
    s.graph
        .nodes
        .iter()
        .find(|n| n.id == format!("type::crate::jobs::{job}"))
        .unwrap()
        .data["regions"]
        .as_array()
        .into_iter()
        .flatten()
        .collect()
}
fn region<'a>(s: &'a Scan, job: &str, kind: &str) -> &'a Value {
    regions(s, job)
        .into_iter()
        .find(|r| r["kind"] == kind)
        .unwrap()
}
const CHAIN: &str = "laravel::queue::chain((crate::jobs::ChargeOrder,crate::jobs::NotifyWarehouse)).dispatch().await?;";
const BATCH: &str = "laravel::db::transaction(async |_|{laravel::queue::batch((crate::jobs::ReindexOrder,crate::jobs::NotifyWarehouse)).dispatch().await?;Ok(())}).await?;";
// Upstream: GraphBuilderRegionsTest.php | numbers the members of a chain by the order they run in
#[test]
fn chain_positions_match_execution_order() {
    let s = group(CHAIN, None);
    assert_eq!(region(&s, "ChargeOrder", "chain")["position"], 0);
    assert_eq!(region(&s, "NotifyWarehouse", "chain")["position"], 1);
}
// Upstream: GraphBuilderRegionsTest.php | gives both members of a chain the same region id
// Port: Rust span IDs encode caller and source line/column instead of PHP caller#chain ordinal.
#[test]
fn chain_identity_is_shared_and_owned() {
    let s = group(CHAIN, None);
    let a = region(&s, "ChargeOrder", "chain");
    assert_eq!(a["id"], region(&s, "NotifyWarehouse", "chain")["id"]);
    assert!(a["id"].as_str().unwrap().starts_with("crate::handle:"));
    assert_eq!(a["owner"], "fn::crate::handle");
}
// Upstream: GraphBuilderRegionsTest.php | leaves the members of a batch unnumbered, because a batch states no order
#[test]
fn batch_members_have_no_position() {
    let s = group(BATCH, None);
    assert!(region(&s, "ReindexOrder", "batch")["position"].is_null());
}
// Upstream: GraphBuilderRegionsTest.php | keeps a job in the transaction it was batched inside as well as in the batch
#[test]
fn batch_and_transaction_are_separate_boundaries() {
    let s = group(BATCH, None);
    assert_ne!(
        region(&s, "ReindexOrder", "batch")["id"],
        region(&s, "ReindexOrder", "transaction")["id"]
    );
}
// Upstream: GraphBuilderRegionsTest.php | draws the compensation path as a region of its own kind
// Port: Explicit native rollback followed by compensation in the same Result arm/block.
#[test]
fn compensation_jobs_are_outside_the_transaction() {
    let s = group(
        "let tx=laravel::db::begin().await?;laravel::queue::dispatch(crate::jobs::ChargeOrder).await?;tx.rollback().await?;laravel::queue::dispatch(crate::jobs::NotifyWarehouse).await?;",
        None,
    );
    assert_eq!(
        regions(&s, "ChargeOrder")
            .iter()
            .map(|r| r["kind"].as_str().unwrap())
            .collect::<Vec<_>>(),
        vec!["transaction"]
    );
    assert_eq!(
        regions(&s, "NotifyWarehouse")
            .iter()
            .map(|r| r["kind"].as_str().unwrap())
            .collect::<Vec<_>>(),
        vec!["rollback"]
    );
}
// Upstream: GraphBuilderRegionsTest.php | calls a span a rollback once anything in it ran after the rollback
#[test]
fn rollback_wins_for_same_job_same_span() {
    let s = group(
        "let tx=laravel::db::begin().await?;laravel::queue::dispatch(crate::jobs::ReindexOrder).await?;tx.rollback().await?;laravel::queue::dispatch(crate::jobs::ReindexOrder).await?;",
        None,
    );
    let rs = regions(&s, "ReindexOrder");
    assert_eq!(rs.len(), 1);
    assert_eq!(rs[0]["kind"], "rollback");
}
// Upstream: GraphBuilderRegionsTest.php | keeps every region a job was reached through, not just the first
#[test]
fn distinct_calls_keep_distinct_regions() {
    let s = group(
        &format!(
            "{CHAIN}laravel::db::transaction(async |_|{{laravel::queue::dispatch(crate::jobs::ChargeOrder).await?;Ok(())}}).await?;"
        ),
        None,
    );
    assert_ne!(
        region(&s, "ChargeOrder", "chain")["id"],
        region(&s, "ChargeOrder", "transaction")["id"]
    );
}
// Upstream: GraphBuilderRegionsTest.php | counts the place of a chain member the graph does not hold, so the rest keep their order
#[test]
fn graph_subset_does_not_renumber_chain() {
    let s = group(
        "laravel::queue::chain((crate::jobs::ReindexOrder,crate::jobs::ChargeOrder,crate::jobs::NotifyWarehouse)).dispatch().await?;",
        None,
    );
    let ids = std::collections::BTreeSet::from([
        "fn::crate::handle".into(),
        "type::crate::jobs::ChargeOrder".into(),
        "type::crate::jobs::NotifyWarehouse".into(),
    ]);
    let subset = s.graph.subset(&ids);
    for (job, position) in [("ChargeOrder", 1), ("NotifyWarehouse", 2)] {
        let node = subset
            .nodes
            .iter()
            .find(|n| n.id == format!("type::crate::jobs::{job}"))
            .unwrap();
        assert_eq!(node.data["regions"][0]["position"], position);
    }
}
// Upstream: GraphBuilderRegionsTest.php | counts the place of a chain entry it could not name, end to end
#[test]
fn unknown_chain_slot_preserves_following_position() {
    let s = group(
        "laravel::queue::chain((unknown_job,crate::jobs::NotifyWarehouse)).dispatch().await?;",
        None,
    );
    assert_eq!(region(&s, "NotifyWarehouse", "chain")["position"], 1);
    assert!(
        s.diagnostics
            .iter()
            .any(|d| d["code"] == "unresolved_dispatch")
    );
}
// Upstream: GraphBuilderRegionsTest.php | does not stamp a region twice when the same group is stamped again
// Port: Scan, persist, and replay cached facts; internal PHP stamp method is not exposed.
#[test]
fn persisted_region_is_not_duplicated_on_replay() {
    let p = group_fixture(CHAIN, None);
    let snapshot = p.path().join("graph.json");
    let source_path = p.path().join("src/lib.rs");
    let original = fs::read_to_string(&source_path).unwrap();
    fs::write(&source_path, format!("{original}\nmod unrelated;")).unwrap();
    let unrelated_path = p.path().join("src/unrelated.rs");
    fs::write(&unrelated_path, "pub fn value() -> i32 { 0 }").unwrap();
    let first = laravel_brain::store::rescan(p.path(), &snapshot).unwrap();
    let expected = region(&first, "ChargeOrder", "chain").clone();
    for value in [1, 2] {
        // Change an unrelated body: forces graph reconstruction with the persisted
        // handle TraceFacts instead of the unchanged-snapshot shortcut.
        fs::write(
            &unrelated_path,
            format!("pub fn value() -> i32 {{ {value} }}"),
        )
        .unwrap();
        let replayed = laravel_brain::store::rescan(p.path(), &snapshot).unwrap();
        assert_ne!(replayed.manifest["analysis"]["mode"], "unchanged");
        assert!(
            replayed.manifest["analysis"]["reusedFunctions"]
                .as_u64()
                .unwrap()
                > 0
        );
        assert_eq!(regions(&replayed, "ChargeOrder"), vec![&expected]);
        assert_eq!(regions(&replayed, "NotifyWarehouse").len(), 1);
        let loaded = laravel_brain::store::load_for_project(&snapshot, p.path()).unwrap();
        assert_eq!(regions(&loaded, "ChargeOrder"), vec![&expected]);
        let cold = scan(p.path()).unwrap();
        assert_eq!(replayed.graph.nodes, cold.graph.nodes);
        assert_eq!(replayed.graph.edges, cold.graph.edges);
        let facts = &loaded.analysis_cache.as_ref().unwrap().functions["crate::handle"].trace;
        assert_eq!(
            facts
                .regions
                .values()
                .filter(|(kind, _)| kind == "chain")
                .count(),
            1
        );
    }
}
// Upstream: GraphBuilderRegionsTest.php | draws the transaction when chain and batch detection is switched off
#[test]
fn group_switch_does_not_disable_transaction() {
    let s = group(BATCH, Some(false));
    assert_eq!(
        regions(&s, "ReindexOrder")
            .iter()
            .map(|r| r["kind"].as_str().unwrap())
            .collect::<Vec<_>>(),
        vec!["transaction"]
    );
}
// Upstream: GraphBuilderRegionsTest.php | draws the batch when detection is left on, on the same method
#[test]
fn default_keeps_transaction_and_batch() {
    let s = group(BATCH, None);
    let mut kinds = regions(&s, "ReindexOrder")
        .iter()
        .map(|r| r["kind"].as_str().unwrap())
        .collect::<Vec<_>>();
    kinds.sort();
    assert_eq!(kinds, vec!["batch", "transaction"]);
}
