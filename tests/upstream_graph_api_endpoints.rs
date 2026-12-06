use axum::{body::Body, http::Request};
use laravel_brain::{
    api,
    graph::{Graph, Scan},
};
use serde_json::json;
use std::{collections::BTreeMap, fs, process::Command};
use tower::ServiceExt;
fn empty() -> Scan {
    Scan {
        analysis_cache: None,
        manifest: json!({"project":"test"}),
        graph: Graph::new("test", "now"),
        tabs: BTreeMap::new(),
        diagnostics: vec![],
        capabilities: json!({}),
        sources: BTreeMap::new(),
    }
}
async fn allowed(method: &str) -> bool {
    let r = tempfile::tempdir().unwrap();
    let state = api::BrainState::new(
        r.path().into(),
        r.path().join("graph.json"),
        empty(),
        "localhost".into(),
    );
    let router = api::router(state);
    let body =
        json!({"url":"http://127.0.0.1:9/","method":method,"count":1,"concurrency":1,"timeout":1});
    let response = router
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/_laravel-brain/api/stress-test")
                .header("host", "localhost")
                .header("origin", "http://localhost")
                .header("content-type", "application/json")
                .body(Body::from(body.to_string()))
                .unwrap(),
        )
        .await
        .unwrap();
    response.status().is_success()
}
// Upstream: BrainControllerStressMethodRuleTest.php | accepts every verb the analyzer can put in the sidebar
// Upstream: RouteAnalyzerHttpMethodsTest.php | offers the stress runner every verb it puts in the sidebar
#[tokio::test]
async fn sidebar_verbs() {
    for m in ["GET", "POST", "PUT", "PATCH", "DELETE", "OPTIONS", "QUERY"] {
        assert!(allowed(m).await, "{m}");
    }
}
// Upstream: BrainControllerStressMethodRuleTest.php | accepts OPTIONS and QUERY, which the panel could not fire before
#[tokio::test]
async fn options_query() {
    assert!(allowed("OPTIONS").await);
    assert!(allowed("QUERY").await);
}
// Upstream: BrainControllerStressMethodRuleTest.php | still accepts HEAD, which the panel offers but the graph never shows
#[tokio::test]
async fn head() {
    assert!(allowed("HEAD").await);
}
// Upstream: BrainControllerStressMethodRuleTest.php | rejects a verb that is not one of them
#[tokio::test]
async fn invalid_verbs() {
    assert!(!allowed("TRACE").await);
    assert!(!allowed("").await);
}
// Upstream: DiagnosticStreamTest.php | sends a diagnostic to stderr when the command has a real console
#[test]
fn diagnostics_stderr() {
    let r = tempfile::tempdir().unwrap();
    fs::create_dir(r.path().join("src")).unwrap();
    fs::write(
        r.path().join("Cargo.toml"),
        "[package]\nname='test'\nversion='0.1.0'\nedition='2024'\n",
    )
    .unwrap();
    fs::write(r.path().join("src/lib.rs"), "pub fn test() {}").unwrap();
    let out = Command::new(env!("CARGO_BIN_EXE_laravel-brain"))
        .args(["scan", "--project"])
        .arg(r.path())
        .arg("--store")
        .arg(r.path().join("graph.json"))
        .output()
        .unwrap();
    assert!(out.status.success());
    assert!(String::from_utf8_lossy(&out.stderr).contains("diagnostics"));
    assert!(out.stdout.is_empty());
}
