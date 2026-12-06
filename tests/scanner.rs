mod common;
use common::*;
use laravel_brain::{scan, store};
use serde_json::json;
use std::{collections::BTreeSet, fs};
#[test]
fn lifecycle_connects_route_service_model_event_listener_job_and_cascade() {
    let scan = scan(&fixture("lifecycle")).unwrap();
    scan.graph.validate().unwrap();
    assert!(edge(
        &scan,
        "route::GET::/api/orders",
        "fn::crate::http::handlers::index"
    ));
    assert!(edge(
        &scan,
        "fn::crate::http::handlers::index",
        "fn::crate::services::load"
    ));
    assert!(edge(
        &scan,
        "fn::crate::services::load",
        "model::crate::models::User"
    ));
    assert!(edge(
        &scan,
        "route::POST::/api/orders",
        "fn::crate::http::handlers::store"
    ));
    assert!(edge(
        &scan,
        "fn::crate::http::handlers::store",
        "type::crate::events::OrderPlaced"
    ));
    assert!(edge(
        &scan,
        "type::crate::events::OrderPlaced",
        "fn::crate::listeners::receipt"
    ));
    assert!(edge(
        &scan,
        "fn::crate::listeners::receipt",
        "type::crate::jobs::SendReceipt"
    ));
    assert!(edge(
        &scan,
        "type::crate::jobs::SendReceipt",
        "fn::crate::jobs::SendReceipt::handle"
    ));
    assert!(edge(
        &scan,
        "fn::crate::jobs::SendReceipt::handle",
        "fn::crate::services::deliver"
    ));
    assert!(edge(
        &scan,
        "fn::crate::services::deliver",
        "type::crate::events::ReceiptSent"
    ));
    assert!(edge(
        &scan,
        "type::crate::events::OrderPlaced",
        "channel::orders.{id}"
    ));
    assert_eq!(
        node(&scan, "type::crate::jobs::SendReceipt").data["tries"],
        3
    );
    assert_eq!(
        node(&scan, "type::crate::events::ReceiptSent").data["orphan"],
        true
    );
}
#[test]
fn source_routes_cover_loops_redirects_fallback_and_distinct_closures() {
    let scan = scan(&fixture("lifecycle")).unwrap();
    let routes: BTreeSet<_> = scan
        .graph
        .nodes
        .iter()
        .filter(|n| n.kind == "route")
        .map(|n| n.label.as_str())
        .collect();
    assert_eq!(
        routes,
        BTreeSet::from([
            "GET /api/orders",
            "POST /api/orders",
            "GET /api/old-orders",
            "GET /api/archive",
            "ANY /legacy",
            "ANY /{fallback}"
        ])
    );
    assert!(
        scan.graph
            .nodes
            .iter()
            .filter(|n| n.id.contains("{{closure}}"))
            .all(|n| n.data.get("flowSteps").is_some())
    );
}
#[test]
fn source_fixture_models_preserve_relationship_keys_and_diagnostics() {
    let scan = scan(&fixture("routes-models")).unwrap();
    assert_eq!(
        node(&scan, "model::crate::models::user::User").data["table"],
        "people"
    );
    assert!(edge(
        &scan,
        "model::crate::models::post::Post",
        "model::crate::models::user::User"
    ));
    assert!(scan.graph.edges.iter().any(|e| e.label == "belongsToMany"));
    assert!(
        !scan
            .graph
            .nodes
            .iter()
            .any(|n| n.label.contains("/experimental"))
    );
}
#[test]
fn flow_complexity_effects_and_transaction_regions_are_observable() {
    let scan = scan(&fixture("lifecycle")).unwrap();
    let service = node(&scan, "fn::crate::services::load");
    assert!(
        service.data["metrics"]["cyclomaticComplexity"]
            .as_u64()
            .unwrap()
            > 1
    );
    assert_eq!(service.data["hasN1"], true);
    assert_eq!(service.data["cacheOps"][0]["key"], "orders:count");
    assert!(
        service.data["dbQueries"]
            .as_array()
            .unwrap()
            .iter()
            .any(|q| q["type"] == "raw" && q["table"] == "posts")
    );
    assert!(
        service.data["flowSteps"]
            .as_array()
            .unwrap()
            .iter()
            .any(|s| s["type"] == "loop")
    );
    assert_eq!(
        node(&scan, "type::crate::events::OrderPlaced").data["regions"][0]["kind"],
        "transaction"
    );
    assert!(
        scan.graph
            .nodes
            .iter()
            .any(|n| n.kind == "schedule" && n.data["schedule"]["cadence"] == "daily")
    );
}
#[test]
fn per_route_graph_does_not_leak_sibling_actions() {
    let scan = scan(&fixture("lifecycle")).unwrap();
    let tab = scan.manifest["tabs"]
        .as_array()
        .unwrap()
        .iter()
        .find(|t| t["label"] == "GET /api/orders")
        .unwrap();
    let graph = &scan.tabs[tab["id"].as_str().unwrap()];
    assert!(
        graph
            .nodes
            .iter()
            .any(|n| n.id == "fn::crate::services::load")
    );
    assert!(
        !graph
            .nodes
            .iter()
            .any(|n| n.id == "fn::crate::http::handlers::store")
    );
}
#[test]
fn source_edits_are_seen_without_building_or_running_app() {
    let project = copy_fixture("lifecycle");
    fs::write(
        project.path().join("build.rs"),
        "compile_error!(\"scanner must never build this\");",
    )
    .unwrap();
    let file = project.path().join("src/lib.rs");
    let original = fs::read_to_string(&file).unwrap();
    fs::write(&file, original.replace("/orders\"", "/changed\"")).unwrap();
    let scan = scan(project.path()).unwrap();
    assert!(
        scan.graph
            .nodes
            .iter()
            .any(|n| n.label == "GET /api/changed")
    );
    assert!(!project.path().join("target").exists());
}
#[test]
fn failed_scan_preserves_last_snapshot_and_success_prunes_deleted_tabs() {
    let project = copy_fixture("lifecycle");
    let output = tempfile::tempdir().unwrap();
    let path = output.path().join("snapshot.json");
    let old = store::rescan(project.path(), &path).unwrap();
    let bytes = fs::read(&path).unwrap();
    let file = project.path().join("src/lib.rs");
    let original = fs::read_to_string(&file).unwrap();
    fs::write(&file, "not rust {").unwrap();
    assert!(store::rescan(project.path(), &path).is_err());
    assert_eq!(fs::read(&path).unwrap(), bytes);
    fs::write(
        &file,
        original.replace("route.post(\"/orders\", store);", ""),
    )
    .unwrap();
    let new = store::rescan(project.path(), &path).unwrap();
    assert_eq!(new.tabs.len() + 1, old.tabs.len());
    assert!(
        new.manifest["tabs"]
            .as_array()
            .unwrap()
            .iter()
            .any(|t| t["changeStatus"] == "unchanged")
    );
}
#[test]
fn deterministic_graph_except_scan_time() {
    let root = fixture("lifecycle");
    let a = scan(&root).unwrap();
    let b = scan(&root).unwrap();
    assert_eq!(a.graph.nodes, b.graph.nodes);
    assert_eq!(a.graph.edges, b.graph.edges);
}
#[test]
fn aliases_recursion_and_shadowing_do_not_invent_cross_module_calls() {
    let project = copy_fixture("lifecycle");
    let path = project.path().join("src/lib.rs");
    let mut text = fs::read_to_string(&path).unwrap();
    text.push_str(
        r#"
mod aliases {
 use crate::services::load as fetch;
 pub async fn entry(){ let _=fetch().await; cycle(); }
 fn cycle(){ cycle(); }
 fn unrelated(){ let fetch=|| (); fetch(); }
}
"#,
    );
    fs::write(path, text).unwrap();
    let scan = scan(project.path()).unwrap();
    assert!(edge(
        &scan,
        "fn::crate::aliases::entry",
        "fn::crate::services::load"
    ));
    assert!(edge(
        &scan,
        "fn::crate::aliases::cycle",
        "fn::crate::aliases::cycle"
    ));
    assert!(!edge(
        &scan,
        "fn::crate::aliases::unrelated",
        "fn::crate::services::load"
    ));
}
#[test]
fn context_rules_usages_and_mcp_share_the_persisted_graph() {
    let project = fixture("lifecycle");
    let out = tempfile::tempdir().unwrap();
    let path = out.path().join("snapshot.json");
    let scan = store::rescan(&project, &path).unwrap();
    let id = "fn::crate::services::load";
    let context =
        laravel_brain::intelligence::context(&scan, &project, Some(id), None, 6000).unwrap();
    assert!(context["markdown"].as_str().unwrap().contains("cache"));
    let usages = laravel_brain::intelligence::usages(&scan.graph, id).unwrap();
    assert!(usages["usageCount"].as_u64().unwrap() >= 2);
    assert_eq!(
        laravel_brain::mcp::tool(&project, &path, "brain_get_manifest", &json!({})).unwrap(),
        scan.manifest
    );
    for (target, _, _) in laravel_brain::intelligence::TARGETS {
        assert!(
            laravel_brain::intelligence::rules(&scan, target)
                .unwrap()
                .contains("GET /api/orders")
        );
    }
}
#[test]
fn rules_conflict_is_preflighted_before_any_file_changes() {
    let project = copy_fixture("lifecycle");
    fs::write(project.path().join("AGENTS.md"), "keep me").unwrap();
    let scan = scan(project.path()).unwrap();
    let (status, _) = laravel_brain::intelligence::generate_rules(
        &scan,
        project.path(),
        &["claude".into(), "agents".into()],
        false,
        false,
    )
    .unwrap();
    assert_eq!(status, 409);
    assert!(!project.path().join("CLAUDE.md").exists());
    assert_eq!(
        fs::read_to_string(project.path().join("AGENTS.md")).unwrap(),
        "keep me"
    );
}
#[test]
fn source_paths_cannot_read_secrets_or_escape_root() {
    let project = fixture("lifecycle");
    assert!(laravel_brain::intelligence::source_path(&project, "Cargo.toml").is_err());
    assert!(
        laravel_brain::intelligence::source_path(&project, "../../../../../../etc/passwd").is_err()
    );
    assert!(laravel_brain::intelligence::source_path(&project, "src/lib.rs").is_ok());
}
#[cfg(unix)]
#[test]
fn symlink_escape_is_rejected_for_source_and_rules() {
    let project = copy_fixture("lifecycle");
    let outside = tempfile::tempdir().unwrap();
    let path = outside.path().join("secret.rs");
    fs::write(&path, "secret").unwrap();
    std::os::unix::fs::symlink(path, project.path().join("src/escape.rs")).unwrap();
    assert!(laravel_brain::intelligence::source_path(project.path(), "src/escape.rs").is_err());
    std::os::unix::fs::symlink(outside.path(), project.path().join(".cursor")).unwrap();
    let scan = scan(project.path()).unwrap();
    assert!(
        laravel_brain::intelligence::generate_rules(
            &scan,
            project.path(),
            &["cursor".into()],
            true,
            false
        )
        .is_err()
    );
}

#[test]
fn rendered_views_resolve_to_confined_source_templates() {
    let root = fixture("lifecycle");
    let scan = scan(&root).unwrap();
    assert!(edge(
        &scan,
        "fn::crate::services::page",
        "view::inertia::orders/index"
    ));
    assert_eq!(
        node(&scan, "view::inertia::orders/index").data["file"],
        "resources/js/pages/orders/index.tsx"
    );
    assert!(
        laravel_brain::intelligence::source_path(&root, "resources/js/pages/orders/index.tsx")
            .is_ok()
    );
    assert!(scan.sources["resources/js/pages/orders/index.tsx"].contains("Orders"));
}

#[test]
fn virtual_workspace_reports_an_error_without_panicking() {
    let temp = tempfile::tempdir().unwrap();
    fs::write(temp.path().join("Cargo.toml"), "[workspace]\nmembers=[]\n").unwrap();
    assert!(
        scan(temp.path())
            .unwrap_err()
            .to_string()
            .contains("package")
    );
}

#[test]
fn fingerprints_cover_namespaced_templates_packages_and_catalogue_inputs() {
    let project = copy_fixture("lifecycle");
    let template = project.path().join("resources/views/vendor/demo/card.html");
    fs::create_dir_all(template.parent().unwrap()).unwrap();
    fs::write(&template, "first").unwrap();
    let before = laravel_brain::fingerprint(project.path()).unwrap();
    fs::write(&template, "second").unwrap();
    let after_template = laravel_brain::fingerprint(project.path()).unwrap();
    assert_ne!(before, after_template);
    fs::write(
        project.path().join("package.json"),
        r#"{"dependencies":{"demo":"1"}}"#,
    )
    .unwrap();
    assert_ne!(
        after_template,
        laravel_brain::fingerprint(project.path()).unwrap()
    );
    let external = tempfile::tempdir().unwrap();
    let catalogue = external.path().join("catalogue.json");
    fs::write(&catalogue, r#"{"driver":"sqlite","tables":{}}"#).unwrap();
    let before = laravel_brain::store::input_fingerprint(project.path(), Some(&catalogue)).unwrap();
    fs::write(
        &catalogue,
        r#"{"driver":"sqlite","tables":{},"revision":2}"#,
    )
    .unwrap();
    assert_ne!(
        before,
        laravel_brain::store::input_fingerprint(project.path(), Some(&catalogue)).unwrap()
    );
}

#[test]
fn additional_cargo_targets_are_explicitly_reported_not_silently_counted_as_scanned() {
    let project = copy_fixture("lifecycle");
    fs::write(project.path().join("src/main.rs"), "fn main() { }").unwrap();
    fs::create_dir_all(project.path().join("src/bin")).unwrap();
    fs::write(project.path().join("src/bin/worker.rs"), "fn main() { }").unwrap();
    let scan = scan(project.path()).unwrap();
    let notice = scan
        .diagnostics
        .iter()
        .find(|n| n["code"] == "unscanned_cargo_targets")
        .unwrap();
    assert_eq!(notice["subject"], "src/lib.rs");
    assert!(notice["message"].as_str().unwrap().contains("src/main.rs"));
    assert!(
        notice["message"]
            .as_str()
            .unwrap()
            .contains("src/bin/worker.rs")
    );
}
#[test]
fn cargo_autodiscovered_binary_without_src_main_can_be_scanned() {
    let project = tempfile::tempdir().unwrap();
    fs::write(
        project.path().join("Cargo.toml"),
        "[package]\nname='worker'\nversion='0.1.0'\nedition='2024'\n",
    )
    .unwrap();
    fs::create_dir_all(project.path().join("src/bin/worker")).unwrap();
    fs::write(
        project.path().join("src/bin/worker/main.rs"),
        "fn main() { run(); } fn run() {} ",
    )
    .unwrap();
    let scan = scan(project.path()).unwrap();
    assert!(edge(&scan, "fn::crate::main", "fn::crate::run"));
}

#[test]
fn persisted_tools_reject_a_snapshot_from_another_project() {
    let first = copy_fixture("lifecycle");
    let second = copy_fixture("lifecycle");
    let out = tempfile::tempdir().unwrap();
    let snapshot = out.path().join("snapshot.json");
    store::rescan(first.path(), &snapshot).unwrap();
    assert!(store::load_for_project(&snapshot, first.path()).is_ok());
    assert!(store::load_for_project(&snapshot, second.path()).is_err());
    assert!(
        laravel_brain::mcp::tool(second.path(), &snapshot, "brain_get_graph", &json!({})).is_err()
    );
}
