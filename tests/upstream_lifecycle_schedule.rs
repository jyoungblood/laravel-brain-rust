mod upstream_lifecycle_support;
use laravel_brain::graph::{Node, Scan};
use serde_json::json;
use upstream_lifecycle_support::*;
fn scheduled() -> Scan {
    run(r#"use laravel::schedule::{Schedule,Weekday};
#[laravel::console::command("reports:nightly")]pub async fn nightly(#[arg(long)]force:bool){}
#[derive(laravel::queue::Queueable)]pub struct PruneOldExports;
#[derive(laravel::queue::Queueable)]pub struct ReconcileLedger;
#[laravel::schedule::tasks]fn tasks(tasks:&mut Schedule){
 tasks.command("reports:nightly").daily_at("03:00").without_overlapping().on_one_runner();
 tasks.job(PruneOldExports).cron("0 4 * * 1");
 tasks.job(ReconcileLedger).weekly_on(Weekday::Monday,"08:00");
 tasks.call(||async{for key in ["one","two"]{laravel::cache::Cache::forget(key).await;}}).every_ten_minutes();
 let application=Other;application.call(||{});
 tasks.command("reports:send").daily_at("05:00");tasks.command("reports:send").daily_at("17:00");
}
fn bootstrap(){laravel::Application::configure().with_schedule(|scheduled,_|{scheduled.command("cache:prune-stale-tags").hourly().on_one_runner();});}
"#)
}
fn schedules(s: &Scan) -> Vec<&Node> {
    s.graph
        .nodes
        .iter()
        .filter(|n| n.kind == "schedule")
        .collect()
}
fn task<'a>(s: &'a Scan, target: &str) -> &'a Node {
    schedules(s)
        .into_iter()
        .find(|n| n.data["schedule"]["target"] == target)
        .unwrap()
}
// Upstream: ScheduleExtractionTest.php | reads the cadence off a legacy Kernel::schedule() chain
// Port: Rust receives a typed Schedule parameter instead of extending Console Kernel.
#[test]
fn typed_scheduler_has_cadence() {
    let s = scheduled();
    assert_eq!(
        task(&s, "reports:nightly").data["schedule"]["cadence"],
        "daily_at 03:00"
    );
}
// Upstream: ScheduleExtractionTest.php | records the guards that decide whether a due task actually runs
// Port: on_one_runner is Rust's onOneServer API.
#[test]
fn scheduler_guards_preserve_source_order() {
    let s = scheduled();
    assert_eq!(
        task(&s, "reports:nightly").data["schedule"]["modifiers"],
        json!(["without_overlapping", "on_one_runner"])
    );
}
// Upstream: ScheduleExtractionTest.php | keeps the cron expression, not the word cron
#[test]
fn cron_cadence_is_expression() {
    let s = scheduled();
    assert_eq!(
        task(&s, "crate::PruneOldExports").data["schedule"]["cadence"],
        "0 4 * * 1"
    );
}
// Upstream: ScheduleExtractionTest.php | finds a scheduling closure passed to withSchedule() in bootstrap/app.php
#[test]
fn bootstrap_schedule_closure() {
    let s = scheduled();
    let n = task(&s, "cache:prune-stale-tags");
    assert_eq!(n.data["schedule"]["cadence"], "hourly");
    assert_eq!(n.data["schedule"]["modifiers"], json!(["on_one_runner"]));
}
// Upstream: ScheduleExtractionTest.php | resolves a job scheduled by class name and keeps its timezone out of the cadence
// Port: Laravel Rust schedules run in UTC; its Task has no timezone modifier. Preserve the job/cadence contract and report no overridden timezone.
#[test]
fn job_schedule_resolves_type_and_timezone() {
    let s = scheduled();
    let n = task(&s, "crate::ReconcileLedger");
    assert_eq!(n.data["schedule"]["type"], "job");
    assert_eq!(n.data["schedule"]["timezone"], "");
    assert_eq!(
        n.data["schedule"]["cadence"],
        "weekly_on Weekday :: Monday, 08:00"
    );
}
// Upstream: ScheduleExtractionTest.php | ignores a ->call() made on something that is not the scheduler
#[test]
fn ignores_other_call_receivers() {
    let s = scheduled();
    let calls = schedules(&s)
        .into_iter()
        .filter(|n| n.data["schedule"]["type"] == "call")
        .collect::<Vec<_>>();
    assert_eq!(calls.len(), 1);
    assert_eq!(calls[0].data["schedule"]["cadence"], "every_ten_minutes");
}
// Upstream: ScheduleExtractionTest.php | separates two runs of one command by their cadence arguments
// Upstream: ScheduleSidebarTabsTest.php | seeds each tab from its own schedule node
#[test]
fn separate_runs_even_on_one_line() {
    let s = scheduled();
    let runs = schedules(&s)
        .into_iter()
        .filter(|n| n.data["schedule"]["target"] == "reports:send")
        .collect::<Vec<_>>();
    assert_eq!(runs.len(), 2);
    assert_ne!(runs[0].id, runs[1].id);
    for n in runs {
        let tab = s
            .tabs
            .get(&format!("schedule-{}", laravel_brain::digest(&n.id)))
            .unwrap();
        assert_eq!(tab.nodes.iter().filter(|n| n.kind == "schedule").count(), 1);
    }
}
// Upstream: ScheduleExtractionTest.php | reads the body of a scheduled closure, which has no class to read instead
#[test]
fn closure_has_flow() {
    let s = scheduled();
    let n = schedules(&s)
        .into_iter()
        .find(|n| n.data["schedule"]["type"] == "call")
        .unwrap();
    let flow = n.data["flowSteps"].to_string();
    assert!(flow.contains("forget"));
    assert!(flow.contains("for"));
}
// Upstream: ScheduleExtractionTest.php | leaves a command task without a closure body rather than inventing one
// Upstream: ScheduleExtractionTest.php | leaves a command task carrying no closure to descend into
#[test]
fn command_has_no_invented_closure() {
    let s = scheduled();
    let n = task(&s, "reports:nightly");
    assert_eq!(n.data["flowSteps"], json!([]));
    assert!(n.data.get("closure").is_none());
}
// Upstream: ScheduleCommandLinkTest.php | links a schedule to a command whose signature declares options
#[test]
fn optioned_command_is_linked() {
    let s = scheduled();
    let n = task(&s, "reports:nightly");
    assert!(s.graph.edges.iter().any(|e| e.source == n.id
        && e.target == "fn::crate::nightly"
        && e.kind == "schedule-to-command"));
}
// Upstream: ScheduleCommandLinkTest.php | draws no edge to a command the application does not define
#[test]
fn vendor_command_is_not_invented() {
    let s = scheduled();
    let n = task(&s, "cache:prune-stale-tags");
    assert!(
        !s.graph
            .edges
            .iter()
            .any(|e| e.source == n.id && e.kind == "schedule-to-command")
    );
}
// Upstream: ScheduleSidebarTabsTest.php | gives every scheduled task its own sidebar row
#[test]
fn every_task_has_own_sidebar_row() {
    let s = scheduled();
    let rows = s.manifest["tabs"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|r| r["category"] == "Schedule")
        .collect::<Vec<_>>();
    assert_eq!(rows.len(), 7);
    for n in schedules(&s) {
        assert_eq!(
            rows.iter()
                .filter(|r| r["id"] == format!("schedule-{}", laravel_brain::digest(&n.id)))
                .count(),
            1
        );
    }
}
// Upstream: ScheduleSidebarTabsTest.php | carries when and how a task runs on the row itself
#[test]
fn sidebar_carries_cadence_guards() {
    let s = scheduled();
    let row = s.manifest["tabs"]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["category"] == "Schedule" && r["label"] == "reports:nightly")
        .unwrap();
    assert_eq!(row["schedule"]["cadence"], "daily_at 03:00");
    assert_eq!(
        row["schedule"]["modifiers"],
        json!(["without_overlapping", "on_one_runner"])
    );
    assert_eq!(row["schedule"]["type"], "command");
}
// Upstream: ScheduleSidebarTabsTest.php | emits the schedule payload in the manifest JSON, and only on schedule tabs
#[test]
fn schedule_payload_only_on_schedule_rows() {
    let s = scheduled();
    for row in s.manifest["tabs"].as_array().unwrap() {
        if row["category"] == "Schedule" {
            assert!(row["schedule"].is_object());
        } else {
            assert!(row["schedule"].is_null());
        }
    }
}
// Upstream: ScheduleSidebarTabsTest.php | does not repeat a task that was analysed twice
#[test]
fn duplicate_task_declarations_deduplicate() {
    let s = run(
        "use laravel::schedule::Schedule;fn tasks(schedule:&mut Schedule){schedule.command(\"reports:nightly\").hourly();schedule.command(\"reports:nightly\").hourly();}",
    );
    assert_eq!(schedules(&s).len(), 1);
    assert_eq!(
        s.manifest["tabs"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|r| r["category"] == "Schedule")
            .count(),
        1
    );
}
// Upstream: ConsoleAnalyzerTest.php | extracts a command declared with the Signature and Description attributes
// Upstream: ConsoleAnalyzerTest.php | extracts a command declared with the AsCommand attribute
// Port: Rust command macros accept a leading name or clap name = syntax and an about description; arguments are typed function parameters.
#[test]
fn command_name_and_description_attributes() {
    let s = run(
        r#"#[laravel::console::command("shop:sync-orders",about="Pull orders from the storefront")]pub async fn sync(#[arg(long)]since:Option<String>){}#[laravel::console::command(name="shop:import-products",about="Import the product feed")]pub async fn import(){}"#,
    );
    for (symbol, signature, description) in [
        (
            "sync",
            "shop:sync-orders",
            "Pull orders from the storefront",
        ),
        ("import", "shop:import-products", "Import the product feed"),
    ] {
        let n = node(&s, &format!("fn::crate::{symbol}"));
        assert_eq!(n.kind, "command");
        assert_eq!(n.data["signature"], signature);
        assert_eq!(n.data["description"], description);
    }
}
// Upstream: ConsoleAnalyzerTest.php | reads schedule entries out of routes/schedule.php
// Port: Explicit Rust module linkage determines source files, including a non-console schedule module.
#[test]
fn schedule_in_separate_linked_module() {
    let root = project("#[path=\"../routes/schedule.rs\"]mod scheduled;");
    write(
        root.path(),
        "routes/schedule.rs",
        r#"use laravel::schedule::Schedule;#[laravel::schedule::tasks]fn tasks(schedule:&mut Schedule){schedule.command("shop:sync-orders").daily_at("05:30").without_overlapping();schedule.job(crate::ReconcilePayouts).hourly();}"#,
    );
    let s = laravel_brain::scan(root.path()).unwrap();
    assert_eq!(schedules(&s).len(), 2);
    assert!(
        schedules(&s)
            .iter()
            .any(|n| n.data["schedule"]["target"] == "shop:sync-orders")
    );
}
// Upstream: ConsoleAnalyzerTest.php | reads the cadence off the scheduling chain
// Upstream: ConsoleAnalyzerTest.php | reads the time a cadence was given, and the guard wrapped around it
// Upstream: ScheduleExtractionTest.php | reads the Schedule facade form out of routes/console.php
// Port: Rust's #[schedule::tasks] registration replaces the PHP static Schedule facade form.
#[test]
fn schedule_cadence_and_arguments_are_structured() {
    let s = run(
        r#"use laravel::schedule::Schedule;#[laravel::schedule::tasks]fn tasks(schedule:&mut Schedule){schedule.command("shop:sync-orders").daily_at("05:30").without_overlapping();schedule.command("inspire").every_fifteen_minutes();}"#,
    );
    let n = task(&s, "shop:sync-orders");
    assert_eq!(n.data["schedule"]["frequency"], "daily_at");
    assert_eq!(n.data["schedule"]["frequencyArguments"], json!(["05:30"]));
    assert_eq!(n.data["schedule"]["cadence"], "daily_at 05:30");
    assert_eq!(
        n.data["schedule"]["modifiers"],
        json!(["without_overlapping"])
    );
    assert_eq!(
        task(&s, "inspire").data["schedule"]["cadence"],
        "every_fifteen_minutes"
    );
}
// Upstream: ScheduleExtractionTest.php | carries the closure so the tracer can descend from it
#[test]
fn scheduled_closure_reaches_its_own_service_calls() {
    let s = run(
        r#"use laravel::schedule::Schedule;pub struct Report;impl Report{pub fn prune(){}}#[laravel::schedule::tasks]fn tasks(schedule:&mut Schedule){schedule.call(||async{Report::prune();}).daily();schedule.command("reports:other").hourly();}"#,
    );
    let n = schedules(&s)
        .into_iter()
        .find(|n| n.data["schedule"]["type"] == "call")
        .unwrap();
    let reachable = s.graph.reachable(std::slice::from_ref(&n.id), usize::MAX);
    assert!(reachable.contains("fn::crate::Report::prune"));
    let other = task(&s, "reports:other");
    assert!(
        !s.graph
            .reachable(std::slice::from_ref(&other.id), usize::MAX)
            .contains("fn::crate::Report::prune")
    );
}
#[test]
fn unrelated_schedule_named_types_and_builders_are_not_framework_schedules() {
    let s = run(
        r#"pub struct Schedule;impl Schedule{pub fn call<F>(&mut self,f:F)->&mut Self{self}pub fn hourly(&mut self)->&mut Self{self}}fn domain(schedule:&mut Schedule){schedule.call(||{}).hourly();}pub struct Builder;impl Builder{pub fn with_schedule<F>(&self,f:F){}}fn other(builder:Builder){builder.with_schedule(|tasks,_|{tasks.command("not-a-task").hourly();});}"#,
    );
    assert!(schedules(&s).is_empty());
}
