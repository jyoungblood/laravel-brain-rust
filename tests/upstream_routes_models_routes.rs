use laravel_brain::{graph::Scan, scan};
use std::fs;
fn project(body: &str) -> tempfile::TempDir {
    let p = tempfile::tempdir().unwrap();
    fs::create_dir(p.path().join("src")).unwrap();
    fs::write(p.path().join("Cargo.toml"),"[package]\nname='route-parity'\nversion='0.1.0'\nedition='2024'\n[dependencies]\nlaravel-rust='=0.2.0'\n").unwrap();
    fs::write(p.path().join("src/lib.rs"),format!("use laravel::routing::{{Router,Resource}}; use laravel::http::Method; async fn handler(){{}} {body}")).unwrap();
    p
}
fn run(body: &str) -> Scan {
    scan(project(body).path()).unwrap()
}
fn routes(s: &Scan) -> Vec<String> {
    let mut v = s
        .graph
        .nodes
        .iter()
        .filter(|n| n.kind == "route")
        .map(|n| n.label.clone())
        .collect::<Vec<_>>();
    v.sort();
    v
}
// Upstream: RouteAnalyzerTest.php | collapses trailing slash when Route::get('/') is inside a prefix group
#[test]
fn group_root_normalizes_trailing_slashes() {
    let s = run(
        "fn routes(r:&mut Router){r.prefix(\"api/admin/permission\").group(|r|{r.get(\"/\",handler);});}",
    );
    assert_eq!(routes(&s), vec!["GET /api/admin/permission"]);
}
// Upstream: RouteAnalyzerHttpMethodsTest.php | expands Route::match() into one route per verb
// Upstream: RouteAnalyzerTest.php | expands Route::match into one route per HTTP verb
// Port: Laravel Rust uses Router::on with Method enum constants, the native equivalent of PHP match.
#[test]
fn on_routes_expand_literal_native_methods() {
    let s = run(
        "fn routes(r:&mut Router){r.on(&[Method::GET,Method::PUT],\"/plain\",handler);r.prefix(\"gateway\").middleware(Throttle).group(|r|{r.on(&[Method::GET,Method::POST],\"/token\",handler);});}",
    );
    assert_eq!(
        routes(&s),
        vec![
            "GET /gateway/token",
            "GET /plain",
            "POST /gateway/token",
            "PUT /plain"
        ]
    );
    for n in s
        .graph
        .nodes
        .iter()
        .filter(|n| n.kind == "route" && n.data["uri"] == "/gateway/token")
    {
        assert!(
            n.data["middleware"]
                .as_array()
                .unwrap()
                .iter()
                .any(|m| m.as_str().unwrap().ends_with("Throttle"))
        );
        assert_eq!(n.data["handler"], "crate::handler");
    }
    assert_eq!(s.manifest["totalRoutes"], 4);
}
// Upstream: RouteAnalyzerTest.php | expands Route::resource with distinct URIs and tab groups per action
#[test]
fn resource_builder_expands_all_actions_into_distinct_tabs() {
    let s = run(
        "fn routes(r:&mut Router){r.resource(\"blog\",Resource::new().index(handler).create(handler).store(handler).show(handler).edit(handler).update(handler).destroy(handler));}",
    );
    assert_eq!(
        routes(&s),
        vec![
            "DELETE /blog/{blog}",
            "GET /blog",
            "GET /blog/create",
            "GET /blog/{blog}",
            "GET /blog/{blog}/edit",
            "PATCH /blog/{blog}",
            "POST /blog",
            "PUT /blog/{blog}"
        ]
    );
    assert_eq!(
        s.manifest["tabs"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|t| t["category"] == "Route")
            .count(),
        8
    );
}
// Upstream: RouteAnalyzerHttpMethodsTest.php | extracts a Route::options() route as OPTIONS
#[test]
fn options_route_preserves_handler_and_tab_label() {
    let s = run("fn routes(r:&mut Router){r.options(\"/preflight\",handler);}");
    assert_eq!(routes(&s), ["OPTIONS /preflight"]);
    let n = s.graph.nodes.iter().find(|n| n.kind == "route").unwrap();
    assert_eq!(n.data["handler"], "crate::handler");
    assert!(
        s.manifest["tabs"]
            .as_array()
            .unwrap()
            .iter()
            .any(|t| t["label"] == "OPTIONS /preflight")
    );
}
// Upstream: RouteAnalyzerHttpMethodsTest.php | extracts a Route::query() route as QUERY even though the installed Laravel cannot register one
// Port: Both upstream and Rust scan future QUERY declaration syntax without invoking an unsupported runtime method.
#[test]
fn query_source_declaration_is_preserved() {
    let s = run("fn routes(r:&mut Router){r.query(\"/search\",handler);}");
    assert_eq!(routes(&s), ["QUERY /search"]);
    assert!(
        s.manifest["tabs"]
            .as_array()
            .unwrap()
            .iter()
            .any(|t| t["label"] == "QUERY /search")
    );
}
// Upstream: RouteAnalyzerHttpMethodsTest.php | drops HEAD from a Route::match() verb list
#[test]
fn redundant_head_is_hidden() {
    let s = run(
        "fn routes(r:&mut Router){r.on(&[Method::GET,Method::HEAD],\"/head-dropped\",handler);}",
    );
    assert_eq!(routes(&s), ["GET /head-dropped"]);
}
// Upstream: RouteAnalyzerHttpMethodsTest.php | expands Route::any() into the verbs the running router actually answers
// Upstream: RouteAnalyzerHttpMethodsTest.php | reads the any() verb list from the router rather than assuming one
// Port: Source scanner pins Rust0.2 Router::ANY (GET HEAD POST PUT PATCH DELETE OPTIONS); it never boots the target router.
#[test]
fn any_expands_pinned_runtime_verbs() {
    let s = run("fn routes(r:&mut Router){r.any(\"/all\",handler);}");
    assert_eq!(
        routes(&s),
        [
            "DELETE /all",
            "GET /all",
            "OPTIONS /all",
            "PATCH /all",
            "POST /all",
            "PUT /all"
        ]
    );
}
// Upstream: RouteAnalyzerHttpMethodsTest.php | applies group prefix and chained middleware to every verb of a match route
#[test]
fn on_postfixed_middleware_applies_to_every_verb() {
    let s = run(
        "fn routes(r:&mut Router){r.prefix(\"v2\").middleware(Authenticate).group(|r|{r.on(&[Method::GET,Method::OPTIONS],\"/chained\",handler).middleware(Throttle);});}",
    );
    assert_eq!(routes(&s), ["GET /v2/chained", "OPTIONS /v2/chained"]);
    for n in s.graph.nodes.iter().filter(|n| n.kind == "route") {
        assert_eq!(n.data["middleware"].as_array().unwrap().len(), 2);
    }
}
// Upstream: RouteAnalyzerHttpMethodsTest.php | skips a Route::match() whose verb list is built at runtime
#[test]
fn dynamic_method_list_is_not_guessed() {
    let s = run("fn routes(r:&mut Router){r.on(methods(),\"/dynamic\",handler);}");
    assert!(routes(&s).is_empty());
    assert!(
        s.diagnostics
            .iter()
            .any(|d| d["code"] == "unsupported_route_source")
    );
}
// Upstream: RouteAnalyzerTest.php | expands Route::apiResource without create or edit routes
// Port: Rust Resource explicitly lists its available handlers; omitting create/edit is the native API-resource declaration.
#[test]
fn api_resource_omits_form_actions() {
    let s = run(
        "fn routes(r:&mut Router){r.resource(\"posts\",Resource::new().index(handler).store(handler).show(handler).update(handler).destroy(handler));}",
    );
    assert_eq!(
        routes(&s),
        [
            "DELETE /posts/{post}",
            "GET /posts",
            "GET /posts/{post}",
            "PATCH /posts/{post}",
            "POST /posts",
            "PUT /posts/{post}"
        ]
    );
}
// Upstream: RouteAnalyzerTest.php | extracts basic routes from api.php
// Upstream: RouteAnalyzerTest.php | finds the POST /login route
// Upstream: RouteAnalyzerTest.php | extracts middleware from groups
// Upstream: RouteAnalyzerTest.php | applies prefix from nested group
// Upstream: RouteAnalyzerTest.php | finds 13 routes total
// Upstream: RouteAnalyzerTest.php | captures middleware chained after the HTTP method call
#[test]
fn thirteen_route_fixture_preserves_group_and_postfix_configuration() {
    let s = run(
        r#"fn routes(r:&mut Router){r.post("/login",auth::login);r.middleware(Authenticate).group(|r|{r.get("/orders",handler);r.prefix("admin").middleware(Admin).group(|r|{r.get("/orders/{id}",handler);});});r.get("/brands",handler).middleware(Ability);r.get("/a",handler);r.post("/b",handler);r.put("/c",handler);r.patch("/d",handler);r.delete("/e",handler);r.options("/f",handler);r.get("/g",handler);r.get("/h",handler);r.get("/i",handler);} mod auth {pub async fn login(){}}"#,
    );
    assert_eq!(routes(&s).len(), 13);
    let find = |uri: &str| {
        s.graph
            .nodes
            .iter()
            .find(|n| n.kind == "route" && n.data["uri"] == uri)
            .unwrap()
    };
    assert_eq!(find("/login").data["handler"], "crate::auth::login");
    assert_eq!(find("/login").data["method"], "POST");
    assert_eq!(
        find("/orders").data["middleware"].as_array().unwrap().len(),
        1
    );
    assert_eq!(
        find("/admin/orders/{id}").data["middleware"]
            .as_array()
            .unwrap()
            .len(),
        2
    );
    assert_eq!(
        find("/brands").data["middleware"].as_array().unwrap().len(),
        1
    );
}
// Upstream: RouteAnalyzerTest.php | follows Route::group(base_path(...)) inside another routes file
// Upstream: RouteAnalyzerTest.php | does not double-emit a Route::group(base_path(...)) target file
// Upstream: RouteAnalyzerTest.php | follows require into a route file carrying parent group context, once
// Port: Rust modules and route-function delegation replace PHP require/base_path; both GET and POST retain parent and child middleware.
#[test]
fn delegated_route_modules_keep_context_without_duplicates() {
    let p = project(
        r#"mod child;fn routes(r:&mut Router){r.prefix("api/clients/{client}").middleware(Authenticate).middleware(Throttle).middleware(Unlocked).group(child::routes);}"#,
    );
    fs::write(p.path().join("src/child.rs"),r#"use laravel::routing::Router;pub fn routes(r:&mut Router){r.middleware(Relations).group(|r|{r.get("notes",crate::handler);r.post("notes",crate::handler);});}"#).unwrap();
    let s = scan(p.path()).unwrap();
    assert_eq!(
        routes(&s),
        [
            "GET /api/clients/{client}/notes",
            "POST /api/clients/{client}/notes"
        ]
    );
    for n in s.graph.nodes.iter().filter(|n| n.kind == "route") {
        assert_eq!(n.data["middleware"].as_array().unwrap().len(), 4);
    }
}
// Upstream: RouteAnalyzerTest.php | applies prefix and middleware from a RouteServiceProvider chain-form group
// Upstream: RouteAnalyzerTest.php | composes a provider-applied prefix with an inner Route::prefix group
// Port: ApplicationBuilder::with_routing is the native Rust bootstrap mount boundary.
#[test]
fn application_api_mount_composes_nested_prefix() {
    let s = run(
        r#"fn bootstrap(){Application::configure().with_routing(|routes|routes.api(api_routes));}fn api_routes(r:&mut Router){r.prefix("v1").group(|r|{r.get("posts",handler);});}"#,
    );
    assert_eq!(routes(&s), ["GET /api/v1/posts"]);
    let n = s.graph.nodes.iter().find(|n| n.kind == "route").unwrap();
    assert_eq!(n.data["middleware"], serde_json::json!(["api"]));
}
// Upstream: RouteAnalyzerTest.php | resolves a controller named in a namespaced routes file without an import
// Upstream: RouteAnalyzerTest.php | does not prepend a group namespace to a controller that already carries it
// Upstream: RouteAnalyzerTest.php | still qualifies a controller whose name merely begins with the namespace segment
// Upstream: RouteAnalyzerTest.php | keys a controller written with a leading backslash without one
// Port: Rust explicit module paths replace namespace groups; crate-qualified and locally qualified handlers resolve once.
#[test]
fn route_handler_paths_resolve_module_identity_once() {
    let s = run(
        r#"mod admin {use laravel::routing::Router;pub struct AdminController;impl AdminController{pub async fn index(){}}pub fn routes(r:&mut Router){r.get("local",AdminController::index);r.get("qualified",crate::admin::AdminController::index);}}"#,
    );
    assert_eq!(routes(&s).len(), 2);
    for n in s.graph.nodes.iter().filter(|n| n.kind == "route") {
        assert_eq!(n.data["handler"], "crate::admin::AdminController::index");
    }
}
#[test]
fn router_import_aliases_work_and_unrelated_router_types_are_not_routes() {
    let s = run(
        "use laravel::routing::Router as Routes;fn application(r:&mut Routes){r.get(\"/real\",handler);}mod unrelated{pub struct Router;fn fake(r:&mut Router){r.get(\"/fake\",crate::handler);}}",
    );
    assert_eq!(routes(&s), ["GET /real"]);
}

// Upstream: MiddlewareSourcePreferenceTest.php | returns an empty registry when neither file configures middleware
// Port: With no native with_middleware or Router::middleware declaration, routes gain no global/group guards and no middleware graph nodes.
#[test]
fn absent_middleware_configuration_does_not_invent_guards() {
    let s = run(r#"
        fn app() { let _ = laravel::Application::configure(); }
        fn routes(r: &mut Router) {
            r.get("/plain", handler);
            r.prefix("api").group(|r| { r.post("/records", handler); });
        }
    "#);
    assert_eq!(routes(&s), vec!["GET /plain", "POST /api/records"]);
    for node in s.graph.nodes.iter().filter(|n| n.kind == "route") {
        assert_eq!(node.data["middleware"], serde_json::json!([]));
    }
    assert!(s.graph.nodes.iter().all(|n| n.kind != "middleware"));
    assert!(s.graph.edges.iter().all(|e| e.label != "guarded by"));
}
