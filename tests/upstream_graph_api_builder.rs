mod common;
use laravel_brain::{graph::Scan, scan};
use std::fs;
fn fixture(code: &str) -> tempfile::TempDir {
    let r = tempfile::tempdir().unwrap();
    fs::create_dir(r.path().join("src")).unwrap();
    fs::write(r.path().join("Cargo.toml"),"[package]\nname='graph-fixture'\nversion='0.1.0'\nedition='2024'\n[dependencies]\nlaravel-rust='=0.2.0'\n").unwrap();
    fs::write(r.path().join("src/lib.rs"), code).unwrap();
    r
}
const ROUTES: &str = r#"use laravel::prelude::*; fn routes(r:&mut Router){r.get("/one",one);r.post("/two",two);}fn one(){two();}fn two(){}"#;
// Upstream: GraphBuilderTest.php | builds a graph with nodes and edges from fixture project
#[test]
fn fixture_graph() {
    let r = fixture(ROUTES);
    let s = scan(r.path()).unwrap();
    assert!(!s.graph.nodes.is_empty());
    assert!(!s.graph.edges.is_empty());
    s.graph.validate().unwrap();
}
// Upstream: GraphBuilderTest.php | produces valid JSON output
#[test]
fn valid_json() {
    let r = fixture(ROUTES);
    let s = scan(r.path()).unwrap();
    let value: serde_json::Value =
        serde_json::from_str(&serde_json::to_string(&s.graph).unwrap()).unwrap();
    assert!(value["meta"].is_object());
    assert!(value["meta"]["project"].is_string());
    assert!(!value["nodes"].as_array().unwrap().is_empty());
    assert!(!value["edges"].as_array().unwrap().is_empty());
}
// Upstream: GraphBuilderTest.php | creates route nodes for each route
#[test]
fn each_route() {
    let r = fixture(ROUTES);
    let s = scan(r.path()).unwrap();
    let routes: Vec<_> = s.graph.nodes.iter().filter(|n| n.kind == "route").collect();
    assert_eq!(routes.len(), 2);
    assert!(
        routes
            .iter()
            .any(|n| n.data["method"] == "GET" && n.data["uri"] == "/one")
    );
    assert!(
        routes
            .iter()
            .any(|n| n.data["method"] == "POST" && n.data["uri"] == "/two")
    );
}
// Upstream: GraphBuilderTest.php | wires form request validated nodes and exposes validationRules on graph nodes
// Port: Laravel Rust's #[input] extractor validates automatically; its typed input node replaces PHP's validated() method node.
#[test]
fn validated_input() {
    let r = fixture(
        r#"use laravel::prelude::*; #[laravel::validation::input] struct Input {#[validate(required,min=3)] name:String} fn routes(r:&mut Router){r.post("/profile",store);}fn store(input:Input){let name=input.name;}"#,
    );
    let s = scan(r.path()).unwrap();
    let input = s
        .graph
        .nodes
        .iter()
        .find(|n| n.data["fqcn"] == "crate::Input" && n.kind == "validation_request")
        .unwrap();
    assert!(!input.data["validationRules"].as_array().unwrap().is_empty());
    assert!(
        s.graph
            .edges
            .iter()
            .any(|e| e.source == "fn::crate::store" && e.target == input.id)
    );
}
// Upstream: GraphBuilderTest.php | adds IoC binding edges from service providers to interfaces and implementations
// Port: Rust provider-binding/container-binding edges replace PHP binding-registered-in/binding-resolution names.
#[test]
fn binding_edges() {
    let s = scan(&common::fixture("lifecycle")).unwrap();
    let edges = &s.graph.edges;
    assert!(edges.iter().any(|e| e.kind == "provider-binding"
        && e.source.contains("Package")
        && e.target.contains("Reports")));
    let edge = edges
        .iter()
        .find(|e| {
            e.kind == "container-binding"
                && e.source == "type::crate::container_demo::Reports"
                && e.target == "type::crate::container_demo::Report"
        })
        .unwrap();
    assert!(!edge.label.is_empty());
}
// Upstream: GraphBuilderTest.php | hangs a listener off the canonical event node, not a mangled duplicate
#[test]
fn canonical_event() {
    let s = scan(&common::fixture("lifecycle")).unwrap();
    let e = s
        .graph
        .edges
        .iter()
        .find(|e| e.kind == "event-to-listener" && e.target == "fn::crate::listeners::receipt")
        .unwrap();
    assert_eq!(e.source, "type::crate::events::OrderPlaced");
    assert!(
        !s.graph
            .nodes
            .iter()
            .any(|n| n.id.contains("OrderPlaced::__construct"))
    );
}
// Upstream: GraphBuilderTest.php | creates the listener as a node of its own type
#[test]
fn listener_kind() {
    let s = scan(&common::fixture("lifecycle")).unwrap();
    assert_eq!(
        common::node(&s, "fn::crate::listeners::receipt").kind,
        "listener"
    );
    assert_eq!(
        common::node(&s, "type::crate::events::OrderPlaced").kind,
        "event"
    );
}
fn morph() -> Scan {
    let r = fixture(
        r#"use laravel::{prelude::*,model::model};#[model(table="parcels",morph="parcel")]pub struct Parcel{pub id:i64}fn routes(r:&mut Router){r.get("/parcels",index);}async fn index(){Parcel::query().get().await;}"#,
    );
    scan(r.path()).unwrap()
}
// Upstream: GraphBuilderTest.php | names the morph alias on a model node in a route graph too
// Port: Laravel Rust models always have a morph name (explicit or generated snake_case), so no-map absence is not a possible Rust model state.
#[test]
fn route_morph_alias() {
    let s = morph();
    let route = s
        .tabs
        .values()
        .find(|g| g.nodes.iter().any(|n| n.kind == "route"))
        .unwrap();
    let model = route.nodes.iter().find(|n| n.kind == "model").unwrap();
    assert_eq!(model.data["morphAlias"], "parcel");
}
// Upstream: GraphSplitterTest.php | puts the morph alias on the ERD node beside the other model facts
#[test]
fn erd_alias() {
    let s = morph();
    let erd = &s.tabs["erd--models"].nodes[0].data["erd"];
    assert_eq!(erd["morphAlias"], "parcel");
    assert_eq!(erd["morphAliasMissing"], false);
}
// Upstream: FindMethodNodeInChainTest.php | returns the first declaration when one file declares the method twice
// Port: Same-named methods on different Rust owners resolve by owner, preserving the upstream Duo-vs-Sibling identity check.
#[test]
fn owner_method_identity() {
    let r = fixture(
        "struct Duo;impl Duo{pub fn handle(first:i32){}}struct Sibling;impl Sibling{pub fn handle(second:i32){}}fn caller(){Duo::handle(1);}",
    );
    let s = scan(r.path()).unwrap();
    let duo = common::node(&s, "type::crate::Duo");
    assert_eq!(duo.data["members"][0]["params"][0]["name"], "first");
    assert!(common::edge(
        &s,
        "fn::crate::caller",
        "fn::crate::Duo::handle"
    ));
    assert!(!common::edge(
        &s,
        "fn::crate::caller",
        "fn::crate::Sibling::handle"
    ));
}
// Upstream: FindMethodNodeInChainTest.php | does not resolve a method declared inside an anonymous class in a method body
// Port: Rust block-local impl is the scoped equivalent of PHP anonymous class; its method must never become Outer's method.
#[test]
fn nested_method_identity() {
    let r = fixture(
        "struct Outer;impl Outer{pub fn boot(){struct Inner;impl Inner{pub fn handle(){}}}}fn caller(){Outer::handle();}",
    );
    let s = scan(r.path()).unwrap();
    assert!(
        !s.graph
            .nodes
            .iter()
            .any(|n| n.id == "fn::crate::Outer::handle")
    );
    assert!(
        !s.graph
            .edges
            .iter()
            .any(|e| e.source == "fn::crate::caller" && e.target == "fn::crate::Outer::handle")
    );
}
#[test]
fn repeated_source_calls_survive_scans_and_cached_rebuilds() {
    let r = fixture(
        "use laravel::prelude::*;fn routes(r:&mut Router){r.get(\"/\",handler);}fn handler(){target();target();}fn target(){}fn untouched(){}",
    );
    let path = r.path().join("snapshot.json");
    let first = laravel_brain::store::rescan(r.path(), &path).unwrap();
    let calls: Vec<_> = first
        .graph
        .edges
        .iter()
        .filter(|e| e.source == "fn::crate::handler" && e.target == "fn::crate::target")
        .collect();
    assert_eq!(calls.len(), 2);
    assert_ne!(calls[0].id, calls[1].id);
    let source = r.path().join("src/lib.rs");
    let code = fs::read_to_string(&source).unwrap();
    fs::write(
        &source,
        code.replace("target();target();", "target();target();target();"),
    )
    .unwrap();
    let next = laravel_brain::store::rescan(r.path(), &path).unwrap();
    let now: Vec<_> = next
        .graph
        .edges
        .iter()
        .filter(|e| e.source == "fn::crate::handler" && e.target == "fn::crate::target")
        .collect();
    assert_eq!(now.len(), 3);
    for old in calls {
        assert!(now.iter().any(|e| e.id == old.id));
    }
    let cold = scan(r.path()).unwrap();
    assert_eq!(next.graph.edges, cold.graph.edges);
}
