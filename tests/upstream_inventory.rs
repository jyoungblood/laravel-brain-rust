use laravel_brain::{
    graph::{Graph, Scan, reachability::Report},
    scan,
};
use serde_json::json;
use std::fs;
fn project() -> tempfile::TempDir {
    let p = tempfile::tempdir().unwrap();
    fs::create_dir(p.path().join("src")).unwrap();
    fs::write(p.path().join("Cargo.toml"),"[package]\nname='inventory-parity'\nversion='0.1.0'\nedition='2024'\n[dependencies]\nlaravel-rust='=0.2.0'\nserde='1'\n").unwrap();
    fs::write(p.path().join("src/lib.rs"),r#"pub mod jobs{#[derive(laravel::queue::Queueable)]pub struct ArchiveOrders;pub trait Contract{}pub enum Status{Ready}}pub mod contracts{pub trait Importer{fn run(&self);}}pub mod support{pub trait Workflow{fn run(&self){}}pub struct ReportRenderer;}pub mod services{pub struct OrderService;impl crate::support::Workflow for OrderService{}impl crate::contracts::Importer for OrderService{fn run(&self){}}}pub mod providers{pub struct AppServiceProvider;}pub mod exceptions{#[derive(Debug)]pub struct OrderFailed;impl std::fmt::Display for OrderFailed{fn fmt(&self,f:&mut std::fmt::Formatter<'_>)->std::fmt::Result{write!(f,"order failed")}}impl std::error::Error for OrderFailed{}}pub mod http{pub mod middleware{pub struct EnsureTenant;}pub mod resources{#[derive(serde::Serialize)]pub struct OrderResource{pub id:i64}}pub mod controllers{pub struct OrderController;impl OrderController{pub fn index()->laravel::http::Json<super::resources::OrderResource>{todo!()}}}}"#).unwrap();
    p
}
fn node<'a>(s: &'a Scan, name: &str) -> &'a laravel_brain::graph::Node {
    s.graph
        .nodes
        .iter()
        .find(|n| n.id == format!("type::crate::{name}"))
        .unwrap()
}
// Upstream: ClassInventoryTest.php | finds every class-like declaration under the source paths with its surface and kind
// Port: Rust structs implement contracts/default behavior with traits rather than PHP interfaces/abstract base classes.
#[test]
fn declaration_inventory_retains_native_surfaces_and_kinds() {
    let p = project();
    let s = scan(p.path()).unwrap();
    assert_eq!(node(&s, "jobs::ArchiveOrders").kind, "job");
    assert_eq!(node(&s, "contracts::Importer").data["surface"], "trait");
    assert_eq!(node(&s, "support::Workflow").data["surface"], "trait");
    assert_eq!(
        node(&s, "providers::AppServiceProvider").kind,
        "service_provider"
    );
    assert_eq!(node(&s, "exceptions::OrderFailed").kind, "exception");
    assert_eq!(
        node(&s, "http::controllers::OrderController").kind,
        "controller"
    );
}
// Upstream: ClassInventoryTest.php | records what a declaration extends, implements and uses
// Port: Rust composition is explicit impl traits and supertraits; no class inheritance is fabricated.
#[test]
fn implemented_contracts_and_default_behavior_are_recorded() {
    let p = project();
    let s = scan(p.path()).unwrap();
    let d = &node(&s, "services::OrderService").data;
    assert_eq!(
        d["implements"],
        json!(["crate::contracts::Importer", "crate::support::Workflow"])
    );
    assert!(
        s.graph
            .edges
            .iter()
            .any(|e| e.source == "type::crate::services::OrderService"
                && e.target == "type::crate::support::Workflow"
                && e.kind == "implements")
    );
}
// Upstream: ClassInventoryTest.php | names middleware and API resources before the controller heuristic claims them
#[test]
fn http_types_keep_specific_roles() {
    let p = project();
    let s = scan(p.path()).unwrap();
    assert_eq!(
        node(&s, "http::middleware::EnsureTenant").kind,
        "middleware"
    );
    assert_eq!(node(&s, "http::resources::OrderResource").kind, "resource");
    assert_eq!(
        node(&s, "http::controllers::OrderController").kind,
        "controller"
    );
}
// Upstream: ClassInventoryTest.php | reports the declaration surface rather than a name-based kind for non-classes
// Port: Rust traits replace both PHP contracts/traits; enum remains an enum inside a jobs module.
#[test]
fn non_struct_surface_precedes_module_convention() {
    let p = project();
    let s = scan(p.path()).unwrap();
    assert_eq!(node(&s, "jobs::Contract").kind, "trait");
    assert_eq!(node(&s, "jobs::Status").kind, "enum");
}
// Upstream: ClassInventoryTest.php | knows which kinds the tracer has no edge for
#[test]
fn unfollowed_categories_are_separate_from_normal_jobs() {
    let p = project();
    let s = scan(p.path()).unwrap();
    let r = Report::from_graph(&s.graph, &s.diagnostics);
    for (name, blind) in [
        ("crate::providers::AppServiceProvider", true),
        ("crate::exceptions::OrderFailed", true),
        ("crate::jobs::ArchiveOrders", false),
    ] {
        assert_eq!(
            r.unreached
                .iter()
                .find(|d| d.fqcn == name)
                .unwrap()
                .tracer_blind,
            blind
        );
    }
}
fn referenced() -> tempfile::TempDir {
    let p = project();
    fs::write(
        p.path().join("src/config.rs"),
        "const JOB:&str=\"crate::jobs::RebuildIndex\";",
    )
    .unwrap();
    fs::write(p.path().join("src/lib.rs"),"pub mod renderer;pub mod registry;pub mod jobs{pub struct RebuildIndex;pub struct ArchiveOrders;}pub mod config;").unwrap();
    fs::write(
        p.path().join("src/renderer.rs"),
        "pub struct ReportRenderer;const OWN:&str=\"crate::renderer::ReportRenderer\";",
    )
    .unwrap();
    fs::write(
        p.path().join("src/registry.rs"),
        "const RENDERER:&str=\"crate::renderer::ReportRenderer\";",
    )
    .unwrap();
    p
}
fn hints(s: &Scan, symbol: &str) -> Vec<String> {
    Report::from_graph(&s.graph, &s.diagnostics)
        .unreached
        .into_iter()
        .find(|d| d.fqcn == symbol)
        .unwrap()
        .unfollowable_references
}
// Upstream: ClassInventoryTest.php | finds a class named as ::class and as a quoted FQCN, but not by its own file
// Port: Native fully qualified Rust symbol strings are reference hints; a declaration's own source is excluded.
#[test]
fn symbol_strings_exclude_own_file() {
    let p = referenced();
    let s = scan(p.path()).unwrap();
    assert!(hints(&s, "crate::renderer::ReportRenderer").contains(&"class-string".into()));
    assert!(hints(&s, "crate::jobs::RebuildIndex").contains(&"config".into()));
    assert!(hints(&s, "crate::jobs::ArchiveOrders").is_empty());
    fs::write(p.path().join("src/registry.rs"), "").unwrap();
    let s = scan(p.path()).unwrap();
    assert!(hints(&s, "crate::renderer::ReportRenderer").is_empty());
}
// Upstream: ClassInventoryTest.php | does not read a path or a regex as a class name
#[test]
fn paths_regex_and_short_strings_are_not_symbols() {
    let p = referenced();
    fs::write(p.path().join("src/registry.rs"),r#"const STRINGS:&[&str]=&["src/renderer.rs","crate::renderer::","orders:sync","ReportRenderer","/^crate::renderer::ReportRenderer$/"] ;"#).unwrap();
    let s = scan(p.path()).unwrap();
    assert!(hints(&s, "crate::renderer::ReportRenderer").is_empty());
}
// Upstream: EntryPointInventoryTest.php | treats a queued listener as a root and a synchronous one as not
#[test]
fn queued_listener_is_entry_but_sync_listener_is_not() {
    let p = project();
    fs::write(p.path().join("src/lib.rs"),"use laravel::event::{Event,listener};#[derive(Event,laravel::queue::Queueable)]pub struct OrderPlaced;#[listener(queued)]pub async fn notify(_:Event<OrderPlaced>){}#[listener]pub fn log(_:Event<OrderPlaced>){}").unwrap();
    let s = scan(p.path()).unwrap();
    let r = Report::from_graph(&s.graph, &s.diagnostics);
    let listeners = r
        .entry_points
        .iter()
        .filter(|e| e.kind == "queued_listener")
        .collect::<Vec<_>>();
    assert_eq!(listeners.len(), 1);
    assert_eq!(listeners[0].node_ids, vec!["fn::crate::notify"]);
}
// Upstream: EntryPointInventoryTest.php | gives routes, commands, channels and schedule entries the node id the graph built them under
// Port: IDs are the actual Rust graph IDs, not independently reconstructed PHP md5/signature spellings.
#[test]
fn entry_points_use_actual_graph_ids() {
    let mut g = Graph::new("test", "now");
    for (kind, id) in [
        ("route", "route::POST::/orders"),
        ("command", "fn::crate::sync"),
        ("schedule", "schedule::abc"),
        ("channel", "channel::xyz"),
    ] {
        g.node(id, kind, kind, json!({}));
    }
    let r = Report::from_graph(&g, &[]);
    assert_eq!(r.entry_points.len(), 4);
    for e in r.entry_points {
        assert_eq!(e.node_ids.len(), 1);
        let n = g.nodes.iter().find(|n| n.id == e.node_ids[0]).unwrap();
        assert_eq!(n.kind, e.kind);
    }
}
// Upstream: EntryPointInventoryTest.php | takes a scheduled job class as its own root but leaves a scheduled command to its own entry
#[test]
fn scheduled_jobs_have_symbol_roots_commands_do_not() {
    let mut g = Graph::new("test", "now");
    g.node(
        "job-schedule",
        "schedule",
        "job",
        json!({"schedule":{"type":"job","target":"crate::jobs::RebuildIndex"}}),
    );
    g.node(
        "command-schedule",
        "schedule",
        "command",
        json!({"schedule":{"type":"command","target":"orders:sync"}}),
    );
    let r = Report::from_graph(&g, &[]);
    assert_eq!(
        r.entry_points[0].fqcn.as_deref(),
        Some("crate::jobs::RebuildIndex")
    );
    assert!(r.entry_points[1].fqcn.is_none());
}
