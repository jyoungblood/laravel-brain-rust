mod common;
use common::{edge, node};
use laravel_brain::{graph::Scan, scan};
use std::fs;

fn analyze(requirement: &str, body: &str) -> Scan {
    let dir = tempfile::tempdir().unwrap();
    fs::create_dir(dir.path().join("src")).unwrap();
    fs::write(
        dir.path().join("Cargo.toml"),
        format!("[package]\nname='framework-test'\nversion='0.1.0'\n[dependencies]\nlaravel-rust={requirement}\n"),
    ).unwrap();
    fs::write(dir.path().join("src/lib.rs"), body).unwrap();
    scan(dir.path()).unwrap()
}

#[test]
fn fallback_methods_follow_the_framework_not_the_scanner_build() {
    for (requirement, method) in [
        ("'=0.2.0'", "ANY"),
        ("'0.3'", "GET"),
        ("{version='^0.4.0'}", "GET"),
    ] {
        let s = analyze(
            requirement,
            r#"
            use laravel::routing::Router;
            fn routes(r:&mut Router) {
                r.fallback(missing);
                r.any("/all", missing);
            }
            async fn missing() {}
        "#,
        );
        node(&s, &format!("route::{method}::/{{fallback}}"));
        node(&s, "route::POST::/all");
        assert_eq!(
            s.graph.nodes.iter().filter(|n| n.kind == "route").count(),
            7
        );
    }
}

#[test]
fn precognition_keeps_handlers_and_optional_guards_allow_guests() {
    let s = analyze(
        "'0.4'",
        r#"
        use laravel::{routing::Router,auth::Authenticate};
        fn routes(r:&mut Router) {
            r.post("/private",store).precognitive().middleware(Authenticate::via::<Token>().or_session());
            r.prefix("/posts").precognitive().group(|r| {
                r.post("/public",store).middleware(Authenticate::via::<Token>().optional().or_session());
            });
        }
        #[laravel::input]
        #[validate(anyone)]
        struct Form { #[validate(one_of(["draft","live"]))] status:String }
        async fn store() {}
    "#,
    );
    for (path, exposure) in [("/private", "authed"), ("/posts/public", "public")] {
        let route = format!("route::POST::{path}");
        assert!(edge(&s, &route, "fn::crate::store"));
        assert_eq!(node(&s, &route).data["security"]["exposure"], exposure);
    }
    let rules = node(&s, "type::crate::Form").data["validationRules"].to_string();
    assert!(rules.contains("draft") && rules.contains("live"));
}

#[test]
fn unique_jobs_and_listener_checks_preserve_dispatch_edges() {
    let s = analyze(
        "'0.4'",
        r#"
        use laravel::queue::{job,Queueable};
        #[derive(Queueable)] struct Export;
        #[job(unique_for=2.minutes())] impl Export { async fn handle(self){} }
        #[derive(Queueable)] struct Report;
        #[job(unique)] impl Report { async fn handle(self){} }
        #[derive(laravel::event::Event)] struct Created;
        async fn check() { let _ = laravel::event::has_listeners::<Created>(); }
        async fn send() { Created.dispatch().await; }
    "#,
    );
    let job = &node(&s, "type::crate::Export").data["job"];
    assert_eq!(job["unique"], true);
    assert_eq!(job["uniqueFor"], 120);
    assert_eq!(node(&s, "type::crate::Report").data["job"]["unique"], true);
    let dispatchers: Vec<_> = s
        .graph
        .edges
        .iter()
        .filter(|e| e.kind == "dispatches" && e.target == "type::crate::Created")
        .map(|e| e.source.as_str())
        .collect();
    assert_eq!(dispatchers, ["fn::crate::send"]);
}

#[test]
fn constrained_load_executes_but_a_builder_alone_does_not() {
    let s = analyze(
        "'0.4'",
        r#"
        #[laravel::model::model] struct User { id:i64 }
        async fn load(user:&mut User) {
            user.load_where(User::posts, published).await;
            User::query().with_required_where(User::posts, published);
        }
    "#,
    );
    let queries = node(&s, "fn::crate::load").data["dbQueries"]
        .as_array()
        .unwrap();
    assert_eq!(queries.len(), 1);
    assert_eq!(queries[0]["operation"], "load_where");
}

#[test]
fn nested_provider_registration_is_traced() {
    let s = analyze(
        "'0.4'",
        r#"
        use laravel::foundation::{ServiceProvider, Providers};
        struct Parent;
        struct Child;
        impl ServiceProvider for Parent {
            fn providers(&self, providers:&mut Providers) { providers.add(Child); }
        }
        impl ServiceProvider for Child {}
    "#,
    );
    assert!(
        s.graph
            .edges
            .iter()
            .any(|e| e.source == "fn::crate::Parent::providers"
                && e.target == "type::crate::Child"
                && e.kind == "registers-provider")
    );
}
