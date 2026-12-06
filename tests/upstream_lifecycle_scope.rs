//! Additional regressions from the final upstream-driven scanner review.
mod upstream_lifecycle_support;
use upstream_lifecycle_support::*;

#[test]
fn match_request_settings_keep_only_settings_shared_by_every_arm() {
    let p = project(
        r#"
use laravel::http::client as http;
pub async fn handle(choice: bool) {
    let mut request=http::base_url("https://old.test").timeout(5.seconds());
    match choice {
        true => { request=http::base_url("https://one.test").timeout(5.seconds()); }
        false => { request=http::base_url("https://two.test").timeout(5.seconds()); }
    }
    request.get("/me").await;
}
"#,
    );
    let s = laravel_brain::scan(p.path()).unwrap();
    let calls = &node(&s, "fn::crate::handle").data["httpCalls"];
    assert_eq!(calls.as_array().unwrap().len(), 1);
    assert_eq!(calls[0]["host"], "");
    assert_eq!(calls[0]["timeout"], 5);
}

#[test]
fn possibly_empty_loops_do_not_claim_the_body_settings_as_certain() {
    for loop_source in ["while choice", "for item in items"] {
        let s = run(&format!(
            r#"
use laravel::http::client as http;
pub async fn handle(choice:bool,items:Vec<String>) {{
 let mut request=http::base_url("https://old.test").timeout(5.seconds());
 {loop_source} {{request=http::base_url("https://new.test").timeout(5.seconds());}}
 request.get("/me").await;
}}
"#
        ));
        let calls = &node(&s, "fn::crate::handle").data["httpCalls"];
        assert_eq!(calls.as_array().unwrap().len(), 1);
        assert_eq!(calls[0]["host"], "", "{loop_source}");
        assert_eq!(calls[0]["timeout"], 5);
    }
}

#[test]
fn callback_creation_does_not_prove_its_mutations_ran() {
    let s = run(r#"
use laravel::http::client as http;
pub async fn handle() {
 let mut request=http::base_url("https://old.test").timeout(5.seconds());
 let callback=||{ request=http::base_url("https://callback.test").timeout(5.seconds()); };
 drop(callback);
 request.get("/me").await;
}
"#);
    let calls = &node(&s, "fn::crate::handle").data["httpCalls"];
    assert_eq!(calls.as_array().unwrap().len(), 1);
    assert_ne!(calls[0]["host"], "callback.test");
    assert_eq!(calls[0]["timeout"], 5);
}

#[test]
fn match_and_loop_patterns_shadow_outer_request_bindings() {
    for scope in [
        "match item { Some(request) => { request.get(\"/inner\"); }, None => {} }",
        "for request in items {request.get(\"/inner\");}",
    ] {
        let s = run(&format!(
            r#"
use laravel::http::client as http;
pub async fn handle(item:Option<Cache>,items:Vec<Cache>) {{
 let request=http::base_url("https://outer.test");
 {scope}
 request.get("/outer").await;
}}
struct Cache; impl Cache {{fn get(&self,key:&str) {{}}}}
"#
        ));
        let calls = &node(&s, "fn::crate::handle").data["httpCalls"];
        assert_eq!(calls.as_array().unwrap().len(), 1, "{scope}");
        assert_eq!(calls[0]["url"], "https://outer.test/outer");
    }
}
