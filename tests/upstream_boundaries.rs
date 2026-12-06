//! Boundary assertions translated from the pinned upstream tests.
use axum::{body::Body, http::Request};
use laravel_brain::{
    api::{BrainState, router},
    graph::{Graph, Scan},
    intelligence::source_path,
};
use serde_json::json;
use std::collections::BTreeMap;
use tower::ServiceExt;

async fn post(headers: &[(&str, &str)]) -> u16 {
    post_on_scheme(headers, "http").await
}
async fn post_on_scheme(headers: &[(&str, &str)], scheme: &str) -> u16 {
    let tmp = tempfile::tempdir().unwrap();
    let scan = Scan {
        graph: Graph::new("fixture", "test"),
        manifest: json!({}),
        tabs: BTreeMap::new(),
        diagnostics: vec![],
        capabilities: json!({}),
        sources: BTreeMap::new(),
        analysis_cache: None,
    };
    let mut state = BrainState::new(
        tmp.path().into(),
        tmp.path().join("snapshot.json"),
        scan,
        "localhost:8000".into(),
    );
    state.scheme = scheme.into();
    let app = router(state);
    // Invalid JSON proves whether the origin guard let the request reach the handler,
    // without scanning a project or mutating any files.
    let mut request = Request::builder()
        .method("POST")
        .uri("/_laravel-brain/api/scan")
        .header("Host", "localhost:8000");
    for (name, value) in headers {
        request = request.header(*name, *value);
    }
    app.oneshot(request.body(Body::from("{")).unwrap())
        .await
        .unwrap()
        .status()
        .as_u16()
}

// Upstream: EnsureRequestIsSameOriginTest.php | passes a same-origin request carrying a matching Origin header
#[tokio::test]
async fn matching_origin_reaches_handler() {
    assert_eq!(post(&[("Origin", "http://localhost:8000")]).await, 422);
}
// Upstream: EnsureRequestIsSameOriginTest.php | passes a same-origin request when only Referer is present
#[tokio::test]
async fn matching_referer_reaches_handler() {
    assert_eq!(
        post(&[("Referer", "http://localhost:8000/_laravel-brain/")]).await,
        422
    );
}
// Upstream: EnsureRequestIsSameOriginTest.php | prefers Origin over Referer when both are present
#[tokio::test]
async fn origin_takes_precedence_over_referer() {
    assert_eq!(
        post(&[
            ("Origin", "http://localhost:8000"),
            ("Referer", "https://evil.example/attack.html")
        ])
        .await,
        422
    );
}
// Upstream: EnsureRequestIsSameOriginTest.php | blocks a cross-site Origin — the forged <form> POST this exists to stop
#[tokio::test]
async fn cross_site_origin_is_rejected() {
    assert_eq!(post(&[("Origin", "https://evil.example")]).await, 403);
}
// Upstream: EnsureRequestIsSameOriginTest.php | blocks a request with neither Origin nor Referer
#[tokio::test]
async fn missing_origin_and_referer_is_rejected() {
    assert_eq!(post(&[]).await, 403);
}
// Upstream: EnsureRequestIsSameOriginTest.php | blocks a matching host on a different scheme or port
#[tokio::test]
async fn different_scheme_or_port_is_rejected() {
    for origin in ["http://localhost:9000", "https://localhost:8000"] {
        assert_eq!(post(&[("Origin", origin)]).await, 403, "{origin}");
    }
}
// Upstream: EnsureRequestIsSameOriginTest.php | blocks a garbage Origin header that fails to parse
#[tokio::test]
async fn malformed_origin_is_rejected() {
    assert_eq!(post(&[("Origin", "not-a-url")]).await, 403);
}

fn source_fixture() -> tempfile::TempDir {
    let tmp = tempfile::tempdir().unwrap();
    std::fs::create_dir(tmp.path().join("app")).unwrap();
    std::fs::write(tmp.path().join("app/routes.rs"), "pub fn routes() {}\n").unwrap();
    tmp
}
// Upstream: BrainControllerSourcePathTest.php | accepts a file inside the project root
#[test]
fn source_inside_root_is_accepted() {
    let tmp = source_fixture();
    let root = tmp.path().join("app");
    assert_eq!(
        source_path(&root, "routes.rs").unwrap(),
        root.join("routes.rs").canonicalize().unwrap()
    );
}
// Upstream: BrainControllerSourcePathTest.php | accepts the file when the root is given without realpath already applied
#[test]
fn source_root_is_normalized() {
    let tmp = source_fixture();
    let root = tmp.path().join("app/./");
    assert!(source_path(&root, "routes.rs").is_ok());
}
// Upstream: BrainControllerSourcePathTest.php | rejects a file outside the project root, even one that happens to share its prefix
#[test]
fn source_prefix_is_not_a_directory_boundary() {
    let tmp = source_fixture();
    let root = tmp.path().join("app");
    let sibling = tmp.path().join("app-evil-twin");
    std::fs::create_dir(&sibling).unwrap();
    let path = sibling.join("routes.rs");
    std::fs::write(&path, "pub fn routes() {}\n").unwrap();
    assert!(source_path(&root, path.to_str().unwrap()).is_err());
}
// Upstream: BrainControllerSourcePathTest.php | rejects a path when the project root itself does not resolve
#[test]
fn source_missing_root_is_rejected() {
    let tmp = source_fixture();
    assert!(source_path(&tmp.path().join("absent"), "routes.rs").is_err());
}
// Upstream: BrainControllerSourcePathTest.php | rejects the project root path itself, which is not "a file within" the root
#[test]
fn source_root_itself_is_rejected() {
    let tmp = source_fixture();
    let root = tmp.path().join("app");
    assert!(source_path(&root, root.to_str().unwrap()).is_err());
}

#[tokio::test]
async fn tls_embedding_requires_its_configured_scheme() {
    assert_eq!(
        post_on_scheme(&[("Origin", "https://localhost:8000")], "https").await,
        422
    );
    assert_eq!(
        post_on_scheme(&[("Origin", "http://localhost:8000")], "https").await,
        403
    );
}
