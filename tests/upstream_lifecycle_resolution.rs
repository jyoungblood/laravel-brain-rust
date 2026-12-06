mod upstream_lifecycle_support;
use laravel_brain::graph::Scan;
use serde_json::json;
use upstream_lifecycle_support::*;
fn services() -> Scan {
    run(
        r#"pub mod services{pub struct ReportBuilder;impl ReportBuilder{pub fn build(&self)->Vec<String>{vec![]}pub fn purge(&self){}fn format(&self)->String{String::new()}}}pub mod handlers{pub fn index(builder:laravel::container::Inject<crate::services::ReportBuilder>)->Vec<String>{builder.build()}}pub fn routes(route:&mut laravel::routing::Router){route.get("/reports",handlers::index);}"#,
    )
}
fn member<'a>(s: &'a Scan, name: &str) -> &'a serde_json::Value {
    node(s, "type::crate::services::ReportBuilder").data["members"]
        .as_array()
        .unwrap()
        .iter()
        .find(|m| m["name"] == name)
        .unwrap()
}
// Upstream: ServiceMemberInspectorTest.php | attaches the service class's own member list to its node, private methods included
#[test]
fn own_members_include_private() {
    let s = services();
    for name in ["build", "purge", "format"] {
        assert_eq!(member(&s, name)["name"], name);
    }
    assert_eq!(member(&s, "format")["visibility"], "private");
}
// Upstream: ServiceMemberInspectorTest.php | carries each member's visibility, params, and return type
#[test]
fn member_signature() {
    let s = services();
    let m = member(&s, "build");
    assert_eq!(m["visibility"], "public");
    assert_eq!(m["static"], false);
    assert_eq!(m["params"], json!([]));
    assert_eq!(m["returnType"], "Vec < String >");
}
// Upstream: ServiceMemberInspectorTest.php | marks the traced method invoked and its uncalled sibling not invoked
#[test]
fn invoked_is_based_on_call_edges() {
    let s = services();
    assert_eq!(member(&s, "build")["invoked"], true);
    assert_eq!(member(&s, "purge")["invoked"], false);
}
// Upstream: ControllerAnalyzerTest.php | resolves controller files from routes
#[test]
fn route_handler_file_resolves() {
    let s = services();
    assert_eq!(
        node(&s, "fn::crate::handlers::index").data["file"],
        "src/lib.rs"
    );
    assert!(edge(
        &s,
        "route::GET::/reports",
        "fn::crate::handlers::index"
    ));
}
// Upstream: ControllerAnalyzerTest.php | extracts constructor dependencies
// Upstream: MethodTracerResolutionTest.php | resolves a same-namespace sibling injected as a constructor dependency
// Port: Rust constructor-initialized struct fields preserve dependency type identity.
#[test]
fn constructor_field_dependency_resolves() {
    let s = run(
        "pub struct AuthService;impl AuthService{pub fn run(&self){}}pub struct Controller{auth_service:AuthService}impl Controller{pub fn new(auth_service:AuthService)->Self{Self{auth_service}}pub fn index(&self){self.auth_service.run();}}",
    );
    assert!(edge(
        &s,
        "fn::crate::Controller::index",
        "fn::crate::AuthService::run"
    ));
}
// Upstream: ControllerAnalyzerTest.php | finds methods on controllers
#[test]
fn controller_member_methods() {
    let s = run(
        "pub mod controllers{pub struct UserController;impl UserController{pub fn index(){}pub fn store(){}pub fn show(){}pub fn destroy(){}}}",
    );
    let names = node(&s, "type::crate::controllers::UserController").data["methods"]
        .as_array()
        .unwrap();
    for name in ["index", "store", "show", "destroy"] {
        assert!(names.contains(&json!(name)));
    }
}
// Upstream: MethodTracerResolutionTest.php | resolves a same-namespace sibling so the call chain is not lost
// Upstream: MethodTracerResolutionTest.php | resolves a same-namespace type stored in a variable (assign then call)
#[test]
fn same_module_service_static_and_local_calls() {
    let s = run(
        "pub struct Importer;impl Importer{pub fn import(){}pub fn run(&self){}}pub fn outer(){Importer::import();let importer=Importer;importer.run();}",
    );
    assert!(edge(&s, "fn::crate::outer", "fn::crate::Importer::import"));
    assert!(edge(&s, "fn::crate::outer", "fn::crate::Importer::run"));
}
// Upstream: MethodTracerResolutionTest.php | traces a same-namespace reference exactly as it traces the same class imported
#[test]
fn direct_and_imported_service_have_same_target() {
    let s = run(
        "pub mod app{pub struct Importer;impl Importer{pub fn run(){}}pub fn same(){Importer::run();}}pub mod other{use crate::app::Importer;pub fn imported(){Importer::run();}}",
    );
    for source in ["fn::crate::app::same", "fn::crate::other::imported"] {
        assert!(edge(&s, source, "fn::crate::app::Importer::run"));
    }
}
// Upstream: MethodTracerResolutionTest.php | resolves a same-namespace job passed to dispatch()
#[test]
fn same_namespace_job_dispatch() {
    let s = run(
        "#[derive(laravel::queue::Queueable)]pub struct Notify;pub async fn run(){laravel::queue::dispatch(Notify).await;}",
    );
    assert!(s.graph.edges.iter().any(|e| e.source == "fn::crate::run"
        && e.target == "type::crate::Notify"
        && e.kind == "dispatches"));
}
// Upstream: MethodTracerResolutionTest.php | resolves a method-level dependency injected into an Artisan Command handle()
#[test]
fn command_injected_service_is_traced() {
    let s = run(
        "pub struct Importer;impl Importer{pub fn run(&self){}}#[laravel::console::command(\"import\")]pub async fn handle(importer:laravel::container::Inject<Importer>){importer.run();}",
    );
    assert!(edge(&s, "fn::crate::handle", "fn::crate::Importer::run"));
}
// Upstream: MethodTracerResolutionTest.php | does not trace a Console Command self-call to its own inherited I/O methods
// Port: Rust console output comes from the external Console dependency; no application method should be invented for it.
#[test]
fn console_io_does_not_create_application_methods() {
    let s = run(
        "#[laravel::console::command(\"import\")]pub async fn handle(console:&mut laravel::console::Console){console.info(\"ok\");}",
    );
    assert!(!s.graph.nodes.iter().any(|n| n.id.ends_with("::info")));
}
// Upstream: MethodTracerAnonymousClassTest.php | traces the real method body, not a same-named method of an anonymous class inside it
// Port: Rust local type with a same-named method exercises declaration-body isolation without PHP anonymous classes.
#[test]
fn local_type_method_cannot_replace_enclosing_method() {
    let s = run(
        "#[derive(laravel::queue::Queueable)]pub struct ProcessThing;pub struct Outer;impl Outer{pub async fn handle(){laravel::queue::dispatch(ProcessThing).await;struct Inner;impl Inner{fn handle(){}}}}",
    );
    assert!(
        s.graph
            .edges
            .iter()
            .any(|e| e.source == "fn::crate::Outer::handle"
                && e.target == "type::crate::ProcessThing"
                && e.kind == "dispatches")
    );
}
// Upstream: MethodTracerResolutionTest.php | resolves a same-namespace model named in authorize()
// Upstream: MethodTracerResolutionTest.php | treats a same-namespace authorize() target the same as an imported one
// Port: Rust authorizes a typed ability callback and model value, never a PHP model-class string.
#[test]
fn authorization_model_and_callback_resolve_with_or_without_import() {
    let s = run(
        r#"pub mod domain{use laravel::model::model;#[model(table="posts")]pub struct Post{pub id:i64}pub struct User;pub struct Policy;impl Policy{pub fn update(user:&User,post:&Post)->bool{true}}pub fn same(user:&User,post:&Post){user.authorize(Policy::update,post);}}pub mod other{use crate::domain::{User,Post,Policy};pub fn imported(user:&User,post:&Post){user.authorize(Policy::update,post);}}"#,
    );
    for caller in ["fn::crate::domain::same", "fn::crate::other::imported"] {
        assert!(edge(&s, caller, "model::crate::domain::Post"));
        assert!(edge(&s, caller, "fn::crate::domain::Policy::update"));
    }
}
