#![cfg(feature = "laravel")]
mod common;
use laravel::testing::prelude::*;
#[tokio::test]
async fn native_provider_exposes_the_viewer_only_in_debug_builds() {
    let storage = tempfile::tempdir().unwrap();
    let fixture = common::fixture("lifecycle");
    let provider = laravel_brain::laravel::BrainServiceProvider::new(
        fixture.to_path_buf(),
        storage.path().join("snapshot.json"),
        "localhost",
    )
    .unwrap();
    let app = Application::configure()
        .for_testing(env!("CARGO_MANIFEST_DIR"))
        .with_providers(move |providers| {
            providers.add(provider);
        })
        .create();
    for path in [
        "/_laravel-brain/",
        "/_laravel-brain/.graph-manifest.json",
        "/_laravel-brain/api/source?path=src%2Flib.rs",
    ] {
        let response = app.get(path).await;
        if cfg!(debug_assertions) {
            response.assert_ok();
            if path == "/_laravel-brain/" {
                response.assert_header("content-type", "text/html; charset=utf-8");
            }
        } else {
            response.assert_status(404);
        }
    }
}
