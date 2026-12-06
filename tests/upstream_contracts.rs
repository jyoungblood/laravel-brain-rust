//! Original assertions translated at public Rust graph/export/store/MCP boundaries.
//! Each Upstream annotation names the exact pinned case driving the assertions.
use laravel_brain::{
    graph::{Graph, Scan},
    intelligence,
};
use serde_json::{Value, json};
use std::collections::BTreeMap;
#[path = "support/git.rs"]
mod git_fixture;

fn graph() -> Graph {
    let mut g = Graph::new("demo", "test");
    for (id, file) in [
        ("target", "src/target.rs"),
        ("caller-a", "src/a.rs"),
        ("caller-b", "src/b.rs"),
    ] {
        g.node(id, "service", id, json!({"file":file}));
    }
    g
}
fn snapshot(graph: Graph) -> Scan {
    Scan {
        analysis_cache: None,
        manifest: json!({"project":"demo","tabs":[]}),
        graph,
        tabs: BTreeMap::new(),
        diagnostics: vec![],
        capabilities: json!({}),
        sources: BTreeMap::new(),
    }
}

// Upstream: UsageFinderTest.php | collapses duplicate edges from the same caller into a single usage
#[test]
fn usages_count_callers_instead_of_duplicate_edges() {
    let mut g = graph();
    g.edge("caller-a", "target", "calls", "calls");
    let mut duplicate = g.edges[0].clone();
    duplicate.id = "duplicate".into();
    g.edges.push(duplicate);
    let result = intelligence::usages(&g, "target").unwrap();
    assert_eq!(result["usageCount"], 1);
    assert_eq!(result["fileCount"], 1);
    assert_eq!(result["files"][0]["count"], 1);
    assert_eq!(result["files"][0]["usages"].as_array().unwrap().len(), 1);
}

// Upstream: UsageFinderTest.php | excludes self-loops from the usage count
#[test]
fn usages_exclude_recursion() {
    let mut g = graph();
    g.edge("target", "target", "recurses", "calls");
    g.edge("caller-a", "target", "calls", "calls");
    let result = intelligence::usages(&g, "target").unwrap();
    assert_eq!(result["usageCount"], 1);
    assert_eq!(result["files"][0]["file"], "src/a.rs");
}

// Upstream: UsageFinderTest.php | keeps fileless callers in separate groups instead of merging them
#[test]
fn usages_keep_fileless_callers_separate_without_counting_fake_files() {
    let mut g = graph();
    for n in g.nodes.iter_mut().filter(|n| n.id != "target") {
        n.data = json!({});
    }
    g.edge("caller-a", "target", "implements", "x");
    g.edge("caller-b", "target", "implements", "x");
    let r = intelligence::usages(&g, "target").unwrap();
    assert_eq!(r["usageCount"], 2);
    assert_eq!(r["fileCount"], 0);
    assert_eq!(r["files"].as_array().unwrap().len(), 2);
    assert!(
        r["files"]
            .as_array()
            .unwrap()
            .iter()
            .all(|f| f["file"].is_null())
    );
}

// Upstream: UsageFinderTest.php | returns null for an unknown node id
#[test]
fn usages_return_null_for_unknown_nodes() {
    assert_eq!(
        intelligence::usages(&graph(), "unknown").unwrap(),
        Value::Null
    );
}

// Upstream: UsageFinderTest.php | reports zero usages for a node nothing references
#[test]
fn usages_report_zero_for_unreferenced_nodes() {
    let r = intelligence::usages(&graph(), "target").unwrap();
    assert_eq!(r["usageCount"], 0);
    assert_eq!(r["fileCount"], 0);
    assert_eq!(r["files"], json!([]));
}

// Upstream: UsageFinderTest.php | groups usages from two different callers by their distinct files
#[test]
fn usages_group_distinct_files() {
    let mut g = graph();
    g.edge("caller-a", "target", "calls", "x");
    g.edge("caller-b", "target", "calls", "x");
    let r = intelligence::usages(&g, "target").unwrap();
    assert_eq!(r["usageCount"], 2);
    assert_eq!(r["fileCount"], 2);
    assert_eq!(r["files"].as_array().unwrap().len(), 2);
    assert_eq!(r["files"][0]["file"], "src/a.rs");
    assert_eq!(r["files"][1]["file"], "src/b.rs");
}

fn persisted(mut s: Scan) -> (tempfile::TempDir, std::path::PathBuf) {
    let dir = tempfile::tempdir().unwrap();
    s.graph.meta["root"] = json!(dir.path().canonicalize().unwrap());
    let path = dir.path().join("snapshot.json");
    laravel_brain::store::save(&path, &mut s).unwrap();
    (dir, path)
}

// Upstream: UsageFinderTest.php | finds usages of a shared node across multiple route subgraphs
#[test]
fn usages_find_shared_callers_across_tabs() {
    let mut g = graph();
    g.edge("caller-a", "target", "calls", "x");
    g.edge("caller-b", "target", "calls", "x");
    let mut s = snapshot(g);
    for caller in ["caller-a", "caller-b"] {
        s.tabs.insert(
            caller.into(),
            s.graph
                .subset(&[caller.to_string(), "target".into()].into_iter().collect()),
        );
    }
    let (root, path) = persisted(s);
    let r = laravel_brain::mcp::tool(
        root.path(),
        &path,
        "brain_find_usages",
        &json!({"nodeId":"target"}),
    )
    .unwrap();
    assert_eq!(r["usageCount"], 2);
    assert_eq!(r["fileCount"], 2);
}

// Upstream: UsageFinderTest.php | throws when no scan data is present
#[test]
fn usages_fail_without_a_saved_scan() {
    let root = tempfile::tempdir().unwrap();
    assert!(
        laravel_brain::mcp::tool(
            root.path(),
            &root.path().join("missing.json"),
            "brain_find_usages",
            &json!({"nodeId":"target"})
        )
        .is_err()
    );
}

fn cache_context(ops: Value) -> String {
    let mut g = Graph::new("demo", "test");
    g.node(
        "service",
        "service",
        "ReportBuilder@build",
        json!({"cacheOps":ops}),
    );
    intelligence::context(
        &snapshot(g),
        std::path::Path::new("."),
        Some("service"),
        None,
        6000,
    )
    .unwrap()["markdown"]
        .as_str()
        .unwrap()
        .into()
}
fn cache_op() -> Value {
    json!({"kind":"invalidate","method":"forget","key":"users.index","keyKind":"literal","store":"","tags":[],"ttl":null})
}

// Upstream: ContextExporterCacheTest.php | tells an agent which operation kind a node performs and on which key
#[test]
fn context_names_cache_effects_even_without_complexity_metrics() {
    let out = cache_context(json!([cache_op()]));
    assert!(out.contains("## Cache Operations"));
    assert!(out.contains("invalidate forget \"users.index\""));
    assert!(out.contains("(in ReportBuilder@build)"));
}

// Upstream: ContextExporterCacheTest.php | carries the TTL, store and tags into the export
#[test]
fn context_describes_cache_store_tags_and_ttl() {
    let out = cache_context(
        json!([{"kind":"write","method":"put","key":"dashboard:summary","keyKind":"literal","store":"redis","tags":["dashboard","reports"],"ttl":600}]),
    );
    assert!(
        out.contains("write put \"dashboard:summary\" tags=dashboard,reports store=redis ttl=600s")
    );
}

// Upstream: ContextExporterCacheTest.php | states a computed key rather than leaving it out
#[test]
fn context_labels_computed_cache_keys() {
    let mut op = cache_op();
    op["keyKind"] = json!("computed");
    op["key"] = json!("");
    assert!(cache_context(json!([op])).contains("invalidate forget (computed key)"));
}

// Upstream: ContextExporterCacheTest.php | omits the key for an operation that has none
#[test]
fn context_omits_cache_key_for_flush() {
    let mut op = cache_op();
    op["keyKind"] = json!("none");
    op["key"] = json!("");
    op["method"] = json!("flush");
    assert!(cache_context(json!([op])).contains("- invalidate flush (in "));
}

// Upstream: ContextExporterCacheTest.php | leaves the section out entirely when nothing touches the cache
#[test]
fn context_omits_empty_cache_section() {
    assert!(!cache_context(json!([])).contains("## Cache Operations"));
}

fn route(g: &mut Graph, id: &str, uri: &str, exposure: &str, risk: &str, issues: Value) {
    g.node(id,"route",uri,json!({"method":"GET","uri":uri,"security":{"exposure":exposure,"riskLevel":risk,"issues":issues}}));
}
fn security(g: Graph, args: Value) -> Value {
    let (root, path) = persisted(snapshot(g));
    laravel_brain::mcp::tool(root.path(), &path, "brain_get_route_security", &args).unwrap()["routes"]
        .clone()
}

// Upstream: GetRouteSecurityToolTest.php | defaults exposure and risk level when a route has no security data
#[test]
fn route_security_defaults_missing_metadata_without_claiming_public_access() {
    let mut g = Graph::new("demo", "test");
    g.node(
        "legacy",
        "route",
        "/legacy",
        json!({"method":"GET","uri":"/legacy"}),
    );
    let rows = security(g, json!({}));
    assert_eq!(rows[0]["exposure"], "unknown");
    assert_eq!(rows[0]["riskLevel"], "none");
    assert_eq!(rows[0]["issues"], json!([]));
}

// Upstream: GetRouteSecurityToolTest.php | returns every route when no filter is given
#[test]
fn route_security_returns_all_routes_without_filters() {
    let mut g = Graph::new("demo", "test");
    route(&mut g, "orders", "/orders", "authed", "low", json!([]));
    route(&mut g, "health", "/health", "public", "none", json!([]));
    assert_eq!(security(g, json!({})).as_array().unwrap().len(), 2);
}
// Upstream: GetRouteSecurityToolTest.php | filters by exposure
#[test]
fn route_security_filters_exposure() {
    let mut g = Graph::new("demo", "test");
    route(&mut g, "orders", "/orders", "authed", "low", json!([]));
    route(&mut g, "health", "/health", "public", "none", json!([]));
    let rows = security(g, json!({"exposure":"public"}));
    assert_eq!(rows.as_array().unwrap().len(), 1);
    assert_eq!(rows[0]["uri"], "/health");
}
// Upstream: GetRouteSecurityToolTest.php | filters by risk level
#[test]
fn route_security_filters_risk_and_preserves_issues() {
    let mut g = Graph::new("demo", "test");
    route(
        &mut g,
        "orders",
        "/orders",
        "public",
        "critical",
        json!([{"type":"MASS_ASSIGNMENT","severity":"critical"}]),
    );
    route(&mut g, "health", "/health", "public", "none", json!([]));
    let rows = security(g, json!({"riskLevel":"critical"}));
    assert_eq!(rows.as_array().unwrap().len(), 1);
    assert_eq!(rows[0]["issues"].as_array().unwrap().len(), 1);
}
// Upstream: GetRouteSecurityToolTest.php | filters by a uri substring
#[test]
fn route_security_filters_uri_substrings() {
    let mut g = Graph::new("demo", "test");
    route(&mut g, "orders", "/api/orders", "authed", "low", json!([]));
    route(&mut g, "web", "/web/dashboard", "authed", "low", json!([]));
    let rows = security(g, json!({"uriContains":"orders"}));
    assert_eq!(rows.as_array().unwrap().len(), 1);
    assert_eq!(rows[0]["uri"], "/api/orders");
}
// Upstream: GetRouteSecurityToolTest.php | combines filters with AND semantics
#[test]
fn route_security_combines_filters_with_and() {
    let mut g = Graph::new("demo", "test");
    route(&mut g, "orders", "/api/orders", "public", "high", json!([]));
    route(&mut g, "health", "/api/health", "public", "none", json!([]));
    route(&mut g, "web", "/web/orders", "authed", "high", json!([]));
    let rows = security(
        g,
        json!({"exposure":"public","riskLevel":"high","uriContains":"orders"}),
    );
    assert_eq!(rows.as_array().unwrap().len(), 1);
    assert_eq!(rows[0]["routeId"], "orders");
}
// Upstream: GetRouteSecurityToolTest.php | ignores non-route nodes entirely
#[test]
fn route_security_ignores_non_routes() {
    let mut g = graph();
    route(&mut g, "orders", "/orders", "public", "none", json!([]));
    assert_eq!(security(g, json!({})).as_array().unwrap().len(), 1);
}
// Upstream: GetRouteSecurityToolTest.php | returns an empty list from an empty graph
#[test]
fn route_security_handles_empty_graphs() {
    assert_eq!(security(Graph::new("demo", "test"), json!({})), json!([]));
}

fn risky_files(manifest: Value, limit: usize) -> Value {
    let mut s = snapshot(Graph::new("demo", "test"));
    s.manifest = manifest;
    let (root, path) = persisted(s);
    laravel_brain::mcp::tool(
        root.path(),
        &path,
        "brain_get_riskiest_files",
        &json!({"limit":limit}),
    )
    .unwrap()["files"]
        .clone()
}
// Upstream: GetRiskiestFilesToolTest.php | returns the riskiestFiles entries from the manifest, up to the limit
#[test]
fn riskiest_files_respects_limit() {
    let files = risky_files(
        json!({"riskiestFiles":[{"file":"src/a.rs","riskScore":90},{"file":"src/b.rs","riskScore":20}]}),
        1,
    );
    assert_eq!(files.as_array().unwrap().len(), 1);
    assert_eq!(files[0]["file"], "src/a.rs");
}
// Upstream: GetRiskiestFilesToolTest.php | returns an empty list when the manifest has no riskiestFiles key
#[test]
fn riskiest_files_handles_missing_metadata() {
    assert_eq!(risky_files(json!({"tabs":[]}), 20), json!([]));
}
// Upstream: GetRiskiestFilesToolTest.php | returns an empty list when riskiestFiles is not an array
#[test]
fn riskiest_files_handles_malformed_metadata() {
    assert_eq!(
        risky_files(json!({"riskiestFiles":"not-an-array"}), 20),
        json!([])
    );
}

// Upstream: FileRiskRankerTest.php | scores a file by its most complex method, not the sum or average
#[test]
fn risk_uses_maximum_complexity_times_churn() {
    let mut g = Graph::new("demo", "test");
    for (id, cc) in [("a", 3), ("b", 9)] {
        g.node(id,"action",id,json!({"file":"src/controller.rs","metrics":{"cyclomaticComplexity":cc},"churn":{"commitCount":10}}));
    }
    let rows = laravel_brain::history::riskiest(&g);
    assert_eq!(rows.as_array().unwrap().len(), 1);
    assert_eq!(rows[0]["maxComplexity"], 9);
    assert_eq!(rows[0]["commitCount"], 10);
    assert_eq!(rows[0]["riskScore"], 90);
}
// Upstream: FileRiskRankerTest.php | stamps churn on every node in a file even when the file is excluded from the ranking
// Port: Rust obtains churn through a real disposable Git repository instead of injecting PHP churn records.
#[test]
fn risk_preserves_churn_on_unranked_models() {
    let tmp = tempfile::tempdir().unwrap();
    std::fs::write(tmp.path().join("model.rs"), "pub struct Model;\n").unwrap();
    for args in [
        vec!["init", "-q"],
        vec!["add", "model.rs"],
        vec![
            "-c",
            "user.name=Fixture",
            "-c",
            "user.email=fixture@example.invalid",
            "-c",
            "commit.gpgsign=false",
            "commit",
            "-qm",
            "fixture",
        ],
    ] {
        let result = git_fixture::command()
            .current_dir(tmp.path())
            .args(args)
            .output()
            .unwrap();
        assert!(
            result.status.success(),
            "{}",
            String::from_utf8_lossy(&result.stderr)
        );
    }
    let mut g = Graph::new("demo", "test");
    g.node("model", "model", "Model", json!({"file":"model.rs"}));
    laravel_brain::history::annotate(tmp.path(), &mut g);
    assert_eq!(g.nodes[0].data["churn"]["commitCount"], 1);
    assert_eq!(g.nodes[0].data["churn"]["lastAuthor"], "Fixture");
    assert!(g.nodes[0].data["churn"]["lastChangedAt"].is_string());
    assert_eq!(laravel_brain::history::riskiest(&g), json!([]));
}
// Upstream: FileRiskRankerTest.php | does not stamp or rank a file with no churn data
#[test]
fn risk_ignores_files_without_history() {
    let tmp = tempfile::tempdir().unwrap();
    let mut g = Graph::new("demo", "test");
    g.node(
        "action",
        "action",
        "Untouched",
        json!({"file":"untouched.rs","metrics":{"cyclomaticComplexity":20}}),
    );
    laravel_brain::history::annotate(tmp.path(), &mut g);
    assert!(g.nodes[0].data.get("churn").is_none());
    assert_eq!(laravel_brain::history::riskiest(&g), json!([]));
}
// Upstream: FileRiskRankerTest.php | sorts descending by riskScore and truncates to the limit
// Port: Rust ranks through history::riskiest and applies the requested limit at its public MCP boundary.
#[test]
fn risk_order_and_limit_match_original() {
    let mut g = Graph::new("demo", "test");
    for (id, cc, count) in [("low", 2, 1), ("high", 10, 20), ("mid", 5, 5)] {
        g.node(id,"action",id,json!({"file":format!("src/{id}.rs"),"metrics":{"cyclomaticComplexity":cc},"churn":{"commitCount":count}}));
    }
    let rows = risky_files(
        json!({"riskiestFiles":laravel_brain::history::riskiest(&g)}),
        2,
    );
    assert_eq!(rows.as_array().unwrap().len(), 2);
    assert_eq!(rows[0]["file"], "src/high.rs");
    assert_eq!(rows[1]["file"], "src/mid.rs");
}
