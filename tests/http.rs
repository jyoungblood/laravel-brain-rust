mod common;
use axum::{
    body::{Body, to_bytes},
    http::Request,
};
use laravel_brain::api::{BrainState, router};
use serde_json::{Value, json};
use tower::ServiceExt;
async fn request(
    app: axum::Router,
    path: &str,
    method: &str,
    body: Value,
    origin: Option<&str>,
) -> (u16, Vec<u8>) {
    let mut req = Request::builder()
        .method(method)
        .uri(format!("/_laravel-brain/{path}"))
        .header("Host", "127.0.0.1:5175")
        .header("Cookie", "XSRF-TOKEN=hello%20world; session=fixture");
    if let Some(origin) = origin.or((method == "POST").then_some("http://127.0.0.1:5175")) {
        req = req.header("Origin", origin);
    }
    let res = app
        .oneshot(
            req.body(if body.is_null() {
                Body::empty()
            } else {
                Body::from(body.to_string())
            })
            .unwrap(),
        )
        .await
        .unwrap();
    (
        res.status().as_u16(),
        to_bytes(res.into_body(), 8_000_000).await.unwrap().to_vec(),
    )
}
fn app() -> (axum::Router, tempfile::TempDir, common::Fixture) {
    let dir = tempfile::tempdir().unwrap();
    let root = common::fixture("lifecycle");
    let path = dir.path().join("scan.json");
    let scan = laravel_brain::store::rescan(&root, &path).unwrap();
    (
        router(BrainState::new(
            root.to_path_buf(),
            path,
            scan,
            "127.0.0.1:5175".into(),
        )),
        dir,
        root,
    )
}
#[tokio::test]
async fn real_frontend_assets_and_every_manifest_tab_are_served() {
    let (app, _tmp, _fixture) = app();
    let (status, html) = request(app.clone(), "", "GET", Value::Null, None).await;
    assert_eq!(status, 200);
    assert!(String::from_utf8(html).unwrap().contains("/assets/"));
    let (status, body) = request(
        app.clone(),
        ".graph-manifest.json",
        "GET",
        Value::Null,
        None,
    )
    .await;
    assert_eq!(status, 200);
    let manifest: Value = serde_json::from_slice(&body).unwrap();
    for tab in manifest["tabs"].as_array().unwrap() {
        let (status, body) = request(
            app.clone(),
            tab["file"].as_str().unwrap(),
            "GET",
            Value::Null,
            None,
        )
        .await;
        assert_eq!(status, 200);
        let graph: laravel_brain::graph::Graph = serde_json::from_slice(&body).unwrap();
        graph.validate().unwrap();
    }
    let (status, _) = request(app, ".graph-does-not-exist.json", "GET", Value::Null, None).await;
    assert_eq!(status, 404);
}
#[tokio::test]
async fn scan_context_source_flow_usages_and_rules_preview_work() {
    let (app, _tmp, _fixture) = app();
    let id = "fn::crate::services::load";
    for path in [
        format!("api/usages?nodeId={id}"),
        format!("api/context?nodeId={id}&format=json"),
        "api/source?path=src%2Flib.rs".into(),
        "api/method-flow?fqcn=crate::services&method=load".into(),
        "api/file-history?path=src%2Flib.rs".into(),
        "capabilities.json".into(),
        "diagnostics.json".into(),
    ] {
        let (status, body) = request(app.clone(), &path, "GET", Value::Null, None).await;
        assert_eq!(status, 200, "{path}: {}", String::from_utf8_lossy(&body));
        serde_json::from_slice::<Value>(&body).unwrap();
    }
    assert_eq!(
        request(
            app,
            "api/scan",
            "POST",
            json!({}),
            Some("http://127.0.0.1:5175")
        )
        .await
        .0,
        200
    );
}
#[tokio::test]
async fn mutation_endpoints_reject_cross_origin_and_remote_stress_targets() {
    let (app, _tmp, _fixture) = app();
    assert_eq!(
        request(
            app.clone(),
            "api/scan",
            "POST",
            json!({}),
            Some("https://evil.example")
        )
        .await
        .0,
        403
    );
    assert_eq!(request(app.clone(),"api/stress-test","POST",json!({"url":"https://example.com","method":"GET","count":2,"concurrency":1,"timeout":1}),None).await.0,400);
    assert_eq!(
        request(
            app,
            "api/source?path=..%2F..%2F.env",
            "GET",
            Value::Null,
            None
        )
        .await
        .0,
        400
    );
}
#[tokio::test]
async fn stress_runs_only_against_an_isolated_local_fixture() {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let task = tokio::spawn(async move {
        axum::serve(
            listener,
            axum::Router::new().route(
                "/",
                axum::routing::get(|headers: axum::http::HeaderMap| async move {
                    assert_eq!(headers["x-xsrf-token"], "hello world");
                    assert_eq!(
                        headers["cookie"],
                        "XSRF-TOKEN=hello%20world; session=fixture"
                    );
                    "ok"
                }),
            ),
        )
        .await
        .unwrap();
    });
    let (app, _tmp, _fixture) = app();
    let(status,bytes)=request(app.clone(),"api/stress-test","POST",json!({"url":format!("http://{addr}/"),"method":"GET","count":4,"concurrency":2,"timeout":1,"body":null,"includeCsrf":true}),None).await;
    assert_eq!(status, 200);
    let job: Value = serde_json::from_slice(&bytes).unwrap();
    let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(10);
    while tokio::time::Instant::now() < deadline {
        let (_, bytes) = request(
            app.clone(),
            &format!("api/stress-test/{}", job["jobId"].as_str().unwrap()),
            "GET",
            Value::Null,
            None,
        )
        .await;
        let result: Value = serde_json::from_slice(&bytes).unwrap();
        if result["status"] == "done" {
            assert_eq!(result["result"]["total"], 4);
            assert_eq!(result["result"]["succeeded"], 4);
            task.abort();
            return;
        }
        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
    }
    task.abort();
    panic!("stress did not finish");
}

#[tokio::test]
async fn stateless_mcp_uses_same_origin_checks_and_refreshes_viewer_state() {
    let (app, _tmp, _fixture) = app();
    let send = |body: Value, origin: &str| {
        Request::builder()
            .method("POST")
            .uri("/_laravel-brain/mcp")
            .header("Host", "127.0.0.1:5175")
            .header("Content-Type", "application/json")
            .header("Origin", origin)
            .body(Body::from(body.to_string()))
            .unwrap()
    };
    let message = json!({"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"brain_rescan","arguments":{}}});
    assert_eq!(
        app.clone()
            .oneshot(send(message.clone(), "https://evil.example"))
            .await
            .unwrap()
            .status(),
        403
    );
    let response = app
        .clone()
        .oneshot(send(message, "http://127.0.0.1:5175"))
        .await
        .unwrap();
    assert_eq!(response.status(), 200);
    let value: Value =
        serde_json::from_slice(&to_bytes(response.into_body(), 8_000_000).await.unwrap()).unwrap();
    assert_eq!(value["result"]["isError"], false);
    let returned: Value =
        serde_json::from_str(value["result"]["content"][0]["text"].as_str().unwrap()).unwrap();
    let (_, bytes) = request(
        app.clone(),
        ".graph-manifest.json",
        "GET",
        Value::Null,
        None,
    )
    .await;
    let displayed: Value = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(returned["analyzedAt"], displayed["analyzedAt"]);
    let response = app
        .oneshot(send(
            json!({"jsonrpc":"2.0","method":"notifications/initialized"}),
            "http://127.0.0.1:5175",
        ))
        .await
        .unwrap();
    assert_eq!(response.status(), 202);
}
