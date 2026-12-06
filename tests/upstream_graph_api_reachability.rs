use laravel_brain::graph::{
    Graph,
    reachability::{DeclaredSymbol, EntryPoint, Report},
};
use serde_json::json;
fn symbol(name: &str, kind: &str) -> DeclaredSymbol {
    DeclaredSymbol {
        fqcn: format!("crate::{name}"),
        file: format!("src/{name}.rs"),
        kind: kind.into(),
        unfollowable_references: vec![],
        tracer_blind: false,
    }
}
fn entry(name: &str, ids: &[&str]) -> EntryPoint {
    EntryPoint {
        kind: "route".into(),
        label: "GET /orders".into(),
        fqcn: Some(format!("crate::{name}")),
        node_ids: ids.iter().map(|s| s.to_string()).collect(),
    }
}
// Upstream: ReachabilityAnalyzerTest.php | reaches what a chain from an entry point arrives at, and nothing else
#[test]
fn chain() {
    let mut g = Graph::new("test", "now");
    g.node("route", "route", "route", json!({}));
    g.node(
        "action",
        "action",
        "action",
        json!({"fqcn":"crate::Controller"}),
    );
    g.node(
        "service",
        "service",
        "service",
        json!({"fqcn":"crate::Service"}),
    );
    g.edge("route", "action", "", "flow");
    g.edge("action", "service", "", "flow");
    let r = Report::analyze(
        &g,
        vec![entry("Controller", &["route"])],
        vec![
            symbol("Controller", "controller"),
            symbol("Service", "service"),
            symbol("Archive", "job"),
        ],
    );
    assert_eq!(r.classes_declared, 3);
    assert_eq!(r.classes_reached, 2);
    assert_eq!(
        r.unreached
            .iter()
            .map(|s| s.fqcn.as_str())
            .collect::<Vec<_>>(),
        ["crate::Archive"]
    );
}
// Upstream: ReachabilityAnalyzerTest.php | counts an entry point class as reached even when no node carries its name
#[test]
fn target_without_node() {
    let mut g = Graph::new("test", "now");
    g.node(
        "schedule",
        "schedule",
        "Rebuild",
        json!({"target":"crate::Rebuild"}),
    );
    let r = Report::analyze(
        &g,
        vec![entry("Rebuild", &["schedule"])],
        vec![symbol("Rebuild", "job")],
    );
    assert!(r.unreached.is_empty());
}
// Upstream: ReachabilityAnalyzerTest.php | names every reference it found and could not follow, so unreached is never read as dead
// Port: Rust trait references replace PHP inheritance; concrete bindings/config/string references keep their source evidence.
#[test]
fn reference_hints() {
    let mut inventory = vec![];
    for (name, reference) in [
        ("Importer", "container-binding"),
        ("Manager", "facade"),
        ("Rebuild", "config"),
        ("Workflow", "inherited-by-reached-class"),
        ("Renderer", "class-string"),
    ] {
        let mut s = symbol(name, "service");
        s.unfollowable_references.push(reference.into());
        inventory.push(s);
    }
    inventory.push(symbol("Archive", "job"));
    let r = Report::analyze(&Graph::new("test", "now"), vec![], inventory);
    for (name, reference) in [
        ("Importer", "container-binding"),
        ("Manager", "facade"),
        ("Rebuild", "config"),
        ("Workflow", "inherited-by-reached-class"),
        ("Renderer", "class-string"),
    ] {
        assert_eq!(
            r.unreached
                .iter()
                .find(|s| s.fqcn == format!("crate::{name}"))
                .unwrap()
                .unfollowable_references,
            [reference]
        );
    }
    assert!(
        r.unreached
            .iter()
            .find(|s| s.fqcn == "crate::Archive")
            .unwrap()
            .unfollowable_references
            .is_empty()
    );
}
// Upstream: ReachabilityAnalyzerTest.php | files kinds the tracer has no edge for apart from the ones it does
#[test]
fn blind_kinds() {
    let mut provider = symbol("Provider", "service_provider");
    provider.tracer_blind = true;
    let mut error = symbol("Error", "exception");
    error.tracer_blind = true;
    let r = Report::analyze(
        &Graph::new("test", "now"),
        vec![],
        vec![provider, error, symbol("Archive", "job")],
    );
    assert_eq!(
        r.groups(false)
            .iter()
            .map(|(k, _)| k.as_str())
            .collect::<Vec<_>>(),
        ["job"]
    );
    assert_eq!(
        r.groups(true)
            .iter()
            .map(|(k, _)| k.as_str())
            .collect::<Vec<_>>(),
        ["exception", "service_provider"]
    );
}
// Upstream: ReachabilityAnalyzerTest.php | groups the unreached largest kind first
#[test]
fn largest_first() {
    let r = Report::analyze(
        &Graph::new("test", "now"),
        vec![],
        vec![
            symbol("Lonely", "service"),
            symbol("A", "job"),
            symbol("B", "job"),
        ],
    );
    assert_eq!(
        r.groups(false)
            .iter()
            .map(|(k, _)| k.as_str())
            .collect::<Vec<_>>(),
        ["job", "service"]
    );
}
// Upstream: ReachabilityAnalyzerTest.php | starts a walk from an entry point that has no node id, only a class
#[test]
fn entry_class_walk() {
    let mut g = Graph::new("test", "now");
    g.node(
        "listener",
        "listener",
        "Listener",
        json!({"fqcn":"crate::Listener"}),
    );
    g.node(
        "service",
        "service",
        "Service",
        json!({"fqcn":"crate::Service"}),
    );
    g.edge("listener", "service", "", "flow");
    let r = Report::analyze(
        &g,
        vec![entry("Listener", &[])],
        vec![symbol("Listener", "listener"), symbol("Service", "service")],
    );
    assert!(r.unreached.is_empty());
}
fn report() -> Report {
    let mut provider = symbol("Provider", "service_provider");
    provider.tracer_blind = true;
    Report {
        entry_points: vec![entry("Controller", &[])],
        unreached: vec![symbol("Archive", "job"), provider],
        classes_declared: 3,
        classes_reached: 1,
    }
}
// Upstream: ReachabilityTabTest.php | lays the tab out as entry points, then what nothing reaches, then what it cannot follow
#[test]
fn sections() {
    let g = report().tab("test", "now").unwrap();
    let label = |id: &str| g.nodes.iter().find(|n| n.id == id).unwrap().label.as_str();
    for (id, want) in [
        ("reachability::entry-points", "Entry points (1)"),
        ("reachability::entry-points::route", "Routes (1)"),
        (
            "reachability::unreached",
            "Nothing reaches these from an entry point (1)",
        ),
        ("reachability::unreached::job", "Jobs (1)"),
        (
            "reachability::unfollowed",
            "Outside what the tracer follows (1)",
        ),
        (
            "reachability::unfollowed::service_provider",
            "Service providers (1)",
        ),
    ] {
        assert_eq!(label(id), want);
    }
}
// Upstream: ReachabilityTabTest.php | carries the caveat onto every unreached node rather than leaving it in a heading
#[test]
fn caveat() {
    let mut r = report();
    r.unreached[0]
        .unfollowable_references
        .push("container-binding".into());
    let g = r.tab("test", "now").unwrap();
    for n in g.nodes.iter().filter(|n| n.kind == "unreached_class") {
        let note = n.data["note"].as_str().unwrap();
        assert!(note.contains("not about whether the code runs"));
        assert!(!note.contains("dead"));
    }
    assert_eq!(
        g.nodes
            .iter()
            .find(|n| n.data["fqcn"] == "crate::Archive")
            .unwrap()
            .data["unfollowableReferences"],
        json!(["container-binding"])
    );
}
// Upstream: ReachabilityTabTest.php | omits a section that has nothing in it
#[test]
fn empty_section() {
    let mut r = report();
    r.unreached.clear();
    let g = r.tab("test", "now").unwrap();
    assert!(!g.nodes.iter().any(|n| n.id == "reachability::unreached"));
}
// Upstream: ReachabilityTabTest.php | builds no tab at all for a project with neither entry points nor classes
#[test]
fn empty_project() {
    assert!(Report::default().tab("test", "now").is_none());
}
// Upstream: ReachabilityTabTest.php | asks the viewer to open the inventory folded to its groups
#[test]
fn folded() {
    let g = report().tab("test", "now").unwrap();
    let kinds: std::collections::BTreeSet<_> = g
        .nodes
        .iter()
        .filter(|n| n.data["collapsedByDefault"] == true)
        .map(|n| n.kind.as_str())
        .collect();
    assert_eq!(kinds, ["entry_point_group", "unreached_group"].into());
    assert!(g.nodes.iter().any(|n| n.kind == "entry_point"));
    for n in g
        .nodes
        .iter()
        .filter(|n| ["entry_point", "unreached_class"].contains(&n.kind.as_str()))
    {
        assert_ne!(n.data["collapsedByDefault"], true);
    }
}
fn fixture(code: &str, settings: &str) -> tempfile::TempDir {
    let r = tempfile::tempdir().unwrap();
    std::fs::create_dir(r.path().join("src")).unwrap();
    std::fs::write(r.path().join("Cargo.toml"),format!("[package]\nname='reach'\nversion='0.1.0'\nedition='2024'\n[dependencies]\nlaravel-rust='=0.2.0'\n{settings}")).unwrap();
    std::fs::write(r.path().join("src/lib.rs"), code).unwrap();
    if code == PROJECT {
        std::fs::write(
            r.path().join("src/config.rs"),
            "pub const JOB: &str = \"crate::jobs::RebuildIndex\";",
        )
        .unwrap();
        std::fs::write(
            r.path().join("src/strings.rs"),
            "pub const RENDERER: &str = \"crate::support::ReportRenderer\";",
        )
        .unwrap();
    }
    r
}
const PROJECT: &str = r#"
use laravel::prelude::*;
fn routes(r:&mut Router){r.post("/orders",store);}
fn store(){crate::jobs::SendReceipt::dispatch();}
mod jobs {
    use laravel::queue::Queueable;
    #[derive(Queueable)] pub struct SendReceipt;
    impl SendReceipt { pub fn dispatch(){} }
    #[derive(Queueable)] pub struct ArchiveOrders;
    #[derive(Queueable)] pub struct RebuildIndex;
}
mod support { pub struct ReportRenderer; }
mod strings;
mod config;
#[laravel::console::command("orders:sync")]
fn sync(){}
"#;
// Upstream: ReachabilityTabTest.php | surfaces the tab under its own sidebar category
#[test]
fn sidebar_category() {
    let r = fixture(PROJECT, "");
    let s = laravel_brain::scan(r.path()).unwrap();
    let e = s.manifest["tabs"]
        .as_array()
        .unwrap()
        .iter()
        .find(|e| e["id"] == "reachability--inventory")
        .unwrap();
    assert_eq!(e["category"], "Reachability");
    assert_eq!(e["label"], "Reachability");
    assert_eq!(e["routeCount"], 4);
}
// Upstream: ReachabilityTabTest.php | reports a real project end to end
// Port: Rust free-function command and handler roots; runtime class-name strings retain hints, no PHP inheritance invented.
#[test]
fn end_to_end() {
    let r = fixture(PROJECT, "");
    let s = laravel_brain::scan(r.path()).unwrap();
    let report = &s.graph.meta["reachability"];
    let entries = report["entryPoints"].as_array().unwrap();
    assert!(
        entries
            .iter()
            .any(|e| e["kind"] == "route" && e["label"] == "POST /orders")
    );
    assert!(
        entries
            .iter()
            .any(|e| e["kind"] == "command" && e["label"] == "orders:sync")
    );
    let unreached = report["unreached"].as_array().unwrap();
    assert!(
        !unreached
            .iter()
            .any(|n| n["fqcn"] == "crate::jobs::SendReceipt")
    );
    assert_eq!(
        unreached
            .iter()
            .find(|n| n["fqcn"] == "crate::jobs::ArchiveOrders")
            .unwrap()["unfollowableReferences"],
        json!([])
    );
    assert_eq!(
        unreached
            .iter()
            .find(|n| n["fqcn"] == "crate::jobs::RebuildIndex")
            .unwrap()["unfollowableReferences"],
        json!(["config"])
    );
    assert_eq!(
        unreached
            .iter()
            .find(|n| n["fqcn"] == "crate::support::ReportRenderer")
            .unwrap()["unfollowableReferences"],
        json!(["class-string"])
    );
    assert!(s.tabs.contains_key("reachability--inventory"));
}
// Upstream: ReachabilityTabTest.php | builds no reachability tab when the feature is switched off
#[test]
fn disabled() {
    let r = fixture(
        PROJECT,
        "[package.metadata.laravel-brain.reachability]\nenabled=false",
    );
    let s = laravel_brain::scan(r.path()).unwrap();
    assert!(!s.tabs.contains_key("reachability--inventory"));
    assert!(s.graph.meta.get("reachability").is_none());
}
