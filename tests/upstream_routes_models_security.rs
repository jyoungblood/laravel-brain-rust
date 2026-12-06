use laravel_brain::{graph::Scan, scan};
use std::fs;
fn project(body: &str, config: &str) -> tempfile::TempDir {
    let p = tempfile::tempdir().unwrap();
    fs::create_dir(p.path().join("src")).unwrap();
    fs::write(p.path().join("Cargo.toml"),format!("[package]\nname='security-parity'\nversion='0.1.0'\nedition='2024'\n[dependencies]\nlaravel-rust='=0.2.0'\n{config}")).unwrap();
    fs::write(p.path().join("src/lib.rs"),format!("use laravel::Application;use laravel::routing::Router;use laravel::auth::{{Authenticate,RedirectIfAuthenticated,RequireVerifiedEmail}};use laravel::http::MiddlewareGroup;async fn handler(){{}}{body}")).unwrap();
    p
}
fn run(body: &str) -> Scan {
    scan(project(body, "").path()).unwrap()
}
fn security(s: &Scan) -> &serde_json::Value {
    &s.graph
        .nodes
        .iter()
        .find(|n| n.kind == "route")
        .unwrap()
        .data["security"]
}
fn issues(s: &Scan) -> Vec<&str> {
    security(s)["issues"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|i| i["type"].as_str())
        .collect()
}
// Upstream: MiddlewareGroupExposureTest.php | classifies a route guarded only by a group member as authed
// Upstream: MiddlewareGroupExposureTest.php | expands a group that lists another group
// Upstream: MiddlewareGroupExposureTest.php | resolves an alias inside a group through the alias map
// Port: Native nested MiddlewareGroup factories and Rust import aliases replace PHP named-group/string-alias maps.
#[test]
fn nested_native_middleware_groups_authenticate_the_route() {
    let s = run(
        r#"use laravel::auth::Authenticate as CustomerGuard;fn protected()->MiddlewareGroup{MiddlewareGroup::new().with(CustomerGuard)}fn api()->MiddlewareGroup{MiddlewareGroup::new().with(protected())}fn routes(r:&mut Router){r.post("/records",handler).middleware(api());}"#,
    );
    assert_eq!(security(&s)["exposure"], "authed");
    assert!(!issues(&s).contains(&"PUBLIC_WRITE"));
}
// Upstream: MiddlewareGroupExposureTest.php | terminates on a group that lists itself
// Upstream: MiddlewareGroupExposureTest.php | terminates on two groups that list each other
#[test]
fn cyclic_middleware_groups_terminate_and_keep_known_members() {
    for (body, exposure) in [
        (
            r#"fn group()->MiddlewareGroup{MiddlewareGroup::new().with(Authenticate).with(group())}"#,
            "authed",
        ),
        (
            r#"fn group()->MiddlewareGroup{MiddlewareGroup::new().with(other())}fn other()->MiddlewareGroup{MiddlewareGroup::new().with(group())}"#,
            "public",
        ),
    ] {
        let s = run(&format!(
            "{body}fn routes(r:&mut Router){{r.post(\"/records\",handler).middleware(group());}}"
        ));
        assert_eq!(security(&s)["exposure"], exposure);
    }
}
// Upstream: MiddlewareGroupExposureTest.php | leaves a route behind an empty group public
#[test]
fn empty_native_group_stays_public() {
    let s = run(
        "fn empty()->MiddlewareGroup{MiddlewareGroup::new()}fn routes(r:&mut Router){r.post(\"/records\",handler).middleware(empty());}",
    );
    assert_eq!(security(&s)["exposure"], "public");
    assert!(issues(&s).contains(&"PUBLIC_WRITE"));
}
// Upstream: SecurityAnalyzerTest.php | classifies a route with no auth middleware as public
// Upstream: SecurityAnalyzerTest.php | classifies a route with auth:sanctum as authed
// Upstream: SecurityAnalyzerTest.php | classifies a route with the Illuminate Authenticate FQCN as authed
// Upstream: SecurityAnalyzerTest.php | does not treat a same-prefixed non-auth middleware as authentication
// Upstream: SecurityAnalyzerTest.php | still classifies a middleware that authenticates nothing as public
// Port: Rust middleware types replace PHP aliases/subclasses; direct native authentication and guest wrappers retain those exposure semantics.
#[test]
fn native_guard_and_guest_types_do_not_match_name_prefixes() {
    for (middleware, exposure) in [
        ("()", "public"),
        ("Authenticate", "authed"),
        ("laravel::auth::Authenticate", "authed"),
        ("RedirectIfAuthenticated", "guest"),
        ("AuthenticateSession", "public"),
        ("OtherGuard", "public"),
    ] {
        let s = run(&format!(
            "fn routes(r:&mut Router){{r.get(\"/open\",handler).middleware({middleware});}}"
        ));
        assert_eq!(security(&s)["exposure"], exposure, "{middleware}");
    }
}
// Upstream: SecurityAnalyzerTest.php | classifies a custom auth alias as public when no extra patterns are configured
// Upstream: SecurityAnalyzerTest.php | classifies a custom auth alias as authed when the alias is in extra patterns
// Upstream: SecurityAnalyzerTest.php | classifies a custom auth alias as authed when its resolved FQCN is in extra patterns
// Upstream: MiddlewareGroupExposureTest.php | still honours a group named in security.auth_middleware
// Port: Config patterns match resolved native middleware function symbols, including an alias of the same function.
#[test]
fn explicit_auth_patterns_recognize_custom_native_guards() {
    let body = "use crate::custom as alias;fn custom()->MiddlewareGroup{MiddlewareGroup::new()}fn routes(r:&mut Router){r.post(\"/records\",handler).middleware(alias());}";
    let s = run(body);
    assert_eq!(security(&s)["exposure"], "public");
    let p = project(
        body,
        "[package.metadata.laravel-brain.security]\nauth-middleware=['crate::custom']",
    );
    let s = scan(p.path()).unwrap();
    assert_eq!(security(&s)["exposure"], "authed");
    assert!(!issues(&s).contains(&"PUBLIC_WRITE"));
}
// Upstream: SecurityAnalyzerTest.php | does not raise PUBLIC_WRITE on a mutating route behind the app auth stack
#[test]
fn middleware_tuples_retain_authentication() {
    let s = run(
        "fn routes(r:&mut Router){r.delete(\"/admin/records\",handler).middleware((Authenticate,RequireVerifiedEmail));}",
    );
    assert_eq!(security(&s)["exposure"], "authed");
    assert!(!issues(&s).contains(&"PUBLIC_WRITE"));
}
// Upstream: SecurityAnalyzerTest.php | still flags public mutating routes that are NOT trusted
// Upstream: SecurityAnalyzerTest.php | suppresses PUBLIC_WRITE on routes matching trusted_route_uris glob
#[test]
fn trusted_write_uri_glob_exempts_only_matching_endpoints() {
    for (uri, trusted) in [("/webhooks/stripe/tenant-1", true), ("/articles", false)] {
        let p = project(
            &format!("fn routes(r:&mut Router){{r.post(\"{uri}\",handler);}}"),
            "[package.metadata.laravel-brain.security]\ntrusted-write-uris=['/webhooks/*']",
        );
        let s = scan(p.path()).unwrap();
        assert_eq!(issues(&s).contains(&"PUBLIC_WRITE"), !trusted);
    }
}
// Upstream: SecurityAnalyzerTest.php | does not flag MISSING_THROTTLE when controller uses RateLimiter::tooManyAttempts
// Port: Native rate_limit::check(...).await?? propagates both backend errors and the quota refusal before side effects.
#[test]
fn enforced_rate_limit_before_action_suppresses_warning() {
    let s = run(
        "fn routes(r:&mut Router){r.post(\"/login\",login);}async fn login(){laravel::rate_limit::check(\"login\",laravel::rate_limit::Limit::per_minute(5)).await??;do_work();}",
    );
    assert!(!issues(&s).contains(&"MISSING_THROTTLE"));
}
// Upstream: SecurityAnalyzerTest.php | still flags MISSING_THROTTLE on sensitive routes with no rate-limiting
#[test]
fn sensitive_route_suffixes_still_need_rate_limiting() {
    let s = run("fn routes(r:&mut Router){r.post(\"/login-noop\",handler);}");
    assert!(issues(&s).contains(&"MISSING_THROTTLE"));
}
// Upstream: SecurityAnalyzerTest.php | treats `signed` middleware as authentication, not public
// Upstream: SecurityAnalyzerTest.php | treats `ValidateSignature` FQCN middleware as authentication
// Upstream: SecurityAnalyzerTest.php | classifies the framework auth middlewares themselves as authed by class name
// Port: Rust exposes Authenticate, AuthenticateVia<G>, RequireVerifiedEmail, and routing::ValidateSignature as typed guards.
#[test]
fn native_signed_and_verified_guards_are_recognized() {
    for guard in [
        "laravel::auth::Authenticate",
        "laravel::auth::Authenticate::via::<TokenGuard>()",
        "laravel::auth::RequireVerifiedEmail",
        "laravel::routing::ValidateSignature",
    ] {
        let s = run(&format!(
            "fn routes(r:&mut Router){{r.post(\"/records\",handler).middleware({guard});}}"
        ));
        assert_eq!(security(&s)["exposure"], "authed", "{guard}");
        assert!(!issues(&s).contains(&"PUBLIC_WRITE"));
    }
}
// Upstream: MiddlewareAliasFormTest.php | reads a group declared with $middleware->group()
// Upstream: MiddlewareAliasFormTest.php | appends and prepends to a declared group in the right order
// Upstream: MiddlewareAliasFormTest.php | accepts a bare class string, which Laravel wraps for the caller
// Upstream: MiddlewareAliasFormTest.php | records a group that only ever had members added to it
// Port: ApplicationBuilder::with_middleware configures native web/api groups with append/prepend; middleware values are types/functions rather than PHP class strings.
#[test]
fn bootstrap_group_append_prepend_order_and_authentication_are_visible() {
    let s = run(
        r#"struct First;struct Last;struct Admin;fn bootstrap(){Application::configure().with_routing(|r|r.api(routes)).with_middleware(|m,_|{m.api(|api|{api.append((Authenticate,Admin));api.append(Last);api.prepend(First);});});}fn routes(r:&mut Router){r.post("/records",handler);}"#,
    );
    let node = s.graph.nodes.iter().find(|n| n.kind == "route").unwrap();
    assert_eq!(
        node.data["middleware"],
        serde_json::json!([
            "api",
            "crate::First",
            "laravel::auth::Authenticate",
            "crate::Admin",
            "crate::Last"
        ])
    );
    assert_eq!(security(&s)["exposure"], "authed");
}
// Upstream: SecurityAnalyzerTest.php | does not flag Collection->values()->all() as UNVALIDATED_INPUT
// Upstream: SecurityAnalyzerTest.php | does not flag Eloquent Collection ->all() as UNVALIDATED_INPUT
#[test]
fn collection_methods_are_not_request_inputs() {
    let s = run(
        "fn routes(r:&mut Router){r.get(\"/records\",list);}async fn list(){let values=vec![1,2,3];let all=values.iter().all(|v|*v>0);let records=Record::query().get().await?;let all=records.iter().all(|r|r.id>0);}",
    );
    assert!(!issues(&s).contains(&"UNVALIDATED_INPUT"));
}
// Upstream: SecurityAnalyzerTest.php | still flags request()->all() (helper) as UNVALIDATED_INPUT
// Port: Rust gets Request through a handler argument, not a global PHP helper; bulk Request::content remains an unvalidated source.
#[test]
fn bulk_native_request_input_is_flagged() {
    let s = run(
        "fn routes(r:&mut Router){r.post(\"/records\",store);}async fn store(request:laravel::http::Request){let all=request.content();}",
    );
    assert!(issues(&s).contains(&"UNVALIDATED_INPUT"));
}
// Upstream: MiddlewareGroupExposureTest.php | keeps a member parameter when it expands a group
// Port: Native parameterized Throttle::per_minute(60) within MiddlewareGroup must retain its guard identity.
#[test]
fn parameterized_native_throttle_inside_group_is_recognized() {
    let s = run(
        "fn limited()->MiddlewareGroup{MiddlewareGroup::new().with(laravel::http::middleware::Throttle::per_minute(60))}fn routes(r:&mut Router){r.post(\"/login\",handler).middleware(limited());}",
    );
    assert!(!issues(&s).contains(&"MISSING_THROTTLE"));
}
// Upstream: SecurityAnalyzerTest.php | does not flag MISSING_THROTTLE when the action FormRequest throttles
// Port: A Valid<T> extractor runs ValidatesRequest::authorize before the action; its unconditional native quota refusal protects the action.
#[test]
fn validated_request_authorization_quota_protects_action() {
    let s = run(
        "#[laravel::input]struct LoginInput{email:String}impl laravel::validation::ValidatesRequest for LoginInput{async fn authorize(request:&laravel::http::Request)->laravel::Result<bool>{laravel::rate_limit::check(\"login\",laravel::rate_limit::Limit::per_minute(5)).await??;Ok(true)}}async fn login(input:laravel::validation::Valid<LoginInput>){}fn routes(r:&mut Router){r.post(\"/login\",login);}",
    );
    assert!(!issues(&s).contains(&"MISSING_THROTTLE"));
}
// Upstream: MiddlewareGroupExposureTest.php | still matches a pattern against the group name itself
// Upstream: SecurityAnalyzerTest.php | classifies a route guarded by an inherited group auth stack as admin, not public
// Port: Native module-qualified group symbols use explicit admin-middleware patterns; group identity survives expansion with its auth members.
#[test]
fn custom_admin_group_pattern_survives_nested_group_expansion() {
    let p = project(
        "fn admin()->MiddlewareGroup{MiddlewareGroup::new().with(Authenticate)}fn outer()->MiddlewareGroup{MiddlewareGroup::new().with(admin())}fn routes(r:&mut Router){r.delete(\"/admin/records\",handler).middleware(outer());}",
        "[package.metadata.laravel-brain.security]\nadmin-middleware=['crate::admin']",
    );
    let s = scan(p.path()).unwrap();
    assert_eq!(security(&s)["exposure"], "admin");
    assert!(!issues(&s).contains(&"PUBLIC_WRITE"));
}
#[test]
fn conditional_bootstrap_authentication_does_not_clear_public_write() {
    let s = run(
        r#"fn bootstrap(){Application::configure().with_routing(|r|r.api(routes)).with_middleware(|m,config|{if config.secure{m.api(|api|{api.append(Authenticate);});}});}fn routes(r:&mut Router){r.post("/records",handler);}"#,
    );
    assert_eq!(security(&s)["exposure"], "public");
    assert!(issues(&s).contains(&"PUBLIC_WRITE"));
}
#[test]
fn middleware_exclusion_uses_native_generic_type_syntax() {
    let s = run(
        r#"fn routes(r:&mut Router){r.middleware(Authenticate).group(|r|{r.post("/records",handler).without_middleware::<Authenticate>();});}"#,
    );
    assert_eq!(s.manifest["totalRoutes"], 1);
    assert_eq!(security(&s)["exposure"], "public");
}
#[test]
fn bootstrap_removed_and_route_excluded_guards_do_not_clear_findings() {
    for modifier in ["api.remove::<Authenticate>();", ""] {
        let body = format!(
            "fn bootstrap(){{Application::configure().with_routing(|r|r.api(routes)).with_middleware(|m,_|{{m.api(|api|{{api.append(Authenticate);{modifier}}});}});}}fn routes(r:&mut Router){{r.post(\"/records\",handler).without_middleware::<Authenticate>();}}"
        );
        let s = run(&body);
        assert_eq!(security(&s)["exposure"], "public");
    }
    let s = run(
        "fn bootstrap(){Application::configure().with_routing(|r|r.api(routes)).with_middleware(|m,_|{m.api(|api|{api.append(Authenticate);});m.remove::<Authenticate>();});}fn routes(r:&mut Router){r.post(\"/records\",handler);}",
    );
    assert_eq!(security(&s)["exposure"], "public");
}
#[test]
fn unrelated_bootstrap_builder_does_not_install_authentication() {
    let s = run(
        "struct Fake;fn bootstrap(){Fake::configure().with_middleware(|m,_|{m.append(Authenticate);});}fn routes(r:&mut Router){r.post(\"/records\",handler);}",
    );
    assert_eq!(security(&s)["exposure"], "public");
}
