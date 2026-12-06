use axum::{body::Body, http::Request};
use laravel_brain::api::{BrainState, router};
use serde_json::json;
use tower::ServiceExt;

#[tokio::test]
async fn malformed_rule_requests_do_not_write_any_files() {
    let project = tempfile::tempdir().unwrap();
    std::fs::create_dir(project.path().join("src")).unwrap();
    std::fs::write(
        project.path().join("Cargo.toml"),
        "[package]\nname = 'rules-validation'\nversion = '0.1.0'\nedition = '2024'\n",
    )
    .unwrap();
    std::fs::write(project.path().join("src/lib.rs"), "pub fn example() {}\n").unwrap();
    let scan = laravel_brain::scan(project.path()).unwrap();
    let app = router(BrainState::new(
        project.path().to_owned(),
        project.path().join("snapshot.json"),
        scan,
        "127.0.0.1:5175".into(),
    ));
    for body in [
        json!({"targets": [123]}),
        json!({"targets": "claude"}),
        json!({"targets": ["claude"], "force": "false"}),
        json!([]),
        json!(null),
    ] {
        let request = Request::builder()
            .method("POST")
            .uri("/_laravel-brain/api/generate-rules")
            .header("Host", "127.0.0.1:5175")
            .header("Origin", "http://127.0.0.1:5175")
            .body(Body::from(body.to_string()))
            .unwrap();
        let response = app.clone().oneshot(request).await.unwrap();
        assert_eq!(response.status(), 400, "unexpectedly accepted {body}");
        let mut entries: Vec<_> = std::fs::read_dir(project.path())
            .unwrap()
            .map(|entry| entry.unwrap().file_name())
            .collect();
        entries.sort();
        assert_eq!(
            entries,
            ["Cargo.toml", "src"],
            "request wrote files: {body}"
        );
    }
}
