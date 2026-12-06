mod upstream_lifecycle_support;
use laravel_brain::{graph::Scan, scan};
use upstream_lifecycle_support::*;
fn fixture(settings: &str) -> Scan {
    let root = project(
        "pub mod actions;pub mod handlers{pub fn index(){crate::actions::CreateOrder.handle();}}pub mod services{pub struct OrderPricing;impl OrderPricing{pub fn calculate(&self){}}}",
    );
    write(
        root.path(),
        "src/actions/mod.rs",
        "pub struct CreateOrder;impl CreateOrder{pub fn handle(&self){}}pub struct ShipOrder;impl ShipOrder{pub fn execute(&self){}}pub struct ArchiveOrder;impl ArchiveOrder{pub fn handle(&self){}pub fn execute(&self){}}pub mod orders;#[derive(laravel::queue::Queueable)]pub struct SendInvoiceJob;#[laravel::queue::job]impl SendInvoiceJob{pub async fn handle(self){}}#[laravel::input]pub struct StoreOrderRequest{pub name:String}impl StoreOrderRequest{pub fn handle(&self){}}",
    );
    write(
        root.path(),
        "src/actions/orders.rs",
        "pub struct RefundOrder;impl RefundOrder{fn handle(&self){}pub fn call(&self){}}",
    );
    config(root.path(), settings);
    scan(root.path()).unwrap()
}
fn actions(s: &Scan) -> usize {
    s.graph
        .nodes
        .iter()
        .filter(|n| n.kind == "action_class" && n.id.starts_with("type::"))
        .count()
}
// Upstream: ActionClassesTest.php | classifies a class under Actions/ as its own kind rather than a service
// Upstream: ActionClassesTest.php | is on by default
#[test]
fn action_placement_recognizes_four_eligible_classes() {
    assert_eq!(actions(&fixture("")), 4);
}
// Upstream: ActionClassesTest.php | recognises none when it is off, with the roots left alone
// Upstream: ActionClassesTest.php | reads the flag from laravel-brain.actions.enabled
#[test]
fn disabling_actions_preserves_services() {
    let on = fixture(
        "\n[package.metadata.laravel-brain.actions]\nenabled=true\npaths=['src/actions']\n",
    );
    let off = fixture(
        "\n[package.metadata.laravel-brain.actions]\nenabled=false\npaths=['src/actions']\n",
    );
    assert_eq!(actions(&on), 4);
    assert_eq!(actions(&off), 0);
    assert_eq!(
        node(&off, "type::crate::actions::CreateOrder").kind,
        "service"
    );
}
// Upstream: ActionClassesTest.php | leaves the controller-action kind alone
#[test]
fn action_switch_does_not_reclassify_controllers() {
    for settings in ["", "\n[package.metadata.laravel-brain.actions]\npaths=[]\n"] {
        let s = fixture(settings);
        assert_eq!(node(&s, "fn::crate::handlers::index").kind, "action");
    }
}
// Upstream: ActionClassesTest.php | only ever takes nodes that would otherwise be plain services
#[test]
fn action_switch_only_transfers_service_nodes() {
    let on = fixture("");
    let off = fixture("\n[package.metadata.laravel-brain.actions]\npaths=[]\n");
    assert_eq!(on.graph.nodes.len(), off.graph.nodes.len());
    for n in &on.graph.nodes {
        let old = node(&off, &n.id);
        if n.kind == "action_class" {
            assert_eq!(old.kind, "service");
        } else {
            assert_eq!(n.kind, old.kind);
        }
    }
}
// Upstream: ActionClassesTest.php | finds action classes in nested subdirectories
#[test]
fn nested_action_is_classified() {
    assert_eq!(
        node(&fixture(""), "type::crate::actions::orders::RefundOrder").kind,
        "action_class"
    );
}
// Upstream: ActionClassesTest.php | leaves a class outside the action roots as a service
// Upstream: ActionClassesTest.php | answers nothing for a file outside the action roots
#[test]
fn unrelated_service_has_no_action_metadata() {
    let s = fixture("");
    let n = node(&s, "type::crate::services::OrderPricing");
    assert_eq!(n.kind, "service");
    assert!(n.data.get("entryMethod").is_none());
}
// Upstream: ActionClassesTest.php | keeps a job that happens to live under Actions/
#[test]
fn job_in_actions_keeps_its_kind() {
    let s = fixture("");
    assert_eq!(node(&s, "type::crate::actions::SendInvoiceJob").kind, "job");
    assert_eq!(
        node(&s, "fn::crate::actions::SendInvoiceJob::handle").kind,
        "job"
    );
}
// Upstream: ActionClassesTest.php | keeps a form request that happens to live under Actions/
#[test]
fn validated_input_in_actions_keeps_its_kind() {
    let s = fixture("");
    assert_eq!(
        node(&s, "type::crate::actions::StoreOrderRequest").kind,
        "validation_request"
    );
    assert_eq!(
        node(&s, "fn::crate::actions::StoreOrderRequest::handle").kind,
        "validation_request"
    );
}
// Upstream: ActionClassesTest.php | turns the kind off entirely when the configured paths are empty
#[test]
fn empty_action_roots_disable_classification() {
    assert_eq!(
        actions(&fixture(
            "\n[package.metadata.laravel-brain.actions]\npaths=[]\n"
        )),
        0
    );
}
// Upstream: ActionClassesTest.php | recognises action classes when it is on, with the roots left alone
// Upstream: ActionClassesTest.php | reads the action roots from laravel-brain.actions.paths
// Upstream: ActionClassesTest.php | treats the flag as on when the published config predates it
#[test]
fn configured_action_roots_work_with_or_without_enable_flag() {
    for settings in [
        "\n[package.metadata.laravel-brain.actions]\npaths=['src/actions']\n",
        "\n[package.metadata.laravel-brain.actions]\npaths=['src/actions']\nenabled=true\n",
    ] {
        assert_eq!(actions(&fixture(settings)), 4);
    }
}
// Upstream: ActionClassesTest.php | gives back exactly the graph a scan without the kind produces
#[test]
fn disabled_actions_match_empty_roots() {
    let a = fixture(
        "\n[package.metadata.laravel-brain.actions]\npaths=['src/actions']\nenabled=false\n",
    );
    let b = fixture("\n[package.metadata.laravel-brain.actions]\npaths=[]\n");
    assert_eq!(
        a.graph
            .nodes
            .iter()
            .map(|n| (&n.id, &n.kind))
            .collect::<Vec<_>>(),
        b.graph
            .nodes
            .iter()
            .map(|n| (&n.id, &n.kind))
            .collect::<Vec<_>>()
    );
}
// Upstream: ActionClassesTest.php | surfaces the single entry method the class is invoked through
// Port: Rust uses the explicit callable entry method call() in place of PHP's magic __invoke().
#[test]
fn action_entry_methods_cover_all_original_dataset_variants() {
    let s = fixture("");
    for (owner, method) in [
        ("CreateOrder", "handle"),
        ("ShipOrder", "execute"),
        ("orders::RefundOrder", "call"),
    ] {
        assert_eq!(
            node(&s, &format!("type::crate::actions::{owner}")).data["entryMethod"],
            method
        );
    }
}
// Upstream: ActionClassesTest.php | claims no entry method when the class declares more than one
#[test]
fn multiple_public_entries_remain_ambiguous() {
    assert!(
        node(&fixture(""), "type::crate::actions::ArchiveOrder")
            .data
            .get("entryMethod")
            .is_none()
    );
}
// Upstream: ActionClassesTest.php | does not count a non-public method as a way in
#[test]
fn private_handle_does_not_hide_public_call() {
    assert_eq!(
        node(&fixture(""), "type::crate::actions::orders::RefundOrder").data["entryMethod"],
        "call"
    );
}
// Upstream: ActionClassesTest.php | labels the edge that invokes an action class
#[test]
fn action_invocation_is_labeled_runs() {
    let s = fixture("");
    let e = s
        .graph
        .edges
        .iter()
        .find(|e| {
            e.source == "fn::crate::handlers::index"
                && e.target == "fn::crate::actions::CreateOrder::handle"
        })
        .unwrap();
    assert_eq!(e.label, "runs");
}
fn package_actions(symlink: bool) -> Scan {
    let root = project(if symlink {
        "#[path=\"../vendor/billing/src/actions/mod.rs\"]pub mod package;"
    } else {
        "#[path=\"../packages/billing/src/actions/mod.rs\"]pub mod package;"
    });
    write(
        root.path(),
        "packages/billing/src/actions/mod.rs",
        "pub struct ChargeCard;impl ChargeCard{pub fn call(&self){}}",
    );
    if symlink {
        std::fs::create_dir_all(root.path().join("vendor")).unwrap();
        std::os::unix::fs::symlink(
            root.path().join("packages/billing"),
            root.path().join("vendor/billing"),
        )
        .unwrap();
    }
    config(
        root.path(),
        "\n[package.metadata.laravel-brain.actions]\npaths=['packages/*/src/actions']\n",
    );
    scan(root.path()).unwrap()
}
// Upstream: ActionClassesTest.php | expands a glob pattern so packages can hold action classes
#[test]
fn configured_glob_recognizes_package_actions() {
    let s = package_actions(false);
    assert_eq!(
        node(&s, "type::crate::package::ChargeCard").kind,
        "action_class"
    );
    assert_eq!(
        node(&s, "type::crate::package::ChargeCard").data["entryMethod"],
        "call"
    );
}
// Upstream: ActionClassesTest.php | recognises a file reached through a symlinked package directory
#[test]
fn symlink_spelling_uses_the_same_action_root() {
    let s = package_actions(true);
    assert_eq!(
        node(&s, "type::crate::package::ChargeCard").kind,
        "action_class"
    );
    assert_eq!(
        node(&s, "type::crate::package::ChargeCard").data["entryMethod"],
        "call"
    );
}
// Upstream: ActionClassesTest.php | anchors containment at the project root instead of matching a substring
#[test]
fn action_roots_do_not_claim_other_projects() {
    assert_eq!(
        actions(&fixture(
            "\n[package.metadata.laravel-brain.actions]\npaths=['/somewhere/else/src/actions']\n"
        )),
        0
    );
}
// Upstream: ActionClassesTest.php | produces no action classes when the configured roots hold nothing eligible
#[test]
fn model_root_does_not_turn_models_into_actions() {
    let root = project("pub mod models;pub mod handlers{pub fn index(){}}");
    write(
        root.path(),
        "src/models/mod.rs",
        "use laravel::model::model;#[model(table=\"users\")]pub struct User{pub id:i64}impl User{pub fn handle(&self){}}",
    );
    config(
        root.path(),
        "\n[package.metadata.laravel-brain.actions]\npaths=['src/models']\n",
    );
    let s = scan(root.path()).unwrap();
    assert_eq!(actions(&s), 0);
    assert_eq!(node(&s, "model::crate::models::User").kind, "model");
    assert_eq!(node(&s, "fn::crate::handlers::index").kind, "action");
}
