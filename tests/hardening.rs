use laravel_brain::{graph::Scan, scan};
use std::fs;
fn fixture(body: &str) -> tempfile::TempDir {
    let root = tempfile::tempdir().unwrap();
    fs::create_dir(root.path().join("src")).unwrap();
    fs::write(root.path().join("Cargo.toml"),"[package]\nname='hardening'\nversion='0.1.0'\nedition='2024'\n[dependencies]\nlaravel-rust='=0.2.0'\nserde_json='1'\naxum='0.8'\nsqlx='0.9'\nhtml-escape='0.2'\nreqwest='0.13'\n").unwrap();
    fs::write(
        root.path().join("src/lib.rs"),
        format!(
            r#"
use laravel::routing::Router;
use laravel::http::Request;
use laravel::model::model;
#[model(table="users")] pub struct User {{ pub id:i64 }}
pub fn routes(r:&mut Router) {{ r.post("/login", handler); }}
{body}
"#
        ),
    )
    .unwrap();
    root
}
fn run(body: &str) -> Scan {
    scan(fixture(body).path()).unwrap()
}
fn edge(scan: &Scan, from: &str, to: &str) -> bool {
    scan.graph
        .edges
        .iter()
        .any(|e| e.source == from && e.target == to)
}
fn issues(scan: &Scan) -> Vec<&serde_json::Value> {
    scan.graph
        .nodes
        .iter()
        .flat_map(|n| {
            n.data["security"]["issues"]
                .as_array()
                .into_iter()
                .flatten()
        })
        .map(|i| (i.to_string(), i))
        .collect::<std::collections::BTreeMap<_, _>>()
        .into_values()
        .collect()
}

#[test]
fn macro_payloads_and_function_pointers_reveal_real_calls() {
    let s = run(r#"
fn a()->i32{1} fn b()->i32{2} fn c()->i32{3} fn d()->i32{4}
pub fn handler(){
    use serde_json::json as object;
    let _=object!({"nested":[a(), {"value":b()}]});
    let _=laravel::inertia::props!{"value"=>c()};
    let callback:fn()->i32=d; callback();
}
"#);
    for target in ["a", "b", "c", "d"] {
        assert!(
            edge(&s, "fn::crate::handler", &format!("fn::crate::{target}")),
            "missing {target}"
        );
    }
}
#[test]
fn expression_forwarding_macro_is_bounded_and_traced() {
    let s = run(
        r#"macro_rules! forward {($value:expr)=>{{$value}};} fn work(){} pub fn handler(){forward!(work());}"#,
    );
    assert!(edge(&s, "fn::crate::handler", "fn::crate::work"));
    let s = run(
        r#"macro_rules! recurse {($value:expr)=>{recurse!($value)};} pub fn handler(){recurse!(1);}"#,
    );
    assert!(
        s.diagnostics
            .iter()
            .any(|d| d["code"] == "macro_expansion_limit")
    );
}
#[test]
fn alias_and_callback_resolution_and_reassignment() {
    let s = run(
        r#"type Account=User; fn one(){} fn two(){} fn visit(f:fn()){} pub fn handler(){let _=Account::query().get(); let mut f=one; f=two; f(); visit(one);}"#,
    );
    assert!(edge(&s, "fn::crate::handler", "model::crate::User"));
    assert!(edge(&s, "fn::crate::handler", "fn::crate::two"));
    assert!(
        s.graph
            .edges
            .iter()
            .any(|e| e.source == "fn::crate::handler"
                && e.target == "fn::crate::one"
                && e.kind == "callback")
    );
}
#[test]
fn tainted_mass_assignment_and_html_report_evidence_and_highest_severity() {
    let s = run(
        r#"pub fn handler(request:Request){let data=request.all(); User::create(data); let text=request.input("name"); let _=axum::response::Html(format!("<p>{}</p>",text));}"#,
    );
    let all = issues(&s);
    for rule in [
        "MASS_ASSIGNMENT",
        "UNVALIDATED_INPUT",
        "XSS_DIRECT_OUTPUT",
        "MISSING_THROTTLE",
        "PUBLIC_WRITE",
    ] {
        assert!(
            all.iter().any(|i| i["type"] == rule),
            "missing {rule}: {all:?}"
        );
    }
    assert!(
        all.iter()
            .all(|i| i["line"].as_u64().unwrap_or(0) > 0 && i["file"] == "src/lib.rs")
    );
    assert_eq!(
        s.manifest["tabs"]
            .as_array()
            .unwrap()
            .iter()
            .find(|t| t["label"] == "POST /login")
            .unwrap()["riskLevel"],
        "critical"
    );
}
#[test]
fn validated_fields_json_and_bound_sql_are_not_reported_as_injection() {
    let s = run(
        r#"pub fn handler(request:Request){let data=request.validate(rules()); User::create(data); let name=request.input("name"); let _=serde_json::json!({"name":name}); let _=laravel::db::query!("SELECT * FROM users WHERE name = ?",name);}"#,
    );
    assert!(!issues(&s).iter().any(|i| {
        [
            "MASS_ASSIGNMENT",
            "UNVALIDATED_INPUT",
            "XSS_DIRECT_OUTPUT",
            "SQL_INJECTION",
        ]
        .contains(&i["type"].as_str().unwrap())
    }));
}
#[test]
fn lookalike_methods_are_not_request_sources_and_reassignment_is_respected() {
    let s = run(
        r#"struct Report; impl Report{fn all(&self)->String{String::new()}} pub fn handler(report:Report,request:Request){User::create(report.all());let mut text=request.input("x");text=String::from("fixed"); let _=axum::response::Html(text);}"#,
    );
    assert!(!issues(&s).iter().any(|i| {
        ["MASS_ASSIGNMENT", "UNVALIDATED_INPUT", "XSS_DIRECT_OUTPUT"]
            .contains(&i["type"].as_str().unwrap())
    }));
}

#[test]
fn security_follows_helpers_merges_branches_and_handles_implicit_format_captures() {
    let s = run(
        r#"fn echo(text:String){let _=axum::response::Html(format!("<b>{text}</b>"));} pub fn handler(request:Request){let mut text=request.input("x"); if flag(){text="safe";} echo(text);}"#,
    );
    assert!(issues(&s).iter().any(|i| i["type"] == "XSS_DIRECT_OUTPUT"));
    let s = run(
        r#"fn echo(text:String){let _=axum::response::Html(text);} pub fn handler(request:Request){let mut text=request.input("x");if flag(){text="a";}else{text="b";}echo(text);}"#,
    );
    assert!(!issues(&s).iter().any(|i| i["type"] == "XSS_DIRECT_OUTPUT"));
}
#[test]
fn sql_text_is_distinguished_from_bound_parameters() {
    let s = run(
        r#"pub fn handler(request:Request){let name=request.input("name"); sqlx::query(format!("SELECT * FROM users WHERE name = '{name}'"));}"#,
    );
    assert!(issues(&s).iter().any(|i| i["type"] == "SQL_INJECTION"));
}
#[test]
fn trait_dispatch_is_possible_and_ambiguous_implementations_never_choose_last() {
    let s = run(
        r#"trait Send{fn send(&self);}struct A;struct B;impl Send for A{fn send(&self){}}impl Send for B{fn send(&self){}}pub fn handler(sender:&dyn Send){sender.send();}"#,
    );
    for target in ["A", "B"] {
        assert!(
            s.graph
                .edges
                .iter()
                .any(|e| e.source == "fn::crate::handler"
                    && e.target == format!("fn::crate::{target}::send")
                    && e.kind == "possible-call")
        );
    }
    assert!(
        s.diagnostics
            .iter()
            .any(|d| d["code"] == "dynamic_dispatch_candidates")
    );
    let s = run(
        r#"trait X{fn send(&self);}trait Y{fn send(&self);}trait Z{fn send(&self);}struct A;impl X for A{fn send(&self){}}impl Y for A{fn send(&self){}}impl Z for A{fn send(&self){}}pub fn handler(a:A){a.send();}"#,
    );
    assert!(!edge(&s, "fn::crate::handler", "fn::crate::A::send"));
}
#[test]
fn source_path_modules_are_followed_but_cannot_escape_project() {
    let root = fixture("#[path=\"custom.rs\"] mod custom; pub fn handler(){custom::work();}");
    fs::write(root.path().join("src/custom.rs"), "pub fn work(){}").unwrap();
    assert!(edge(
        &scan(root.path()).unwrap(),
        "fn::crate::handler",
        "fn::crate::custom::work"
    ));
    let outside = tempfile::NamedTempFile::new().unwrap();
    fs::write(
        root.path().join("src/lib.rs"),
        format!(
            "#[path={:?}] mod escaped;",
            outside.path().to_str().unwrap()
        ),
    )
    .unwrap();
    assert!(scan(root.path()).is_err());
}

#[test]
fn prelude_and_throttle_builders_resolve_and_lookalikes_do_not_suppress_rules() {
    let root = fixture(
        r#"use laravel::prelude::*;pub fn handler(request:Request){let _=axum::response::Html(request.input("x"));}"#,
    );
    let file = root.path().join("src/lib.rs");
    let text=fs::read_to_string(&file).unwrap().replace("r.post(\"/login\", handler);","r.post(\"/login\", handler).middleware(laravel::http::middleware::Throttle::per_minute(6).bucket(\"login\"));").replace("use laravel::http::Request;","");
    fs::write(file, text).unwrap();
    let s = scan(root.path()).unwrap();
    assert!(issues(&s).iter().any(|i| i["type"] == "XSS_DIRECT_OUTPUT"));
    assert!(!issues(&s).iter().any(|i| i["type"] == "MISSING_THROTTLE"));
}
#[test]
fn local_globs_resolve_unique_targets_and_reject_collisions() {
    let s = run(r#"mod services{pub fn work(){}}use services::*;pub fn handler(){work();}"#);
    assert!(edge(&s, "fn::crate::handler", "fn::crate::services::work"));
    let s = run(
        r#"mod a{pub fn work(){}}mod b{pub fn work(){}}use a::*;use b::*;pub fn handler(){work();}"#,
    );
    assert!(!edge(&s, "fn::crate::handler", "fn::crate::a::work"));
    assert!(!edge(&s, "fn::crate::handler", "fn::crate::b::work"));
}

#[test]
fn common_framework_macros_trace_value_expressions_and_match_guards() {
    let s = run(
        r#"fn work()->i32{1} pub fn handler(){let _=laravel::db::values!{value:work()};let _=laravel::view::data!{value=>work()};let _=matches!(1, x if work()==x);let _=laravel::db::query!("SELECT ?",work());}"#,
    );
    assert!(edge(&s, "fn::crate::handler", "fn::crate::work"));
    assert!(!s.diagnostics.iter().any(|d| d["code"] == "opaque_macro"));
}
#[test]
fn checked_rate_limit_and_auth_extractor_are_recognized_without_substring_guessing() {
    let s = run(
        r#"pub async fn handler(laravel::auth::Authenticated(user):laravel::auth::Authenticated<User>)->Result<(),Error>{laravel::rate_limit::check("login",limit()).await??;Ok(())}"#,
    );
    assert!(
        !issues(&s)
            .iter()
            .any(|i| ["MISSING_THROTTLE", "PUBLIC_WRITE"].contains(&i["type"].as_str().unwrap()))
    );
    let s = run(
        r#"pub async fn handler(){if maybe(){laravel::rate_limit::check("login",limit()).await;} }"#,
    );
    assert!(issues(&s).iter().any(|i| i["type"] == "MISSING_THROTTLE"));
}
#[test]
fn removing_auth_middleware_restores_public_write_warning() {
    let root = fixture("pub fn handler(){}");
    let file = root.path().join("src/lib.rs");
    fs::write(&file,fs::read_to_string(&file).unwrap().replace("r.post(\"/login\", handler);","r.middleware(laravel::auth::Authenticate).group(|r|{r.post(\"/login\",handler).without_middleware(laravel::auth::Authenticate);});")).unwrap();
    let s = scan(root.path()).unwrap();
    assert!(issues(&s).iter().any(|i| i["type"] == "PUBLIC_WRITE"));
}
#[test]
fn conditional_pointer_assignment_does_not_claim_a_unique_target() {
    let s = run("fn a(){}fn b(){}pub fn handler(){let mut f=a;if flag(){f=b;}f();}");
    assert!(!edge(&s, "fn::crate::handler", "fn::crate::b"));
    assert!(
        s.diagnostics
            .iter()
            .any(|d| d["code"] == "unresolved_dynamic_call")
    );
}
#[test]
fn explicit_security_configuration_is_scoped_to_route_rules() {
    let root = fixture(
        r#"pub fn handler(request:Request){let _=axum::response::Html(request.input("x"));}"#,
    );
    let manifest = root.path().join("Cargo.toml");
    fs::write(
        &manifest,
        fs::read_to_string(&manifest).unwrap()
            + "\n[package.metadata.laravel-brain.security]\ntrusted-write-uris=['/login']\n",
    )
    .unwrap();
    let s = scan(root.path()).unwrap();
    assert!(!issues(&s).iter().any(|i| i["type"] == "PUBLIC_WRITE"));
    assert!(issues(&s).iter().any(|i| i["type"] == "XSS_DIRECT_OUTPUT"));
}

#[test]
fn security_tracks_model_methods_local_closures_and_function_pointers() {
    let s = run(
        r#"fn sink(text:String){let _=axum::response::Html(text);} pub fn handler(request:Request,user:User){user.fill(request.all());let echo=|value|axum::response::Html(value);echo(request.input("x"));let callback=sink;callback(request.input("y"));}"#,
    );
    assert!(issues(&s).iter().any(|i| i["type"] == "MASS_ASSIGNMENT"));
    assert!(
        issues(&s)
            .iter()
            .filter(|i| i["type"] == "XSS_DIRECT_OUTPUT")
            .count()
            >= 2
    );
}

#[test]
fn rendered_templates_flag_explicit_raw_html_but_not_escaped_output() {
    let root = fixture(
        r#"pub fn handler(){laravel::view::view("profile",laravel::view::data!{name=>"name"});}"#,
    );
    fs::create_dir_all(root.path().join("resources/views")).unwrap();
    fs::write(
        root.path().join("resources/views/profile.html"),
        "{{ name }}\n{# {{ ignored | safe }} #}\n{{ biography | safe }}\n",
    )
    .unwrap();
    let s = scan(root.path()).unwrap();
    let raw: Vec<_> = issues(&s)
        .into_iter()
        .filter(|i| i["type"] == "XSS_TEMPLATE_UNESCAPED")
        .collect();
    assert_eq!(raw.len(), 1);
    assert_eq!(raw[0]["line"], 3);
    assert_eq!(raw[0]["confidence"], "syntax-review");
}

#[test]
fn finite_dynamic_view_choices_are_kept_as_possible_targets() {
    let s = run(
        r#"pub fn handler(){let page=if flag(){"one"}else{"two"};laravel::inertia::render(page,laravel::inertia::props!{});}"#,
    );
    for page in ["one", "two"] {
        assert!(edge(
            &s,
            "fn::crate::handler",
            &format!("view::inertia::{page}")
        ));
    }
}

#[test]
fn audit_single_question_mark_does_not_enforce_the_rate_limit() {
    let s = run(
        r#"pub async fn handler()->Result<(),Error>{let _=laravel::rate_limit::check("login",limit()).await?;Ok(())}"#,
    );
    assert!(issues(&s).iter().any(|i| i["type"] == "MISSING_THROTTLE"));
}
#[test]
fn audit_late_guard_does_not_cover_an_earlier_write() {
    let s = run(
        r#"pub async fn handler()->Result<(),Error>{let _=User::create(data()).await?;laravel::rate_limit::check("login",limit()).await??;Ok(())}"#,
    );
    assert!(issues(&s).iter().any(|i| i["type"] == "MISSING_THROTTLE"));
}
#[test]
fn audit_route_and_mcp_security_include_reachable_helper_findings_once() {
    let root = fixture(
        r#"fn render(text:String){let _=axum::response::Html(text);} pub fn handler(request:Request){render(request.input("name"));}"#,
    );
    let file = root.path().join("snapshot.json");
    let s = laravel_brain::store::rescan(root.path(), &file).unwrap();
    assert!(
        s.graph.nodes.iter().all(|n| n
            .data
            .get("security")
            .is_none_or(|sec| sec["issues"].is_array())),
        "security objects must satisfy the upstream inspector contract"
    );
    let route = s.graph.nodes.iter().find(|n| n.kind == "route").unwrap();
    assert_eq!(route.data["security"]["riskLevel"], "critical");
    assert!(
        route.data["security"]["issues"]
            .as_array()
            .unwrap()
            .iter()
            .any(|i| i["type"] == "XSS_DIRECT_OUTPUT")
    );
    let results = laravel_brain::mcp::tool(
        root.path(),
        &file,
        "brain_get_route_security",
        &serde_json::json!({"riskLevel":"critical","uriContains":"login"}),
    )
    .unwrap();
    assert_eq!(results["count"], 1);
    assert_eq!(results["routes"][0]["uri"], "/login");
    let no_match = laravel_brain::mcp::tool(
        root.path(),
        &file,
        "brain_get_route_security",
        &serde_json::json!({"uriContains":"absent"}),
    )
    .unwrap();
    assert_eq!(no_match["count"], 0);
    let tab = s.manifest["tabs"]
        .as_array()
        .unwrap()
        .iter()
        .find(|t| t["label"] == "POST /login")
        .unwrap();
    assert_eq!(
        tab["securityCount"], 3,
        "one HTML finding plus the two route rules, without counting copied findings twice"
    );
}
#[test]
fn audit_unsupported_route_name_modifier_is_reported() {
    let root = fixture("pub fn handler(){}");
    let file = root.path().join("src/lib.rs");
    fs::write(
        &file,
        fs::read_to_string(&file).unwrap().replace(
            "r.post(\"/login\", handler);",
            "r.post(\"/login\",handler).name(\"login\");",
        ),
    )
    .unwrap();
    let s = scan(root.path()).unwrap();
    assert!(
        s.diagnostics
            .iter()
            .any(|d| d["code"] == "unsupported_route_name")
    );
}

#[test]
fn event_and_job_metadata_match_rust_transaction_and_attribute_semantics() {
    let s = run(r#"
use laravel::event::{Event,listener};
#[derive(Event)] #[event(at_dispatch)] pub struct Immediate;
#[derive(Event)] pub struct Deferred;
#[listener(at_dispatch)] pub fn early(_: Event<Deferred>) {}
#[listener(queued, queue="emails")] pub async fn late(_: Event<Immediate>) {}
pub mod jobs {
    #[derive(laravel::queue::Queueable)] pub struct Task;
    #[laravel::queue::job(tries=3, max_errors=2, timeout=std::time::Duration::from_secs(30), backoff=5.seconds(), retry_for=runtime_duration())]
    impl Task { pub async fn handle(self) {} }
}
fn handler() {}
"#);
    let get = |id: &str| &s.graph.nodes.iter().find(|n| n.id == id).unwrap().data;
    assert_eq!(get("type::crate::Immediate")["event"]["deferred"], false);
    assert_eq!(
        get("type::crate::Immediate")["event"]["observableBeforeCommit"],
        false // queued.rs:27-29: queued listener jobs still wait for transaction commit.
    );
    assert_eq!(
        get("type::crate::Deferred")["event"]["observableBeforeCommit"],
        true
    );
    assert_eq!(get("fn::crate::early")["listener"]["deferred"], false);
    let job = &get("type::crate::jobs::Task")["job"];
    assert_eq!(job["timeout"], 30);
    assert_eq!(job["backoff"], 5);
    assert_eq!(job["maxExceptions"], 2);
    assert!(
        job["dynamic"]
            .as_array()
            .unwrap()
            .contains(&serde_json::json!("retry_for"))
    );
}

#[test]
fn manual_transactions_end_at_commit_and_do_not_capture_later_calls() {
    let s = run(r#"
use laravel::db;
fn inside() {} fn outside() {} fn rolled_back() {}
async fn handler() {
    let mut tx = db::begin().await?;
    inside();
    tx.commit().await?;
    outside();
    { let tx = db::begin().await?; rolled_back(); }
    outside();
}
"#);
    let get = |id: &str| &s.graph.nodes.iter().find(|n| n.id == id).unwrap().data;
    assert_eq!(
        get("fn::crate::inside")["regions"][0]["kind"],
        "transaction"
    );
    assert_eq!(
        get("fn::crate::rolled_back")["regions"][0]["kind"],
        "transaction"
    );
    assert!(get("fn::crate::outside")["regions"].is_null());
    assert_ne!(
        get("fn::crate::inside")["regions"][0]["id"],
        get("fn::crate::rolled_back")["regions"][0]["id"]
    );
}

#[test]
fn supported_macro_control_flow_contributes_to_flow_and_complexity() {
    let s = run(r#"
macro_rules! guarded { ($value:expr) => {{ if $value { hit(); } else { miss(); } }}; }
fn hit() {} fn miss() {}
fn handler() { guarded!(true); }
"#);
    let data = &s
        .graph
        .nodes
        .iter()
        .find(|n| n.id == "fn::crate::handler")
        .unwrap()
        .data;
    assert!(data["metrics"]["cyclomaticComplexity"].as_u64().unwrap() >= 2);
    let flow = data["flowSteps"].to_string();
    assert!(flow.contains("\"type\":\"if\"") && flow.contains("hit"));
}

#[test]
fn recursive_template_dependencies_are_confined_and_dynamic_targets_are_reported() {
    let root = fixture(r#"fn handler(){laravel::view::view("page",());}"#);
    fs::create_dir_all(root.path().join("resources/views/layouts")).unwrap();
    fs::write(root.path().join("resources/views/page.html"),r#"{% extends "layouts.app" %}{% include "card.html" %}{% include computed %}{# {% include "hidden" %} #}{% raw %}{% include "raw" %}{% endraw %}"#).unwrap();
    fs::write(
        root.path().join("resources/views/layouts/app.html"),
        r#"{% include "page" %}"#,
    )
    .unwrap();
    fs::write(
        root.path().join("resources/views/card.html"),
        "{{ value | safe }}",
    )
    .unwrap();
    let s = scan(root.path()).unwrap();
    assert!(edge(
        &s,
        "view::template::page",
        "view::template::card.html"
    ));
    assert!(edge(
        &s,
        "view::template::layouts.app",
        "view::template::page"
    ));
    assert!(
        s.diagnostics
            .iter()
            .any(|d| d["code"] == "dynamic_template_dependency")
    );
    assert!(
        !s.graph
            .nodes
            .iter()
            .any(|n| n.id.ends_with("::hidden") || n.id.ends_with("::raw"))
    );
    let route = s.graph.nodes.iter().find(|n| n.kind == "route").unwrap();
    assert!(
        route.data["security"]["issues"]
            .as_array()
            .unwrap()
            .iter()
            .any(|i| i["type"] == "XSS_TEMPLATE_UNESCAPED")
    );
}

#[test]
fn html_sanitizing_does_not_clear_sql_or_redirect_taint() {
    let s = run(r#"
async fn handler(req:Request) {
    let value=html_escape::encode_text(req.input("value"));
    let _=sqlx::query(&value);
    let _=axum::response::Html(value);
    let _=axum::response::Redirect::to(req.input("next"));
    let _=reqwest::get(req.input("url")).await;
}
"#);
    let rules = issues(&s)
        .iter()
        .filter_map(|i| i["type"].as_str())
        .collect::<Vec<_>>();
    assert!(rules.contains(&"SQL_INJECTION"));
    assert!(!rules.contains(&"XSS_DIRECT_OUTPUT"));
    assert!(rules.contains(&"OPEN_REDIRECT"));
    assert!(rules.contains(&"SSRF"));
}

#[test]
fn container_lookalikes_do_not_invent_bindings_and_conditional_factories_are_explicit() {
    let s = run(r#"
use laravel::container::{Registrar,resolve};
pub struct Service; pub struct Fake;
impl Fake { fn with_services(&self, f:impl Fn(&Fake)) {} fn singleton<T>(&self,x:T) {} }
fn unrelated(fake:Fake) { fake.with_services(|fake| { fake.singleton(Service); }); }
fn register(app:&mut Registrar, enabled:bool) { if enabled {app.singleton(|_|async{Ok(Service)});} }
async fn handler(){let _=resolve::<Service>().await;}
"#);
    let unrelated = s
        .graph
        .nodes
        .iter()
        .find(|n| n.id == "fn::crate::unrelated")
        .unwrap();
    assert!(unrelated.data["bindings"].is_null());
    assert!(
        s.diagnostics
            .iter()
            .any(|d| d["code"] == "dynamic_container_binding")
    );
    assert!(
        s.graph
            .edges
            .iter()
            .any(|e| e.source == "fn::crate::handler"
                && e.target == "type::crate::Service"
                && e.kind == "container-resolves")
    );
}

#[test]
fn polymorphic_relations_expand_declared_enum_targets_without_losing_many_to_many() {
    let s = run(r#"
use laravel::model::{morph,MorphTo,MorphToMany,MorphedByMany};
#[morph] pub enum Subject { User(User), Video(Video) }
#[model] pub struct Video {pub id:i64}
#[model] pub struct Comment {pub id:i64, #[morph_to] pub subject:MorphTo<Subject>}
#[model] pub struct Tag {pub id:i64, #[morphed_by_many(Link::subject)] pub users:MorphedByMany<User>}
#[model] pub struct Article {pub id:i64, #[morph_to_many(Link::subject)] pub tags:MorphToMany<Tag>}
fn handler() {}
"#);
    for (from, to, label) in [
        ("Comment", "User", "morphTo"),
        ("Comment", "Video", "morphTo"),
        ("Tag", "User", "morphedByMany"),
        ("Article", "Tag", "morphToMany"),
    ] {
        assert!(
            s.graph
                .edges
                .iter()
                .any(|e| e.source == format!("model::crate::{from}")
                    && e.target == format!("model::crate::{to}")
                    && e.label == label),
            "missing {from} {label} {to}"
        );
    }
}

#[test]
fn composed_http_and_cache_options_keep_real_urls_units_and_operation_counts() {
    let s = run(r#"
use laravel::{http::client,cache};
async fn handler() {
    client::base_url("https://example.test/v1").timeout(5.seconds()).retry(3,1.seconds()).get("/orders").send().await;
    cache::store("redis")?.remember("orders",2.minutes(),async||Ok(1)).await;
    cache::put("count",1,std::time::Duration::from_secs(45)).await;
}
"#);
    let data = &s
        .graph
        .nodes
        .iter()
        .find(|n| n.id == "fn::crate::handler")
        .unwrap()
        .data;
    let calls = data["httpCalls"].as_array().unwrap();
    assert_eq!(calls.len(), 1);
    assert_eq!(calls[0]["url"], "https://example.test/v1/orders");
    assert_eq!(calls[0]["timeout"], 5);
    assert_eq!(calls[0]["retryTimes"], 3);
    let ops = data["cacheOps"].as_array().unwrap();
    assert!(
        ops.iter()
            .any(|o| o["method"] == "remember" && o["ttl"] == 120 && o["store"] == "redis")
    );
    assert!(ops.iter().any(|o| o["method"] == "put" && o["ttl"] == 45));
}

#[test]
fn job_groups_include_unit_jobs_vectors_and_chained_appends_in_source_order() {
    let s = run(r#"
pub mod jobs { #[derive(laravel::queue::Queueable)] pub struct First; #[derive(laravel::queue::Queueable)] pub struct Second; }
async fn handler() {
    laravel::queue::chain(vec![jobs::First]).then(jobs::Second).dispatch().await;
}
"#);
    let region = |id: &str| {
        s.graph.nodes.iter().find(|n| n.id == id).unwrap().data["regions"]
            .as_array()
            .unwrap()
            .iter()
            .find(|r| r["kind"] == "chain")
            .unwrap()
    };
    let a = region("type::crate::jobs::First");
    let b = region("type::crate::jobs::Second");
    assert_eq!(a["id"], b["id"]);
    assert_eq!(a["position"], 0);
    assert_eq!(b["position"], 1);
}

#[test]
fn explicit_listener_registration_connects_plain_functions_and_at_dispatch_timing() {
    let s = run(r#"
use laravel::event::{Event,Dispatcher};
#[derive(Event)] pub struct Changed;
fn plain(_:Event<Changed>) {}
fn register(events:&mut Dispatcher){events.listen_at_dispatch(plain);}
fn handler() {}
"#);
    assert!(
        s.graph
            .edges
            .iter()
            .any(|e| e.source == "type::crate::Changed"
                && e.target == "fn::crate::plain"
                && e.kind == "event-to-listener")
    );
    let event = &s
        .graph
        .nodes
        .iter()
        .find(|n| n.id == "type::crate::Changed")
        .unwrap()
        .data;
    assert_eq!(event["event"]["observableBeforeCommit"], true);
    assert_eq!(event["event"]["listenerCount"], 1);
}
