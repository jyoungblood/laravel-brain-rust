use laravel_brain::{
    graph::{Graph, Scan},
    intelligence, mcp, store,
};
use serde_json::json;
use std::{collections::BTreeMap, fs};
fn snapshot(ids: &[&str]) -> Scan {
    Scan {
        analysis_cache: None,
        manifest: json!({"project":"fixture","tabs":[]}),
        graph: Graph::new("fixture", "now"),
        tabs: ids
            .iter()
            .map(|id| (id.to_string(), Graph::new("fixture", "now")))
            .collect(),
        diagnostics: vec![],
        capabilities: json!({}),
        sources: BTreeMap::new(),
    }
}
// Upstream: FileGraphStoreTest.php | drops a stored subgraph the scan no longer wrote
// Port: Replacing the atomic JSON snapshot replaces its complete tab set; no orphan split files are read.
#[test]
fn prune_removed() {
    let r = tempfile::tempdir().unwrap();
    let p = r.path().join("graph.json");
    store::save(&p, &mut snapshot(&["users", "orders"])).unwrap();
    store::save(&p, &mut snapshot(&["users"])).unwrap();
    let s = store::load(&p).unwrap();
    assert_eq!(s.tabs.len(), 1);
    assert!(s.tabs.contains_key("users"));
    assert!(!s.tabs.contains_key("orders"));
}
// Upstream: FileGraphStoreTest.php | keeps every subgraph the scan wrote
#[test]
fn keep_written() {
    let r = tempfile::tempdir().unwrap();
    let p = r.path().join("graph.json");
    store::save(&p, &mut snapshot(&["users", "orders", "post-orders"])).unwrap();
    assert_eq!(store::load(&p).unwrap().tabs.len(), 3);
}
// Upstream: FileGraphStoreTest.php | never prunes the manifest
#[test]
fn keep_manifest() {
    let r = tempfile::tempdir().unwrap();
    let p = r.path().join("graph.json");
    store::save(&p, &mut snapshot(&["users"])).unwrap();
    store::save(&p, &mut snapshot(&[])).unwrap();
    let s = store::load(&p).unwrap();
    assert!(s.tabs.is_empty());
    assert_eq!(s.manifest["project"], "fixture");
    assert_eq!(s.manifest["tabs"], json!([]));
}
// Upstream: FileGraphStoreTest.php | is a no-op on a store that holds nothing yet
// Port: Empty whole-snapshot publication has no stale per-tab files to prune.
#[test]
fn empty_store() {
    let r = tempfile::tempdir().unwrap();
    let p = r.path().join("graph.json");
    store::save(&p, &mut snapshot(&[])).unwrap();
    assert!(store::load(&p).unwrap().tabs.is_empty());
}
// Upstream: FileGraphStoreTest.php | leaves a subgraph whose id was written again under a new scan
#[test]
fn replace_same_tab() {
    let r = tempfile::tempdir().unwrap();
    let p = r.path().join("graph.json");
    store::save(&p, &mut snapshot(&["users"])).unwrap();
    let mut s = snapshot(&["users"]);
    s.tabs
        .get_mut("users")
        .unwrap()
        .node("n1", "service", "new", json!({}));
    store::save(&p, &mut s).unwrap();
    let s = store::load(&p).unwrap();
    assert_eq!(s.tabs["users"].nodes.len(), 1);
    assert_eq!(s.tabs["users"].nodes[0].id, "n1");
}
// Upstream: MergedGraphTest.php | merges split graph files, de-duplicating shared nodes and edges
// Port: Full graph is retained alongside tabs in one atomic snapshot; callers receive the same deduplicated union.
#[test]
fn merged_graph_unique() {
    let r = tempfile::tempdir().unwrap();
    let p = r.path().join("graph.json");
    let mut s = snapshot(&["a", "b"]);
    s.graph.meta["root"] = json!(r.path().canonicalize().unwrap());
    for id in ["a", "shared", "b", "shared"] {
        s.graph.node(id, "service", id, json!({}));
    }
    s.graph.edge("a", "shared", "calls", "call");
    s.graph.edge("a", "shared", "calls", "call");
    s.graph.edge("b", "shared", "calls", "call");
    s.graph.normalize();
    for (id, g) in &mut s.tabs {
        *g = s.graph.subset(&[id.clone(), "shared".into()].into());
    }
    store::save(&p, &mut s).unwrap();
    let g = mcp::tool(r.path(), &p, "brain_get_graph", &json!({})).unwrap();
    assert_eq!(g["nodes"].as_array().unwrap().len(), 3);
    assert_eq!(g["edges"].as_array().unwrap().len(), 2);
    assert_eq!(g["meta"]["project"], "fixture");
    assert_eq!(g["meta"]["nodeCount"], 3);
}
// Upstream: MergedGraphTest.php | ignores the manifest and any stale .graph-all.json
#[test]
fn merged_ignores_stale() {
    let r = tempfile::tempdir().unwrap();
    let p = r.path().join("graph.json");
    let mut s = snapshot(&[]);
    s.graph.meta["root"] = json!(r.path().canonicalize().unwrap());
    s.graph.node("current", "service", "current", json!({}));
    store::save(&p, &mut s).unwrap();
    fs::write(
        r.path().join(".graph-all.json"),
        r#"{"nodes":[{"id":"stale"}]}"#,
    )
    .unwrap();
    fs::write(
        r.path().join(".manifest.json"),
        r#"{"nodes":[{"id":"manifest"}]}"#,
    )
    .unwrap();
    let g = mcp::tool(r.path(), &p, "brain_get_graph", &json!({})).unwrap();
    assert_eq!(g["nodes"].as_array().unwrap().len(), 1);
    assert_eq!(g["nodes"][0]["id"], "current");
}
// Upstream: MergedGraphTest.php | throws when no scan data is present
#[test]
fn missing_scan() {
    let r = tempfile::tempdir().unwrap();
    assert!(
        mcp::tool(
            r.path(),
            &r.path().join("missing.json"),
            "brain_get_graph",
            &json!({})
        )
        .is_err()
    );
}
// Upstream: GetFileHistoryToolTest.php | resolves a node id to its file path
#[test]
fn history_resolve() {
    let mut g = Graph::new("test", "now");
    g.node("n", "service", "n", json!({"file":"src/service.rs"}));
    assert_eq!(mcp::resolve_file_path(&g, "n"), Some("src/service.rs"));
}
// Upstream: GetFileHistoryToolTest.php | returns null for an unknown node id
#[test]
fn history_unknown() {
    let mut g = Graph::new("test", "now");
    g.node("n", "service", "n", json!({"file":"src/service.rs"}));
    assert_eq!(mcp::resolve_file_path(&g, "absent"), None);
}
// Upstream: GetFileHistoryToolTest.php | returns null when the node has no file in its data
#[test]
fn history_missing_file() {
    let mut g = Graph::new("test", "now");
    g.node("n", "service", "n", json!({}));
    assert_eq!(mcp::resolve_file_path(&g, "n"), None);
}
// Upstream: GetFileHistoryToolTest.php | returns null when the node has no data at all
#[test]
fn history_missing_data() {
    let g: Graph = serde_json::from_value(
        json!({"meta":{},"nodes":[{"id":"n","type":"service","label":"n"}],"edges":[]}),
    )
    .unwrap();
    assert_eq!(mcp::resolve_file_path(&g, "n"), None);
}
// Upstream: GetFileHistoryToolTest.php | returns null from an empty graph
#[test]
fn history_empty() {
    assert_eq!(
        mcp::resolve_file_path(&Graph::new("test", "now"), "anything"),
        None
    );
}
// Upstream: ContextExporterSourceTest.php | refuses a file outside the project being analysed
#[test]
fn context_outside() {
    let r = tempfile::tempdir().unwrap();
    let mut s = snapshot(&[]);
    s.graph.node(
        "outside",
        "service",
        "outside",
        json!({"file":"../secret.rs"}),
    );
    s.sources
        .insert("../secret.rs".into(), "OUTSIDE_SECRET".into());
    let out = intelligence::context(&s, r.path(), Some("outside"), None, 1000).unwrap();
    assert!(!out["markdown"].as_str().unwrap().contains("OUTSIDE_SECRET"));
}
// Upstream: ContextExporterSourceTest.php | reads nothing when the node names no file
#[test]
fn context_no_file() {
    let r = tempfile::tempdir().unwrap();
    let mut s = snapshot(&[]);
    s.graph.node("n", "service", "n", json!({}));
    s.sources
        .insert("src/main.rs".into(), "NOT_REFERENCED".into());
    let out = intelligence::context(&s, r.path(), Some("n"), None, 1000).unwrap();
    assert!(!out["markdown"].as_str().unwrap().contains("NOT_REFERENCED"));
    assert!(!out["markdown"].as_str().unwrap().contains("```rust"));
}
// Upstream: ContextExporterSourceTest.php | names a table it could not fit at all rather than omitting it silently
#[test]
fn context_unfittable_packages() {
    let r = tempfile::tempdir().unwrap();
    let mut s = snapshot(&[]);
    s.graph.meta["packages"] = json!([{"ecosystem":"cargo","name":"x".repeat(10_000),"version":"1"},{"ecosystem":"npm","name":"y".repeat(10_000),"version":"1"}]);
    let out = intelligence::context(&s, r.path(), None, None, 500).unwrap();
    let m = out["markdown"].as_str().unwrap();
    assert!(m.contains("Backend Packages"));
    assert!(m.contains("Frontend Packages"));
    assert_eq!(m.matches("1 packages omitted").count(), 2);
}
