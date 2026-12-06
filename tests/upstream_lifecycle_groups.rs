mod upstream_lifecycle_support;
use laravel_brain::graph::Scan;
use serde_json::Value;
use upstream_lifecycle_support::*;
fn group(body: &str, enabled: Option<bool>) -> Scan {
    let root = project(&format!(
        "pub mod jobs{{#[derive(laravel::queue::Queueable)]pub struct ChargeOrder;#[derive(laravel::queue::Queueable)]pub struct NotifyWarehouse;#[derive(laravel::queue::Queueable)]pub struct ReindexOrder;}}async fn dispatch(){{{body}}}"
    ));
    if let Some(enabled) = enabled {
        config(
            root.path(),
            &format!("\n[package.metadata.laravel-brain.job-groups]\nenabled={enabled}\n"),
        );
    }
    laravel_brain::scan(root.path()).unwrap()
}
fn regions<'a>(s: &'a Scan, name: &str) -> Vec<&'a Value> {
    node(s, &format!("type::crate::jobs::{name}")).data["regions"]
        .as_array()
        .map(|a| {
            a.iter()
                .filter(|r| r["kind"] == "chain" || r["kind"] == "batch")
                .collect()
        })
        .unwrap_or_default()
}
fn dispatches(s: &Scan, name: &str) -> usize {
    s.graph
        .edges
        .iter()
        .filter(|e| {
            e.source == "fn::crate::dispatch"
                && e.target == format!("type::crate::jobs::{name}")
                && e.kind == "dispatches"
        })
        .count()
}
// Upstream: JobGroupsTest.php | reads a chain dispatched through the Bus facade, in order
// Upstream: MethodTracerJobGroupsTest.php | records a Bus chain as one region, in dispatch order
// Port: Rust accepts heterogeneous tuples through queue::chain.
#[test]
fn chain_keeps_order() {
    let s = group(
        "laravel::queue::chain((jobs::ChargeOrder,jobs::NotifyWarehouse)).await;",
        None,
    );
    let a = regions(&s, "ChargeOrder");
    let b = regions(&s, "NotifyWarehouse");
    assert_eq!(a.len(), 1);
    assert_eq!(b.len(), 1);
    assert_eq!(a[0]["id"], b[0]["id"]);
    assert_eq!(a[0]["position"], 0);
    assert_eq!(b[0]["position"], 1);
    assert_eq!(dispatches(&s, "ChargeOrder"), 1);
    assert_eq!(dispatches(&s, "NotifyWarehouse"), 1);
    assert!(
        !s.diagnostics
            .iter()
            .any(|d| d["code"] == "unresolved_dispatch")
    );
}
// Upstream: JobGroupsTest.php | reads a batch, and the entries written as ::class
// Port: Rust unit values replace PHP class references in the typed batch tuple.
#[test]
fn batch_members_have_no_order_numbers() {
    let s = group(
        "laravel::queue::batch((jobs::ReindexOrder,jobs::NotifyWarehouse)).await;",
        None,
    );
    for job in ["ReindexOrder", "NotifyWarehouse"] {
        let r = regions(&s, job);
        assert_eq!(r.len(), 1);
        assert_eq!(r[0]["kind"], "batch");
        assert!(r[0]["position"].is_null());
    }
}
// Upstream: MethodTracerJobGroupsTest.php | numbers two chains in one method apart
#[test]
fn two_chains_same_line_have_distinct_regions() {
    let s = group(
        "laravel::queue::chain(jobs::ChargeOrder).await;laravel::queue::chain(jobs::NotifyWarehouse).await;",
        None,
    );
    assert_ne!(
        regions(&s, "ChargeOrder")[0]["id"],
        regions(&s, "NotifyWarehouse")[0]["id"]
    );
}
// Upstream: JobGroupsTest.php | reports a chain holding an entry it cannot name, and keeps the ones it can
// Upstream: MethodTracerJobGroupsTest.php | keeps the readable jobs of a chain and flags the method as dispatching an unknown one
// Upstream: MethodTracerUnresolvedDispatchTest.php | resolves the literal job of a partial chain and still flags the opaque entry
#[test]
fn unknown_job_consumes_its_position() {
    let s = group(
        "let unknown=runtime();laravel::queue::chain((unknown,jobs::NotifyWarehouse)).await;",
        None,
    );
    assert_eq!(regions(&s, "NotifyWarehouse")[0]["position"], 1);
    assert_eq!(dispatches(&s, "NotifyWarehouse"), 1);
    assert!(
        s.diagnostics
            .iter()
            .any(|d| d["code"] == "unresolved_dispatch" && d["subject"] == "crate::dispatch")
    );
    assert!(!s.graph.nodes.iter().any(|n| n.id.is_empty()));
}
// Upstream: JobGroupsTest.php | reports a group whose argument is not an array literal at all
#[test]
fn opaque_collection_is_unresolved_without_invented_jobs() {
    let s = group("laravel::queue::batch(runtime_jobs()).await;", None);
    assert!(
        s.diagnostics
            .iter()
            .any(|d| d["code"] == "unresolved_dispatch")
    );
    assert_eq!(dispatches(&s, "ChargeOrder"), 0);
}
// Upstream: JobGroupsTest.php | is not a dispatch site when nothing was passed
#[test]
fn empty_invalid_group_call_does_not_invent_dispatch() {
    let s = group("laravel::queue::batch();", None);
    assert_eq!(dispatches(&s, "ChargeOrder"), 0);
    assert!(regions(&s, "ChargeOrder").is_empty());
}
// Upstream: JobGroupsTest.php | leaves a domain method named chain alone
// Upstream: MethodTracerJobGroupsTest.php | records nothing for a domain method that happens to be called chain
#[test]
fn domain_chain_is_not_job_group() {
    let s = group(
        "let pipeline=Pipeline;pipeline.chain((jobs::ChargeOrder,jobs::NotifyWarehouse));",
        None,
    );
    assert_eq!(dispatches(&s, "ChargeOrder"), 0);
    assert!(regions(&s, "ChargeOrder").is_empty());
}
// Upstream: MethodTracerJobGroupsTest.php | reads no chain at all when the feature is switched off
// Upstream: ProjectAnalyzerJobGroupsConfigTest.php | switches the tracer off when the config says so
#[test]
fn disabled_group_boundary_preserves_jobs() {
    let s = group(
        "laravel::queue::chain((jobs::ChargeOrder,jobs::NotifyWarehouse)).await;",
        Some(false),
    );
    for job in ["ChargeOrder", "NotifyWarehouse"] {
        assert!(regions(&s, job).is_empty());
        assert_eq!(dispatches(&s, job), 1);
    }
}
// Upstream: MethodTracerJobGroupsTest.php | reads no batch either, and still says when an entry could not be read
#[test]
fn disabled_batch_keeps_uncertainty() {
    let s = group(
        "laravel::queue::batch((runtime(),jobs::NotifyWarehouse)).await;",
        Some(false),
    );
    assert!(regions(&s, "NotifyWarehouse").is_empty());
    assert_eq!(dispatches(&s, "NotifyWarehouse"), 1);
    assert!(
        s.diagnostics
            .iter()
            .any(|d| d["code"] == "unresolved_dispatch")
    );
}
// Upstream: ProjectAnalyzerJobGroupsConfigTest.php | switches the tracer on when the config says so
// Upstream: ProjectAnalyzerJobGroupsConfigTest.php | reads chains and batches when nothing was configured at all
#[test]
fn group_boundary_defaults_on() {
    for enabled in [None, Some(true)] {
        let s = group("laravel::queue::chain(jobs::ChargeOrder).await;", enabled);
        assert_eq!(regions(&s, "ChargeOrder").len(), 1);
    }
}
// Upstream: MethodTracerJobGroupsTest.php | names the head of a pending dispatch without dispatching it twice
// Port: Rust appends work through PendingChain::then before awaiting the chain.
#[test]
fn appended_chain_has_one_head() {
    let s = group(
        "laravel::queue::chain(jobs::ChargeOrder).then(jobs::NotifyWarehouse).await;",
        None,
    );
    assert_eq!(dispatches(&s, "ChargeOrder"), 1);
    assert_eq!(dispatches(&s, "NotifyWarehouse"), 1);
    assert_eq!(regions(&s, "ChargeOrder")[0]["position"], 0);
    assert_eq!(regions(&s, "NotifyWarehouse")[0]["position"], 1);
}
// Upstream: MethodTracerBusDispatchTest.php | traces jobs dispatched through the Bus facade (dispatch, chain, batch)
// Upstream: MethodTracerJobGroupsTest.php | still reads the chain and batch forms of the older Bus fixture
#[test]
fn native_dispatch_chain_batch_all_reach_jobs() {
    let s = group(
        "laravel::queue::dispatch(jobs::ChargeOrder).await;laravel::queue::chain(jobs::NotifyWarehouse).await;laravel::queue::batch(jobs::ReindexOrder).await;",
        None,
    );
    for job in ["ChargeOrder", "NotifyWarehouse", "ReindexOrder"] {
        assert_eq!(dispatches(&s, job), 1);
    }
}
// Upstream: MethodTracerDispatchHelpersTest.php | traces $this->dispatch(), $this->dispatchSync() and dispatch_sync() job dispatches
// Port: Rust generated job methods and native queue dispatch_sync replace DispatchesJobs trait helpers.
#[test]
fn native_dispatch_helpers() {
    let s = group(
        "laravel::queue::dispatch(jobs::ChargeOrder).await;laravel::queue::dispatch_sync(jobs::NotifyWarehouse).await;jobs::ReindexOrder.dispatch().await;",
        None,
    );
    for job in ["ChargeOrder", "NotifyWarehouse", "ReindexOrder"] {
        assert_eq!(dispatches(&s, job), 1);
    }
}
// Upstream: MethodTracerJobGroupsTest.php | records a batch, and the transaction it was dispatched inside, as separate regions
#[test]
fn batch_and_transaction_are_both_present() {
    let s = group(
        "laravel::db::transaction(async |_|{laravel::queue::batch((jobs::ChargeOrder,jobs::NotifyWarehouse)).await;Ok(())}).await;",
        None,
    );
    let n = node(&s, "type::crate::jobs::ChargeOrder");
    let rs = n.data["regions"].as_array().unwrap();
    assert!(rs.iter().any(|r| r["kind"] == "batch"));
    assert!(rs.iter().any(|r| r["kind"] == "transaction"));
    assert_eq!(n.data["inTransaction"], true);
}
// Upstream: MethodTracerUnresolvedDispatchTest.php | reports a method that dispatches a job it cannot resolve statically
// Upstream: MethodTracerUnresolvedDispatchTest.php | flags a single Bus::dispatch of an opaque job
// Upstream: MethodTracerUnresolvedDispatchTest.php | never emits the unresolved marker as a real edge
#[test]
fn unknown_dispatch_remains_diagnostic_and_known_job_survives() {
    let s = group(
        "laravel::queue::dispatch(runtime()).await;laravel::queue::dispatch(jobs::ChargeOrder).await;",
        None,
    );
    assert_eq!(dispatches(&s, "ChargeOrder"), 1);
    assert!(
        s.diagnostics
            .iter()
            .any(|d| d["code"] == "unresolved_dispatch" && d["subject"] == "crate::dispatch")
    );
    assert!(
        !s.graph
            .edges
            .iter()
            .any(|e| e.target.is_empty() || e.kind == "unresolved_dispatch")
    );
}
// Upstream: MethodTracerUnresolvedDispatchTest.php | does not flag a fully-resolved dispatcher as unresolved
#[test]
fn fully_known_dispatch_is_not_uncertain() {
    let s = group("laravel::queue::dispatch(jobs::ChargeOrder).await;", None);
    assert!(
        !s.diagnostics
            .iter()
            .any(|d| d["code"] == "unresolved_dispatch")
    );
}
// Upstream: MethodTracerUnresolvedDispatchTest.php | accumulates unresolved dispatchers across traceMethod calls
#[test]
fn uncertainty_keeps_multiple_callers() {
    let s = run(
        "pub async fn first(){laravel::queue::dispatch(runtime()).await;}pub async fn second(){laravel::queue::dispatch(runtime()).await;}",
    );
    for symbol in ["crate::first", "crate::second"] {
        assert!(
            s.diagnostics
                .iter()
                .any(|d| d["code"] == "unresolved_dispatch" && d["subject"] == symbol)
        );
    }
}
fn custom_helper(enabled: bool) -> Scan {
    let root = project(
        "#[derive(laravel::queue::Queueable)]pub struct ProcessReport;pub fn dispatch_with_retries<J>(job:J){}pub fn with_retries(){dispatch_with_retries(ProcessReport);dispatch_with_retries(runtime());}",
    );
    if enabled {
        config(
            root.path(),
            "\n[package.metadata.laravel-brain]\ndispatch-helpers=['crate::dispatch_with_retries']\n",
        );
    }
    laravel_brain::scan(root.path()).unwrap()
}
// Upstream: MethodTracerUnresolvedDispatchTest.php | resolves and flags a configured custom dispatch helper
#[test]
fn configured_custom_dispatch_helper() {
    let s = custom_helper(true);
    assert!(
        s.graph
            .edges
            .iter()
            .any(|e| e.source == "fn::crate::with_retries"
                && e.target == "type::crate::ProcessReport"
                && e.kind == "dispatches")
    );
    assert!(
        s.diagnostics
            .iter()
            .any(|d| d["code"] == "unresolved_dispatch" && d["subject"] == "crate::with_retries")
    );
}
// Upstream: MethodTracerUnresolvedDispatchTest.php | ignores a custom dispatch helper that is not configured
#[test]
fn unconfigured_custom_dispatch_helper_is_ordinary_call() {
    let s = custom_helper(false);
    assert!(
        !s.graph
            .edges
            .iter()
            .any(|e| e.target == "type::crate::ProcessReport" && e.kind == "dispatches")
    );
    assert!(
        !s.diagnostics
            .iter()
            .any(|d| d["code"] == "unresolved_dispatch")
    );
}
// Upstream: MethodTracerUnresolvedDispatchTest.php | does not flag Livewire-style event dispatches or no-arg calls
// Port: No Livewire runtime in Rust; ordinary application dispatch methods must not become job-dispatch diagnostics.
#[test]
fn domain_dispatch_methods_are_not_queue_calls() {
    let s = run(
        "pub struct Widget;impl Widget{pub fn dispatch(&self,event:&str){}pub fn run(&self){self.dispatch(\"updated\");}}pub fn dispatch(){}pub fn run(){dispatch();}",
    );
    assert!(
        !s.diagnostics
            .iter()
            .any(|d| d["code"] == "unresolved_dispatch")
    );
    assert!(!s.graph.edges.iter().any(|e| e.kind == "dispatches"));
}
// Upstream: JobGroupsTest.php | puts the job withChain was called on at the head of the sequence
// Upstream: JobGroupsTest.php | puts the dispatched job at the head of a chain appended to it
// Upstream: JobGroupsTest.php | reads the head through the static dispatch verb
// Upstream: JobGroupsTest.php | takes the head of a facade dispatch from its argument, not from the facade
// Upstream: MethodTracerJobGroupsTest.php | records the head of withChain, which no dispatch verb would report
// Port: Rust has one PendingChain API: queue::chain(head).then(tail), or a tuple/iterable. Preserve head order and one dispatch edge across its native forms; PHP pending-dispatch/withChain spellings do not exist.
#[test]
fn native_chain_forms_keep_head_and_tail() {
    for body in [
        "laravel::queue::chain(jobs::ChargeOrder).then(jobs::NotifyWarehouse).await;",
        "laravel::queue::chain((jobs::ChargeOrder,jobs::NotifyWarehouse)).await;",
        "use laravel::queue::chain;chain(jobs::ChargeOrder).then(jobs::NotifyWarehouse).await;",
    ] {
        let s = group(body, None);
        assert_eq!(dispatches(&s, "ChargeOrder"), 1);
        assert_eq!(dispatches(&s, "NotifyWarehouse"), 1);
        assert_eq!(regions(&s, "ChargeOrder")[0]["position"], 0);
        assert_eq!(regions(&s, "NotifyWarehouse")[0]["position"], 1);
    }
}
