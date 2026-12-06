use laravel_brain::graph::Graph;
use serde_json::json;
use std::collections::{BTreeMap, BTreeSet};
fn graph() -> Graph {
    let mut g = Graph::new("test", "now");
    for (id, kind) in [
        ("route", "route"),
        ("action", "action"),
        ("agent", "ai_agent"),
        ("tool", "ai_tool"),
        ("lonely", "ai_tool"),
        ("service", "service"),
    ] {
        g.node(
            id,
            kind,
            id,
            if id == "route" {
                json!({})
            } else {
                json!({"file":format!("src/{id}.rs")})
            },
        );
    }
    g.edge("route", "action", "handles", "flow");
    g.edge("service", "agent", "prompts", "call");
    g.edge("agent", "tool", "may call", "call");
    g
}
// Upstream: GraphReachabilityTest.php | counts only the nodes no edge touches
#[test]
fn isolated_only() {
    assert_eq!(
        graph().isolated_node_counts(),
        BTreeMap::from([("ai_tool".into(), 1)])
    );
}
// Upstream: GraphReachabilityTest.php | reports no isolated nodes for a fully wired graph
#[test]
fn fully_wired() {
    let mut g = Graph::new("test", "now");
    g.node("a", "service", "a", json!({}));
    g.node("b", "service", "b", json!({}));
    g.edge("a", "b", "calls", "call");
    assert!(g.isolated_node_counts().is_empty());
}
// Upstream: GraphReachabilityTest.php | counts wired-but-unreachable nodes as outside the tabs
#[test]
fn outside_tabs() {
    let g = graph();
    let tab = g.subset(&BTreeSet::from(["route".into(), "action".into()]));
    assert_eq!(
        g.nodes_outside_tabs([&tab]),
        BTreeMap::from([
            ("ai_tool".into(), 2),
            ("ai_agent".into(), 1),
            ("service".into(), 1)
        ])
    );
}
// Upstream: GraphReachabilityTest.php | reports nothing outside the tabs when every node is shown
#[test]
fn everything_visible() {
    let g = graph();
    assert!(g.nodes_outside_tabs([&g]).is_empty());
}
// Upstream: GraphProvenanceTest.php | partitions every node and edge into exactly one owning file (lossless round-trip)
#[test]
fn provenance_partition() {
    let g = graph();
    let p = g.provenance();
    assert_eq!(p.node_file.len(), g.nodes.len());
    assert_eq!(p.edge_file.len(), g.edges.len());
    let mut nodes: Vec<_> = p
        .by_file
        .values()
        .flat_map(|b| b.nodes.iter().cloned())
        .collect();
    let mut edges: Vec<_> = p
        .by_file
        .values()
        .flat_map(|b| b.edges.iter().cloned())
        .collect();
    nodes.sort();
    edges.sort();
    let mut want_nodes: Vec<_> = g.nodes.iter().map(|n| n.id.clone()).collect();
    let mut want_edges: Vec<_> = g.edges.iter().map(|e| e.id.clone()).collect();
    want_nodes.sort();
    want_edges.sort();
    assert_eq!(nodes, want_nodes);
    assert_eq!(edges, want_edges);
    for e in &g.edges {
        assert_eq!(p.edge_file[&e.id], p.node_file[&e.source]);
    }
}
// Upstream: GraphProvenanceTest.php | resolves the elements owned by a specific file
#[test]
fn provenance_file() {
    let g = graph();
    let p = g.provenance();
    let nodes = p.node_ids_for_files(&["src/action.rs"]);
    assert!(!nodes.is_empty());
    for id in nodes {
        assert!(g.nodes.iter().any(|n| n.id == id));
        assert_eq!(p.node_file[&id], "src/action.rs");
    }
    assert!(p.node_ids_for_files(&["absent.rs"]).is_empty());
}
// Upstream: GraphSplitterTest.php | aggregates n+1, fat method and fat class issues from the lifecycle subgraph
#[test]
fn structural_summary() {
    let mut g = Graph::new("test", "now");
    g.node(
        "action",
        "action",
        "action",
        json!({"hasN1":true,"fatMethod":true,"fatClass":true}),
    );
    let s = g.issue_summary();
    assert_eq!(s["issueCount"], 3);
    assert_eq!(s["securityCount"], 0);
    assert_eq!(s["n1Count"], 1);
    assert_eq!(s["fatMethodCount"], 1);
    assert_eq!(s["fatClassCount"], 1);
    assert_eq!(s["riskLevel"], "none");
}
// Upstream: GraphSplitterTest.php | aggregates route security issues into the manifest entry
#[test]
fn security_summary() {
    let mut g = Graph::new("test", "now");
    g.node("route","route","GET /forgot",json!({"security":{"riskLevel":"high","issues":[{"type":"MISSING_THROTTLE","severity":"high","message":"x"}]}}));
    assert_eq!(g.issue_summary()["issueCount"], 1);
    assert_eq!(g.issue_summary()["riskLevel"], "high");
    let safe = Graph::new("safe", "now");
    assert_eq!(safe.issue_summary()["issueCount"], 0);
    assert_eq!(safe.issue_summary()["riskLevel"], "none");
}
// Upstream: GraphSplitterTest.php | emits issueCount and riskLevel in the manifest JSON only when there are issues
#[test]
fn manifest_omits_empty_issues() {
    let mut g = Graph::new("test", "now");
    g.node("route","route","POST /login",json!({"security":{"issues":[{"type":"PUBLIC_WRITE","severity":"medium","message":"x"},{"type":"MISSING_THROTTLE","severity":"medium","message":"y"}]}}));
    let row = g.issue_manifest_fields();
    assert_eq!(row["issueCount"], 2);
    assert_eq!(row["riskLevel"], "medium");
    let row = Graph::new("safe", "now").issue_manifest_fields();
    assert!(row.get("issueCount").is_none());
    assert!(row.get("riskLevel").is_none());
}
// Upstream: GraphSplitterTest.php | lays the ERD out in the order the models are given
#[test]
fn erd_preserves_order() {
    let mut g = Graph::new("test", "now");
    g.node("model::Alpha", "model", "Alpha", json!({"erd":{}}));
    g.node("model::Beta", "model", "Beta", json!({"erd":{}}));
    let first = g.model_erd();
    g.nodes.reverse();
    let second = g.model_erd();
    assert_ne!(
        first.nodes.iter().map(|n| &n.id).collect::<Vec<_>>(),
        second.nodes.iter().map(|n| &n.id).collect::<Vec<_>>()
    );
}
// Upstream: GraphBuilderTest.php | keeps every existing edge id when a new edge appears
// Port: Explicit call occurrences retain multiplicity; structural insertions remain idempotent.
#[test]
fn repeated_call_preserves_ids() {
    let mut g = Graph::new("test", "now");
    g.node("a", "service", "a", json!({}));
    g.node("b", "service", "b", json!({}));
    g.edge_occurrence("a", "b", "calls", "calls");
    let before: Vec<_> = g.edges.iter().map(|e| e.id.clone()).collect();
    g.edge_occurrence("a", "b", "calls", "calls");
    assert_eq!(g.edges.len(), before.len() + 1);
    for id in before {
        assert!(g.edges.iter().any(|e| e.id == id));
    }
    g.validate().unwrap();
}
