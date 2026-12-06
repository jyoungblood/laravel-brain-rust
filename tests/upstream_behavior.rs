//! Translations of named assertions from the pinned Laravel Brain suite.
//! docs/upstream-behavior-map.json records the source cases, not blanket suite parity.
use laravel_brain::{
    graph::{Graph, Scan},
    intelligence, scan,
};
use serde_json::json;
use std::{collections::BTreeMap, fs};

fn context_fixture() -> Scan {
    let mut graph = Graph::new("demo", "test");
    graph.node("demo", "service", "Demo", json!({"file":"src/demo.rs"}));
    graph.node("method", "service", "run", json!({"file":"src/demo.rs"}));
    graph.edge("demo", "method", "calls", "calls");
    Scan {
        analysis_cache: None,
        manifest: json!({"project":"demo"}),
        graph,
        tabs: BTreeMap::new(),
        diagnostics: vec![],
        capabilities: json!({}),
        sources: BTreeMap::from([(
            "src/demo.rs".into(),
            format!("pub fn run() {{\n{}\n}}", "// filler\n".repeat(500)),
        )]),
    }
}
#[test]
fn context_preserves_focal_source_and_bounds_packages_with_explicit_omissions() {
    let mut s = context_fixture();
    s.graph.meta["packages"]=json!(["cargo","npm"].into_iter().flat_map(|eco|(0..120).map(move |i|json!({"name":format!("{}package-with-a-longish-name-{i}",if eco=="cargo"{"backend-"}else{"@scope/frontend-"}),"version":"1","ecosystem":eco}))).collect::<Vec<_>>());
    let result =
        intelligence::context(&s, std::path::Path::new("."), Some("demo"), None, 500).unwrap();
    let out = result["markdown"].as_str().unwrap();
    assert!(out.contains("pub fn run()"));
    assert!(out.contains("omitted"));
    assert!(out.len() <= 500 * 4, "{} bytes", out.len());
    assert!(out.contains("truncated"));
    let result =
        intelligence::context(&s, std::path::Path::new("."), Some("demo"), None, 2000).unwrap();
    let out = result["markdown"].as_str().unwrap();
    assert!(out.contains("backend-package-with-a-longish-name-0"));
    assert!(out.contains("@scope/frontend-package-with-a-longish-name-0"));
}
#[test]
fn context_emits_each_file_once_and_does_not_read_missing_files() {
    let mut s = context_fixture();
    s.sources
        .insert("src/demo.rs".into(), "pub fn run() {}".into());
    let result =
        intelligence::context(&s, std::path::Path::new("."), Some("demo"), None, 2000).unwrap();
    assert_eq!(
        result["markdown"]
            .as_str()
            .unwrap()
            .matches("pub fn run() {}")
            .count(),
        1
    );
    s.sources.clear();
    let result =
        intelligence::context(&s, std::path::Path::new("."), Some("demo"), None, 2000).unwrap();
    assert!(!result["markdown"].as_str().unwrap().contains("```rust"));
}

#[test]
fn context_preserves_a_late_focal_function_when_deduplicating_its_file() {
    let mut s = context_fixture();
    s.graph
        .nodes
        .iter_mut()
        .find(|n| n.id == "demo")
        .unwrap()
        .data = json!({"file":"src/demo.rs","startLine":501,"endLine":501});
    s.sources.insert(
        "src/demo.rs".into(),
        format!(
            "{}pub fn focal_at_end() {{}}",
            "// earlier declaration\n".repeat(500)
        ),
    );
    let result =
        intelligence::context(&s, std::path::Path::new("."), Some("demo"), None, 500).unwrap();
    assert!(
        result["markdown"]
            .as_str()
            .unwrap()
            .contains("pub fn focal_at_end() {}")
    );
}

fn fixture(body: &str) -> tempfile::TempDir {
    let root = tempfile::tempdir().unwrap();
    fs::create_dir(root.path().join("src")).unwrap();
    fs::write(root.path().join("Cargo.toml"),"[package]\nname='upstream-behavior'\nversion='0.1.0'\nedition='2024'\n[dependencies]\nlaravel-rust='=0.2.0'\n").unwrap();
    fs::write(root.path().join("src/lib.rs"), body).unwrap();
    root
}

#[test]
fn queued_listeners_and_channels_are_roots_but_sync_listeners_need_dispatch() {
    let root = fixture(
        r#"
use laravel::event::listener;
use laravel::broadcast::Channels;
#[listener(queued)] pub fn queued(){ queued_helper(); }
#[listener] pub fn synchronous(){ sync_helper(); }
fn queued_helper() {} fn sync_helper() {} fn authorize() { channel_helper(); } fn channel_helper() {}
pub fn channels(c:&mut Channels){c.private("orders.{id}",authorize);}
"#,
    );
    let s = scan(root.path()).unwrap();
    let reach = &s.tabs["reachability--inventory"];
    let unreached = |name: &str| {
        reach
            .nodes
            .iter()
            .any(|n| n.data["fqcn"] == format!("crate::{name}"))
    };
    assert!(!unreached("queued_helper"));
    assert!(!unreached("authorize"));
    assert!(!unreached("channel_helper"));
    assert!(unreached("synchronous"));
    assert!(unreached("sync_helper"));
    // No evidence of a mysterious runtime reference was found for an ordinary uncalled helper.
    let helper = reach
        .nodes
        .iter()
        .find(|n| n.data["fqcn"] == "crate::sync_helper")
        .unwrap();
    assert_eq!(helper.data["unfollowableReferences"], json!([]));
    assert_eq!(helper.data["tracerBlind"], false);
}

#[test]
fn unresolved_dispatch_retains_known_edges_without_inventing_targets() {
    // Native queue::dispatch provides dispatch evidence even when the argument type is unresolved.
    // An arbitrary unknown.dispatch() method need not belong to Laravel jobs.
    let root = fixture(
        r#"
use laravel::routing::Router;
pub mod jobs { #[derive(Job)] pub struct Known; }
pub fn routes(r:&mut Router){r.get("/",handler);}
pub fn handler(unknown: Unknown){ laravel::queue::dispatch(jobs::Known); laravel::queue::dispatch(unknown); }
pub fn clean(){ laravel::queue::dispatch(jobs::Known); }
pub fn second(unknown: Unknown){ laravel::queue::dispatch(unknown); }
"#,
    );
    let s = scan(root.path()).unwrap();
    assert!(
        s.graph
            .edges
            .iter()
            .any(|e| e.source == "fn::crate::handler" && e.target == "type::crate::jobs::Known")
    );
    for name in ["handler", "second"] {
        assert!(s.diagnostics.iter().any(
            |d| d["code"] == "unresolved_dispatch" && d["subject"] == format!("crate::{name}")
        ));
    }
    assert!(
        !s.diagnostics
            .iter()
            .any(|d| d["code"] == "unresolved_dispatch" && d["subject"] == "crate::clean")
    );
    assert!(s.graph.edges.iter().all(|e| !e.target.is_empty()
        && e.kind != "unresolved_dispatch"
        && s.graph.nodes.iter().any(|n| n.id == e.target)));
}

#[test]
fn edge_ids_are_stable_and_subgraphs_preserve_full_graph_order() {
    let root = fixture(
        r#"use laravel::routing::Router; pub fn routes(r:&mut Router){r.get("/",handler);} fn handler(){one();} fn one(){} fn two(){}"#,
    );
    let before = scan(root.path()).unwrap();
    let again = scan(root.path()).unwrap();
    assert_eq!(before.graph.edges, again.graph.edges);
    let path = root.path().join("src/lib.rs");
    fs::write(
        &path,
        fs::read_to_string(&path)
            .unwrap()
            .replace("one();", "one();two();"),
    )
    .unwrap();
    let after = scan(root.path()).unwrap();
    for edge in &before.graph.edges {
        assert!(
            after.graph.edges.contains(edge),
            "existing edge identity changed: {edge:?}"
        );
    }
    for (id, sub) in &after.tabs {
        if id.starts_with("reachability") || id.starts_with("erd") {
            continue;
        }
        let nodes: Vec<_> = after
            .graph
            .nodes
            .iter()
            .filter(|n| sub.nodes.iter().any(|s| s.id == n.id))
            .map(|n| &n.id)
            .collect();
        let edges: Vec<_> = after
            .graph
            .edges
            .iter()
            .filter(|e| sub.edges.iter().any(|s| s.id == e.id))
            .map(|e| &e.id)
            .collect();
        assert_eq!(
            nodes,
            sub.nodes.iter().map(|n| &n.id).collect::<Vec<_>>(),
            "{id}"
        );
        assert_eq!(
            edges,
            sub.edges.iter().map(|e| &e.id).collect::<Vec<_>>(),
            "{id}"
        );
    }
}

#[test]
fn partial_job_group_keeps_literal_job_and_flags_unknown_member() {
    let root = fixture(
        r#"
pub mod jobs { #[derive(Job)] pub struct Known; }
pub fn handler(unknown: Unknown){ laravel::queue::chain(vec![jobs::Known,unknown]).dispatch(); }
"#,
    );
    let s = scan(root.path()).unwrap();
    assert!(
        s.graph
            .edges
            .iter()
            .any(|e| e.source == "fn::crate::handler" && e.target == "type::crate::jobs::Known")
    );
    assert!(
        s.diagnostics
            .iter()
            .any(|d| d["code"] == "unresolved_dispatch" && d["subject"] == "crate::handler")
    );
}
