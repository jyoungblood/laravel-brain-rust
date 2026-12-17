#![cfg(any(feature = "laravel", feature = "laravel-0-3", feature = "laravel-0-4"))]
mod common;

macro_rules! provider_test {
    ($framework:ident, $test:ident) => {
        #[tokio::test]
        async fn $test() {
            use $framework::testing::prelude::*;
            let storage = tempfile::tempdir().unwrap();
            let fixture = common::fixture("lifecycle");
            let provider = laravel_brain::laravel::BrainServiceProvider::new(
                fixture.to_path_buf(),
                storage.path().join("snapshot.json"),
                "localhost",
            )
            .unwrap();
            assert!(storage.path().join("snapshot.json").exists());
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
                response.assert_ok();
                if path == "/_laravel-brain/" {
                    response.assert_header("content-type", "text/html; charset=utf-8");
                }
            }
        }
    };
}

#[cfg(feature = "laravel")]
provider_test!(laravel, native_provider_serves_the_development_viewer);
#[cfg(feature = "laravel-0-3")]
provider_test!(laravel03, provider_on_laravel_03);
#[cfg(feature = "laravel-0-4")]
provider_test!(laravel04, provider_on_laravel_04);
