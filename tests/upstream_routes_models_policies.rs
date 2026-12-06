use laravel_brain::{graph::Scan, scan};
use std::fs;
fn run(body: &str) -> Scan {
    let p = tempfile::tempdir().unwrap();
    fs::create_dir(p.path().join("src")).unwrap();
    fs::write(
        p.path().join("Cargo.toml"),
        "[package]\nname='policy-parity'\nversion='0.1.0'\n[dependencies]\nlaravel-rust='=0.2.0'\n",
    )
    .unwrap();
    fs::write(p.path().join("src/lib.rs"), body).unwrap();
    scan(p.path()).unwrap()
}
// Upstream: PolicyAnalyzerTest.php | resolves a policy by the App\\Models → App\\Policies convention
// Upstream: PolicyAnalyzerTest.php | resolves a nested-namespace model to a flat App\\Policies policy by convention
// Upstream: PolicyAnalyzerTest.php | wires a model → policy edge into the graph
// Port: Rust policies explicitly declare their subject in #[policy] ability signatures; conventional names remain supported without guessing based on names. Canonical Rust declaration IDs are type:: paths.
#[test]
fn typed_policy_subject_crosses_namespaces_and_preserves_graph_contract() {
    let s = run(
        r#"mod models{use laravel::model::model;#[model]pub struct User{pub id:i64}pub mod billing{use laravel::model::model;#[model]pub struct Invoice{pub id:i64}}}mod policies{pub struct InvoicePolicy;#[laravel::auth::policy]impl InvoicePolicy{pub fn update(user:&crate::models::User,invoice:&crate::models::billing::Invoice)->bool{true}}}"#,
    );
    let policy = s
        .graph
        .nodes
        .iter()
        .find(|n| n.id == "type::crate::policies::InvoicePolicy")
        .unwrap();
    assert_eq!(policy.kind, "policy");
    let edges = s
        .graph
        .edges
        .iter()
        .filter(|e| e.kind == "model-to-policy")
        .collect::<Vec<_>>();
    assert_eq!(edges.len(), 1);
    assert_eq!(edges[0].source, "model::crate::models::billing::Invoice");
    assert_eq!(edges[0].target, policy.id);
    assert_eq!(edges[0].label, "authorized by");
}
// Upstream: PolicyAnalyzerTest.php | recognises an aliased Gate facade import in a registration
// Port: Rust has no Gate registration: its actual framework policy attribute can be imported under an alias and still declares a typed model policy.
#[test]
fn framework_policy_attribute_alias_is_resolved() {
    let s = run(
        "use laravel::auth::policy as access;use laravel::model::model;#[model]struct User{pub id:i64}#[model]struct Widget{pub id:i64}struct WidgetAccess;#[access]impl WidgetAccess{fn update(actor:&User,widget:&Widget)->bool{true}}",
    );
    assert!(
        s.graph
            .edges
            .iter()
            .any(|e| e.source == "model::crate::Widget"
                && e.target == "type::crate::WidgetAccess"
                && e.kind == "model-to-policy")
    );
}
// Upstream: PolicyAnalyzerTest.php | does not invent a policy for a model whose conventional policy is absent
// Upstream: PolicyAnalyzerTest.php | does not treat an unrelated ::policy() call as a Gate registration
#[test]
fn unrelated_policy_calls_and_naming_lookalikes_do_not_register_policies() {
    let s = run(
        "use laravel::model::model;#[model]struct User{pub id:i64}#[model]struct Gadget{pub id:i64}struct GadgetPolicy;impl GadgetPolicy{fn update(actor:&User,item:&Gadget)->bool{true}}struct Gate;impl Gate{fn policy(){}}fn boot(){Gate::policy();}",
    );
    assert!(!s.graph.nodes.iter().any(|n| n.kind == "policy"));
    assert!(!s.graph.edges.iter().any(|e| e.kind == "model-to-policy"));
}
// Upstream: PolicyAnalyzerTest.php | hangs the policy edge off the same model node as the fired-event edge
#[test]
fn policy_and_model_event_share_one_canonical_model() {
    let s = run(
        "use laravel::model::{model,Created};use laravel::event::{listener,Event};#[model]struct User{pub id:i64}#[model]struct Order{pub id:i64}#[listener]async fn placed(event:Event<Created<Order>>){}struct OrderPolicy;#[laravel::auth::policy]impl OrderPolicy{fn update(actor:&User,order:&Order)->bool{true}}",
    );
    assert_eq!(
        s.graph
            .nodes
            .iter()
            .filter(|n| n.id == "model::crate::Order")
            .count(),
        1
    );
    for kind in ["model-to-event", "model-to-policy"] {
        assert!(
            s.graph
                .edges
                .iter()
                .any(|e| e.source == "model::crate::Order" && e.kind == kind),
            "{kind}"
        );
    }
    assert!(
        !s.graph
            .edges
            .iter()
            .any(|e| e.source == "model::crate::User" && e.kind == "model-to-policy")
    );
}
#[test]
fn native_policy_can_have_multiple_subject_policies_without_php_map_overwrite() {
    let s = run(
        "use laravel::model::model;#[model]struct User{pub id:i64}#[model]struct Post{pub id:i64}struct AuthorPolicy;struct ModeratorPolicy;#[laravel::auth::policy]impl AuthorPolicy{fn update(actor:&User,post:&Post)->bool{true}}#[laravel::auth::policy]impl ModeratorPolicy{fn approve(actor:&User,post:&Post)->bool{true}}",
    );
    assert_eq!(
        s.graph
            .edges
            .iter()
            .filter(|e| e.source == "model::crate::Post" && e.kind == "model-to-policy")
            .count(),
        2
    );
}
