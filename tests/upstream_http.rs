//! Outgoing HTTP behavior translated from the original extractor and project tests.
use laravel_brain::{graph::Scan, scan};
use serde_json::{Value, json};
use std::fs;
fn fixture(source: &str) -> tempfile::TempDir {
    let tmp = tempfile::tempdir().unwrap();
    fs::create_dir(tmp.path().join("src")).unwrap();
    fs::write(tmp.path().join("Cargo.toml"),"[package]\nname='http-contract'\nversion='0.1.0'\nedition='2024'\n[dependencies]\nlaravel-rust='=0.2.0'\nreqwest='0.13'\ncurl='0.4'\n").unwrap();
    fs::write(
        tmp.path().join("src/lib.rs"),
        format!(
            "use laravel::http::client as http;use laravel::http::client::PendingRequest; {source}"
        ),
    )
    .unwrap();
    tmp
}
fn analyze(source: &str) -> Scan {
    scan(fixture(source).path()).unwrap()
}
fn handler(body: &str) -> Scan {
    analyze(&format!("pub async fn handle(){{{body}}}"))
}
fn node(s: &Scan, id: &str) -> Value {
    s.graph
        .nodes
        .iter()
        .find(|n| n.id == id)
        .unwrap()
        .data
        .clone()
}
fn calls(s: &Scan) -> Vec<Value> {
    fn walk(steps: &Value, result: &mut Vec<Value>) {
        for step in steps.as_array().into_iter().flatten() {
            result.extend(step["http"].as_array().into_iter().flatten().cloned());
            for branch in ["then", "else", "body"] {
                walk(&step[branch], result);
            }
        }
    }
    let mut result = vec![];
    walk(&node(s, "fn::crate::handle")["flowSteps"], &mut result);
    result
}
// Upstream: HttpCallExtractorTest.php | reports the verb and the literal URL of a facade call
#[test]
fn literal_http_call_reaches_flow_with_verb_host_and_provenance() {
    let c = calls(&handler(
        "laravel::http::client::get(\"https://api.example.test/orders\").await?;",
    ));
    assert_eq!(c.len(), 1);
    assert_eq!(c[0]["client"], "laravel");
    assert_eq!(c[0]["method"], "GET");
    assert_eq!(c[0]["url"], "https://api.example.test/orders");
    assert_eq!(c[0]["host"], "api.example.test");
    assert_eq!(c[0]["urlSource"], "literal");
}
// Upstream: HttpCallExtractorTest.php | folds a literal base URL into the path the verb was given
#[test]
fn literal_base_and_path_remain_literal() {
    let c = calls(&handler(
        "http::base_url(\"https://api.example.test/v2\").get(\"/orders\").await?;",
    ));
    assert_eq!(c[0]["url"], "https://api.example.test/v2/orders");
    assert_eq!(c[0]["host"], "api.example.test");
    assert_eq!(c[0]["urlSource"], "literal");
}
// Upstream: HttpCallExtractorTest.php | sees through the builder to the verb, and keeps what the builder declared
#[test]
fn http_builder_preserves_timeout_and_retry_units() {
    let c = calls(&handler(
        "http::base_url(\"https://api.stripe.test\").token(\"t\").retry(3,250.milliseconds()).timeout(5.seconds()).post(\"/v1/charges\").await?;",
    ));
    assert_eq!(c.len(), 1);
    assert_eq!(c[0]["method"], "POST");
    assert_eq!(c[0]["host"], "api.stripe.test");
    assert_eq!(c[0]["timeout"], 5);
    assert_eq!(c[0]["retryTimes"], 3);
    assert_eq!(c[0]["retrySleep"], 250.0);
}
// Upstream: HttpCallExtractorTest.php | keeps the readable prefix of a constructed URL and marks it as partly computed
#[test]
fn concatenated_url_preserves_readable_prefix() {
    let c = calls(&handler(
        "http::get(String::from(\"https://api.example.test/orders/\") + &id).await?;",
    ));
    assert_eq!(c[0]["url"], "https://api.example.test/orders/…");
    assert_eq!(c[0]["host"], "api.example.test");
    assert_eq!(c[0]["urlSource"], "constructed");
}
// Upstream: HttpCallExtractorTest.php | reads an interpolated URL the same way as a concatenated one
#[test]
fn interpolated_url_preserves_readable_prefix() {
    let c = calls(&handler(
        "http::get(format!(\"https://api.example.test/orders/{id}\")).await?;",
    ));
    assert_eq!(c[0]["url"], "https://api.example.test/orders/…");
    assert_eq!(c[0]["urlSource"], "constructed");
}
// Upstream: HttpCallExtractorTest.php | names the config key when that is where the address comes from
// Port: Laravel Rust exposes typed config sections; the reported key is the section type plus field path, without reading configuration.
#[test]
fn configured_base_names_its_source_without_reading_configuration() {
    let c = calls(&handler(
        "http::base_url(&laravel::config().section::<Services>().allegro.url).get(\"/orders\").await?;",
    ));
    assert_eq!(c[0]["urlSource"], "config");
    assert_eq!(c[0]["configKey"], "Services.allegro.url");
    assert_eq!(c[0]["url"], "/orders");
}
// Upstream: HttpCallExtractorTest.php | leaves retry and timeout null when the code declares neither
#[test]
fn missing_http_policy_stays_unknown() {
    let c = calls(&handler(
        "http::get(\"https://api.example.test/orders\").await?;",
    ));
    for key in ["timeout", "retryTimes", "retrySleep"] {
        assert!(c[0][key].is_null());
    }
}
// Upstream: HttpCallExtractorTest.php | claims nothing about a URL held in a variable
#[test]
fn unknown_url_does_not_invent_an_address() {
    let c = calls(&handler("http::get(endpoint).await?;"));
    assert_eq!(c.len(), 1);
    assert_eq!(c[0]["method"], "GET");
    assert_eq!(c[0]["url"], "");
    assert_eq!(c[0]["host"], "");
    assert_eq!(c[0]["urlSource"], "dynamic");
}
// Upstream: HttpCallExtractorTest.php | takes the verb out of send()
// Port: Laravel Rust's method-and-URL constructor is request(Method, url); send() executes the pending request.
#[test]
fn explicit_http_method_is_reported() {
    let c = calls(&handler(
        "http::request(laravel::http::Method::PUT,\"https://api.example.test/orders/1\").await?;",
    ));
    assert_eq!(c.len(), 1);
    assert_eq!(c[0]["method"], "PUT");
    assert_eq!(c[0]["url"], "https://api.example.test/orders/1");
}
// Upstream: HttpCallExtractorTest.php | ignores facade calls that are not requests
#[test]
fn non_request_http_helpers_do_not_create_calls() {
    assert!(calls(&handler("http::fake(); http::response(\"ok\");")).is_empty());
}
// Upstream: HttpCallExtractorTest.php | does not mistake an ordinary get() for a request
#[test]
fn unrelated_get_is_not_an_http_call() {
    assert!(calls(&handler("repository.get(\"orders\");")).is_empty());
}
// Upstream: HttpCallExtractorTest.php | leaves file_get_contents alone when nothing proves it is a URL
// Port: std::fs is the Rust file-reading boundary; it must never produce an outgoing HTTP annotation.
#[test]
fn filesystem_reads_are_not_http_calls() {
    assert!(
        calls(&handler(
            "std::fs::read_to_string(path); std::fs::read_to_string(\"data.json\");"
        ))
        .is_empty()
    );
}
// Upstream: HttpCallExtractorTest.php | finds a call inside a loop
#[test]
fn http_inside_loop_is_visible() {
    let c = calls(&handler(
        "for id in ids {http::get(format!(\"https://api.example.test/orders/{id}\")).await?;}",
    ));
    assert_eq!(c.len(), 1);
    assert_eq!(c[0]["host"], "api.example.test");
}
// Upstream: HttpCallExtractorTest.php | finds a call inside a closure passed to another call
#[test]
fn http_inside_callback_is_visible() {
    assert_eq!(
        calls(&handler(
            "retry(3,||async {http::get(\"https://api.example.test/orders\").await?;});"
        ))
        .len(),
        1
    );
}
// Upstream: HttpCallExtractorTest.php | counts a call in a closure once, not once per enclosing step
#[test]
fn http_callback_is_not_double_counted() {
    assert_eq!(calls(&handler("let result=retry(3,||async {return http::get(\"https://api.example.test/orders\").await;});")).len(),1);
}
// Upstream: HttpCallExtractorTest.php | finds a call used as a condition
#[test]
fn http_condition_is_visible() {
    let c = calls(&handler(
        "if http::get(\"https://api.example.test/ping\").await?.failed(){return;}",
    ));
    assert_eq!(c.len(), 1);
    assert_eq!(c[0]["method"], "GET");
}
// Upstream: HttpCallExtractorTest.php | finds a call in a return statement
#[test]
fn http_return_is_visible() {
    assert_eq!(
        calls(&handler(
            "return http::get(\"https://api.example.test/orders\").await?.json();"
        ))
        .len(),
        1
    );
}

fn configured(enabled: Option<bool>) -> Scan {
    let tmp = fixture(
        "pub async fn handle(){return http::get(\"https://api.example.test/orders\").await;}",
    );
    if let Some(enabled) = enabled {
        let manifest = tmp.path().join("Cargo.toml");
        let mut text = fs::read_to_string(&manifest).unwrap();
        text.push_str(&format!(
            "\n[package.metadata.laravel-brain.outgoing-http]\nenabled={enabled}\n"
        ));
        fs::write(manifest, text).unwrap();
    }
    scan(tmp.path()).unwrap()
}
// Upstream: HttpCallExtractorTest.php | detects outgoing calls by default
// Upstream: HttpCallExtractorTest.php | detects outgoing calls when the entry is absent
// Upstream: HttpCallExtractorTest.php | ships the key the analyzer reads, defaulting to on
// Port: Rust's published configuration is the Cargo metadata contract exercised through scan(), not a publishable PHP config file.
#[test]
fn outgoing_http_is_enabled_by_default() {
    assert_eq!(calls(&configured(None)).len(), 1);
}
// Upstream: HttpCallExtractorTest.php | detects outgoing calls when the entry is true
#[test]
fn outgoing_http_accepts_explicit_enable() {
    assert_eq!(calls(&configured(Some(true))).len(), 1);
}
// Upstream: HttpCallExtractorTest.php | reports nothing when detection is switched off
// Upstream: HttpCallExtractorTest.php | reports none when the entry is false
// Upstream: HttpCallExtractorTest.php | leaves the key off every node when the graph builder is told to skip detection
#[test]
fn outgoing_http_disable_removes_flow_and_graph_annotations() {
    let s = configured(Some(false));
    assert!(calls(&s).is_empty());
    assert!(
        s.graph
            .nodes
            .iter()
            .all(|n| n.data.get("httpCalls").is_none())
    );
    assert!(!calls(&configured(Some(true))).is_empty());
}
// Upstream: HttpCallExtractorTest.php | still charts the flow when detection is switched off
#[test]
fn outgoing_http_disable_keeps_flow() {
    let s = configured(Some(false));
    let steps = node(&s, "fn::crate::handle")["flowSteps"].clone();
    assert_eq!(steps.as_array().unwrap().len(), 1);
    assert_eq!(steps[0]["type"], "return");
    assert!(steps[0]["label"].as_str().unwrap().contains("get"));
    assert!(steps[0].get("http").is_none());
}
// Upstream: HttpCallExtractorTest.php | leaves the key off nodes that call nobody
#[test]
fn functions_without_requests_have_no_http_metadata() {
    let s = handler("let a=1;");
    assert!(
        s.graph
            .nodes
            .iter()
            .all(|n| n.data.get("httpCalls").is_none())
    );
}
// Upstream: HttpCallExtractorTest.php | follows a pending request parked in a variable
#[test]
fn pending_request_variable_keeps_builder_settings() {
    let c = calls(&handler(
        "let request=http::base_url(\"https://api.example.test\").timeout(9.seconds());request.delete(\"/orders/1\").await?;",
    ));
    assert_eq!(c.len(), 1);
    assert_eq!(c[0]["method"], "DELETE");
    assert_eq!(c[0]["url"], "https://api.example.test/orders/1");
    assert_eq!(c[0]["timeout"], 9);
}
// Upstream: HttpCallExtractorTest.php | reports a call on a client constructed in the same method
// Port: Laravel Rust's Client/PendingRequest supplies base URL defaults; reqwest has no Guzzle-style base_uri constructor option.
#[test]
fn constructed_client_keeps_its_defaults() {
    let c = calls(&handler(
        "let client=http::Client::new().timeout(2500.milliseconds()).base_url(\"https://ledger.test\");client.request(laravel::http::Method::POST,\"/v2/entries\").await?;",
    ));
    assert_eq!(c.len(), 1);
    assert_eq!(c[0]["client"], "laravel");
    assert_eq!(c[0]["method"], "POST");
    assert_eq!(c[0]["url"], "https://ledger.test/v2/entries");
    assert_eq!(c[0]["timeout"], 2.5);
}
// Upstream: HttpCallExtractorTest.php | reports an inline client and marks the async verbs async
// Port: reqwest's async Client replaces Guzzle; Rust awaits the request rather than spelling getAsync.
#[test]
fn inline_async_client_is_recognized() {
    let c = calls(&handler(
        "reqwest::Client::new().get(\"https://ledger.test/v2/balance\").send().await?;",
    ));
    assert_eq!(c.len(), 1);
    assert_eq!(c[0]["client"], "reqwest");
    assert_eq!(c[0]["method"], "GET");
    assert_eq!(c[0]["async"], true);
}
// Upstream: HttpCallExtractorTest.php | prefers a per-request timeout over the client default
#[test]
fn request_timeout_overrides_the_client() {
    let c = calls(&handler(
        "let client=reqwest::Client::builder().timeout(std::time::Duration::from_secs(30)).build()?;client.get(\"https://ledger.test/v2/balance\").timeout(std::time::Duration::from_secs(2)).send().await?;",
    ));
    assert_eq!(c[0]["timeout"], 2);
}
// Upstream: HttpCallExtractorTest.php | says nothing about a client it never saw constructed
// Port: An untyped unresolved receiver stays unknown; a declared Rust reqwest::Client type is positive evidence even when injected.
#[test]
fn unknown_client_is_not_guessed_from_its_name() {
    assert!(calls(&handler("client.get(\"https://ledger.test/v2/balance\");")).is_empty());
}
// Upstream: HttpCallExtractorTest.php | does not carry a client from one method into the next
#[test]
fn client_settings_do_not_leak_between_functions() {
    let s = analyze(
        "async fn first(){let client=http::base_url(\"https://ledger.test\");client.get(\"/v2/balance\").await;}pub async fn handle(){client.get(\"/v2/balance\").await;}",
    );
    assert_eq!(
        node(&s, "fn::crate::first")["httpCalls"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
    assert!(calls(&s).is_empty());
}
// Upstream: HttpCallExtractorTest.php | follows a client assigned to a property of this class
#[test]
fn assigned_client_field_keeps_its_base() {
    let s = analyze(
        "struct Subject{client:PendingRequest} pub async fn handle(mut subject:Subject){subject.client=http::base_url(\"https://ledger.test\");subject.client.post(\"/v2/entries\").await;}",
    );
    let c = calls(&s);
    assert_eq!(c.len(), 1);
    assert_eq!(c[0]["url"], "https://ledger.test/v2/entries");
}
// Upstream: HttpCallExtractorTest.php | recognises the call once the project declares api(): PendingRequest
// Upstream: PendingRequestAnalyzerTest.php | finds a method that declares it returns a pending request
// Upstream: PendingRequestAnalyzerTest.php | keeps the base URL, timeout and retry the builder declares
#[test]
fn declared_request_factory_carries_settings_to_its_caller() {
    let s = analyze(
        "fn api()->PendingRequest{http::base_url(\"https://api.example.test\").timeout(5.seconds()).retry(3,100.milliseconds())}pub async fn handle(){api().get(\"/me\").await;}",
    );
    let c = calls(&s);
    assert_eq!(c.len(), 1);
    assert_eq!(c[0]["client"], "laravel");
    assert_eq!(c[0]["method"], "GET");
    assert_eq!(c[0]["url"], "https://api.example.test/me");
    assert_eq!(c[0]["timeout"], 5);
    assert_eq!(c[0]["retryTimes"], 3);
    assert_eq!(c[0]["retrySleep"], 100.0);
}
fn factory(body: &str) -> Scan {
    analyze(&format!(
        "struct Api;impl Api{{{body}}}pub async fn handle(){{Api.api().get(\"/me\").await;}}"
    ))
}
// Upstream: HttpCallExtractorTest.php | does not recognise a call through a client method on its own
#[test]
fn unknown_factory_does_not_invent_http() {
    assert!(calls(&handler("client.api().get(\"/me\").await;")).is_empty());
}
// Upstream: PendingRequestAnalyzerTest.php | ignores a method with the same name that returns something else
#[test]
fn factory_name_without_http_return_type_is_not_evidence() {
    assert!(calls(&factory("fn api(&self)->Vec<String>{vec![]}")).is_empty());
}
// Upstream: PendingRequestAnalyzerTest.php | ignores a method with no return type at all
#[test]
fn factory_without_return_type_is_not_evidence() {
    assert!(
        calls(&factory(
            "fn api(&self){http::base_url(\"https://api.example.test\");}"
        ))
        .is_empty()
    );
}
// Upstream: PendingRequestAnalyzerTest.php | reads through a nullable return type
// Port: Option<PendingRequest> is Rust's nullable request type.
#[test]
fn optional_request_factory_is_recognized() {
    let s = analyze(
        "fn api()->Option<PendingRequest>{Some(http::base_url(\"https://api.example.test\"))}pub async fn handle(){api().unwrap().get(\"/me\").await;}",
    );
    assert_eq!(calls(&s)[0]["url"], "https://api.example.test/me");
}
// Upstream: PendingRequestAnalyzerTest.php | reads through a union return type
// Port: Result<PendingRequest, Error> is the explicit Rust success/error union; settings come only from its known request branch.
#[test]
fn result_request_factory_is_recognized() {
    let s = analyze(
        "fn api()->Result<PendingRequest,Error>{Ok(http::base_url(\"https://api.example.test\"))}pub async fn handle(){api()?.get(\"/me\").await;}",
    );
    assert_eq!(calls(&s)[0]["url"], "https://api.example.test/me");
}
// Upstream: PendingRequestAnalyzerTest.php | does not accept a class of the project's own that happens to be called PendingRequest
#[test]
fn unrelated_pending_request_name_is_not_http() {
    let s = analyze(
        "mod custom{pub struct PendingRequest;}fn api()->custom::PendingRequest{custom::PendingRequest}pub async fn handle(){api().get(\"/me\");}",
    );
    assert!(calls(&s).is_empty());
}
// Upstream: PendingRequestAnalyzerTest.php | reads a request parked in a variable before it is returned
#[test]
fn factory_local_variable_keeps_settings() {
    let c = calls(&factory(
        "fn api(&self)->PendingRequest{let request=http::base_url(\"https://api.example.test\").timeout(9.seconds());return request;}",
    ));
    assert_eq!(c[0]["url"], "https://api.example.test/me");
    assert_eq!(c[0]["timeout"], 9);
}
// Upstream: PendingRequestAnalyzerTest.php | reads the policy a wrapper applies to a request handed to it
// Upstream: PendingRequestAnalyzerTest.php | carries the settings of a builder that leans on another builder
// Upstream: HttpCallExtractorTest.php | follows a pending request handed through a wrapper
// Upstream: HttpCallExtractorTest.php | keeps the base url the wrapped request was built with
#[test]
fn declared_wrapper_preserves_base_and_applies_its_policy() {
    let direct = analyze(
        "fn apply(request:PendingRequest)->PendingRequest{request.retry(4,250.milliseconds()).timeout(7.seconds())}pub async fn handle(){apply(http::base_url(\"https://api.example.test\")).get(\"/me\").await;}",
    );
    let d = calls(&direct);
    assert_eq!(d[0]["timeout"], 7);
    assert_eq!(d[0]["retryTimes"], 4);
    assert_eq!(d[0]["retrySleep"], 250.0);
    assert_eq!(d[0]["url"], "https://api.example.test/me");
    let s = analyze(
        "fn apply(request:PendingRequest)->PendingRequest{request.retry(4,250.milliseconds()).timeout(7.seconds())}fn api()->PendingRequest{apply(http::base_url(\"https://api.example.test\")).timeout(5.seconds())}pub async fn handle(){let request=api();request.get(\"/me\").await;}",
    );
    let c = calls(&s);
    assert_eq!(c.len(), 1);
    assert_eq!(c[0]["url"], "https://api.example.test/me");
    assert_eq!(c[0]["timeout"], 5);
    assert_eq!(c[0]["retryTimes"], 4);
    assert_eq!(c[0]["retrySleep"], 250.0);
}
// Upstream: PendingRequestAnalyzerTest.php | reports a builder it cannot read with no settings rather than guessed ones
#[test]
fn opaque_factory_keeps_call_without_guessed_settings() {
    let c = calls(&factory(
        "fn api(&self)->PendingRequest{self.make_something_unknown()}",
    ));
    assert_eq!(c.len(), 1);
    assert_eq!(c[0]["url"], "/me");
    assert_eq!(c[0]["host"], "");
    assert!(c[0]["timeout"].is_null());
    assert!(c[0]["retryTimes"].is_null());
}
// Upstream: HttpCallExtractorTest.php | lets the call site override what the builder declared
#[test]
fn call_site_overrides_factory_settings() {
    let s = analyze(
        "fn api()->PendingRequest{http::base_url(\"https://api.example.test\").timeout(30.seconds())}pub async fn handle(){api().timeout(1.seconds()).get(\"/me\").await;}",
    );
    assert_eq!(calls(&s)[0]["timeout"], 1);
}
// Upstream: HttpCallExtractorTest.php | recognises a static factory declared the same way
#[test]
fn static_factory_is_recognized() {
    let s = analyze(
        "struct Api;impl Api{fn request()->PendingRequest{http::base_url(\"https://api.example.test\")}}pub async fn handle(){Api::request().post(\"/orders\").await;}",
    );
    let c = calls(&s);
    assert_eq!(c.len(), 1);
    assert_eq!(c[0]["method"], "POST");
    assert_eq!(c[0]["url"], "https://api.example.test/orders");
}
// Upstream: HttpCallExtractorTest.php | does not call a wrapper that never held a request an outgoing call
#[test]
fn unrelated_wrapper_is_not_a_request() {
    assert!(
        calls(&handler(
            "let request=Retry::apply(config).timeout(5);request.get(\"/items\");"
        ))
        .is_empty()
    );
}
// Upstream: PendingRequestAnalyzerTest.php | accepts a declaration on an interface
#[test]
fn trait_request_return_type_is_evidence_without_implementation() {
    let s = analyze(
        "trait Client{fn api(&self)->PendingRequest;}pub async fn handle(client:&dyn Client){client.api().get(\"/me\").await;}",
    );
    let c = calls(&s);
    assert_eq!(c.len(), 1);
    assert_eq!(c[0]["url"], "/me");
    assert!(c[0]["timeout"].is_null());
}
// Upstream: HttpCallExtractorTest.php | puts the calls a route reaches on its nodes, deduplicated
#[test]
fn graph_http_facts_are_deduplicated_in_source_order_and_stay_on_their_owner() {
    let s = analyze(
        r#"use laravel::routing::Router;pub fn routes(r:&mut Router){r.post("/payments",handle);}
async fn handle(){http::get("https://api.example.test/ping").await;http::get("https://api.example.test/ping").await;for id in ids{http::get(format!("https://api.example.test/orders/{id}")).await;}http::base_url("https://api.stripe.test").retry(3,250.milliseconds()).post("/v1/charges").await;ledger().await;}
async fn ledger(){reqwest::get("https://ledger.test/v2/balance").await;}
"#,
    );
    assert_eq!(s.manifest["totalRoutes"], 1);
    let rows = node(&s, "fn::crate::handle")["httpCalls"].clone();
    assert_eq!(rows.as_array().unwrap().len(), 3);
    assert_eq!(
        rows.as_array()
            .unwrap()
            .iter()
            .map(|r| r["url"].clone())
            .collect::<Vec<_>>(),
        vec![
            json!("https://api.example.test/ping"),
            json!("https://api.example.test/orders/…"),
            json!("https://api.stripe.test/v1/charges")
        ]
    );
    assert_eq!(rows[2]["retryTimes"], 3);
    assert_eq!(rows[2]["method"], "POST");
    assert_eq!(rows[2]["client"], "laravel");
    let service = node(&s, "fn::crate::ledger")["httpCalls"].clone();
    assert_eq!(service.as_array().unwrap().len(), 1);
    assert_eq!(service[0]["client"], "reqwest");
    assert_eq!(service[0]["url"], "https://ledger.test/v2/balance");
}

#[test]
fn changed_factory_settings_invalidate_cached_callers() {
    let root = fixture("mod client;pub async fn handle(){client::api().get(\"/me\").await;}");
    let helper = root.path().join("src/client.rs");
    let store = root.path().join("snapshot.json");
    fs::write(&helper,"use laravel::http::client::{self,PendingRequest};pub fn api()->PendingRequest{client::base_url(\"https://old.test\").timeout(3.seconds())}").unwrap();
    let before = laravel_brain::store::rescan(root.path(), &store).unwrap();
    assert_eq!(calls(&before)[0]["host"], "old.test");
    fs::write(&helper,"use laravel::http::client::{self,PendingRequest};pub fn api()->PendingRequest{client::base_url(\"https://new.test\").timeout(9.seconds())}").unwrap();
    let changed = laravel_brain::store::rescan(root.path(), &store).unwrap();
    let cold = scan(root.path()).unwrap();
    assert_eq!(calls(&changed)[0]["host"], "new.test");
    assert_eq!(calls(&changed)[0]["timeout"], 9);
    assert_eq!(calls(&changed), calls(&cold));
}
// Upstream: HttpCallExtractorTest.php | reports curl_exec with what the handle was told
// Port: curl::easy::Easy's url/post/timeout/perform methods are the Rust libcurl handle API (docs.rs/curl/0.4.51/curl/easy/struct.Easy.html).
#[test]
fn curl_handle_settings_reach_the_perform_step() {
    let c = calls(&handler(
        "let mut easy=curl::easy::Easy::new();easy.url(\"https://legacy.test/soap\")?;easy.post(true)?;easy.timeout(std::time::Duration::from_secs(4))?;easy.perform()?;",
    ));
    assert_eq!(c.len(), 1);
    assert_eq!(c[0]["client"], "curl");
    assert_eq!(c[0]["method"], "POST");
    assert_eq!(c[0]["url"], "https://legacy.test/soap");
    assert_eq!(c[0]["timeout"], 4);
    assert_eq!(c[0]["async"], false);
}
// Upstream: HttpCallExtractorTest.php | takes the URL from a later curl_setopt as readily as from curl_init
#[test]
fn curl_later_url_replaces_an_earlier_one() {
    let c = calls(&handler(
        "let mut easy=curl::easy::Easy::new();easy.url(\"https://old.test\")?;easy.url(\"https://legacy.test/rpc\")?;easy.perform()?;",
    ));
    assert_eq!(c.len(), 1);
    assert_eq!(c[0]["url"], "https://legacy.test/rpc");
}
// Upstream: HttpCallExtractorTest.php | reports file_get_contents on a visible http URL
// Port: Rust's free reqwest::get is the URL-reading convenience function; std::fs does not implement PHP's HTTP stream wrapper.
#[test]
fn free_http_get_reports_literal_destination() {
    let c = calls(&handler(
        "let response=reqwest::get(\"https://raw.test/data.json\").await?;",
    ));
    assert_eq!(c.len(), 1);
    assert_eq!(c[0]["client"], "reqwest");
    assert_eq!(c[0]["method"], "GET");
    assert_eq!(c[0]["host"], "raw.test");
}
// Upstream: HttpCallExtractorTest.php | carries the builder settings to the call site
// Upstream: HttpCallExtractorTest.php | finds the call a client class builds and a service sends, end to end
// Upstream: HttpCallExtractorTest.php | scans for request builders as part of a build, and not when detection is off
#[test]
fn cross_file_client_wrapper_and_service_preserve_http_facts_and_disable_together() {
    let root =
        fixture("mod client;mod policy;mod service;pub async fn handle(){service::sync().await;}");
    fs::write(root.path().join("src/client.rs"),"use laravel::http::client::{self,PendingRequest};pub struct Client;impl Client{pub fn api(&self)->PendingRequest{crate::policy::apply(client::base_url(\"https://api.allegro.test\")).timeout(5.seconds())}}").unwrap();
    fs::write(root.path().join("src/policy.rs"),"use laravel::http::client::PendingRequest;pub fn apply(request:PendingRequest)->PendingRequest{request.retry(3,100.milliseconds())}").unwrap();
    fs::write(
        root.path().join("src/service.rs"),
        "pub async fn sync(){crate::client::Client.api().get(\"/sale/offers\").await;}",
    )
    .unwrap();
    let s = scan(root.path()).unwrap();
    let owners: Vec<_> = s
        .graph
        .nodes
        .iter()
        .filter(|n| n.data.get("httpCalls").is_some())
        .collect();
    assert_eq!(owners.len(), 1);
    assert_eq!(owners[0].id, "fn::crate::service::sync");
    let c = &owners[0].data["httpCalls"][0];
    assert_eq!(c["method"], "GET");
    assert_eq!(c["url"], "https://api.allegro.test/sale/offers");
    assert_eq!(c["host"], "api.allegro.test");
    assert_eq!(c["timeout"], 5);
    assert_eq!(c["retryTimes"], 3);
    let manifest = root.path().join("Cargo.toml");
    fs::write(
        &manifest,
        format!(
            "{}\n[package.metadata.laravel-brain.outgoing-http]\nenabled=false\n",
            fs::read_to_string(&manifest).unwrap()
        ),
    )
    .unwrap();
    assert!(
        scan(root.path())
            .unwrap()
            .graph
            .nodes
            .iter()
            .all(|n| n.data.get("httpCalls").is_none())
    );
}
// Upstream: HttpCallExtractorTest.php | still prefers a chain it can see over what a builder name promises
// Upstream: HttpCallExtractorTest.php | prefers the visible chain for an instance wrapper as well as a static one
// Port: Rust resolves wrapper receivers by type; same-named unrelated factories cannot override the actual input request.
#[test]
fn visible_wrapper_input_is_not_overwritten_by_an_unrelated_same_named_factory() {
    for call in [
        "Wrapper::apply(http::base_url(\"https://real.test\"))",
        "Wrapper.apply_to(http::base_url(\"https://real.test\"))",
    ] {
        let s = analyze(&format!(
            "struct Other;impl Other{{fn apply(_:PendingRequest)->PendingRequest{{http::base_url(\"https://wrong.test\")}}fn apply_to(&self,_:PendingRequest)->PendingRequest{{http::base_url(\"https://wrong.test\")}}}}struct Wrapper;impl Wrapper{{fn apply(request:PendingRequest)->PendingRequest{{request}}fn apply_to(&self,request:PendingRequest)->PendingRequest{{request}}}}pub async fn handle(){{{call}.get(\"/me\").await;}}"
        ));
        let c = calls(&s);
        assert_eq!(c.len(), 1);
        assert_eq!(c[0]["host"], "real.test");
    }
}
// Upstream: PendingRequestAnalyzerTest.php | finds nothing in a project whose source directories do not exist
// Port: An empty Cargo library has a mandatory entry file; unlike a PHP collector, a missing Cargo entry is an invalid project. The valid empty library has no request builders or HTTP annotations.
#[test]
fn empty_source_library_has_no_http_builders() {
    let s = analyze("");
    assert!(
        s.graph
            .nodes
            .iter()
            .all(|n| n.data.get("httpCalls").is_none())
    );
}

#[test]
fn same_named_unrelated_factory_is_not_a_guessed_http_call() {
    let s = analyze(
        "struct Api;impl Api{fn api(&self)->PendingRequest{http::base_url(\"https://real.test\")}}struct Cache;impl Cache{fn api(&self)->Cache{Cache}fn get(&self,key:&str){}}pub async fn handle(){Cache.api().get(\"some-key\");}",
    );
    assert!(calls(&s).is_empty());
}
#[test]
fn same_named_typed_factories_keep_their_own_settings() {
    let s = analyze(
        "struct One;impl One{fn api(&self)->PendingRequest{http::base_url(\"https://one.test\").timeout(5.seconds())}}struct Two;impl Two{fn api(&self)->PendingRequest{http::base_url(\"https://two.test\").timeout(5.seconds())}}pub async fn handle(){One.api().get(\"/me\").await;Two.api().get(\"/me\").await;}",
    );
    let c = calls(&s);
    assert_eq!(c.len(), 2);
    assert_eq!(c[0]["host"], "one.test");
    assert_eq!(c[1]["host"], "two.test");
    assert_eq!(c[0]["timeout"], 5);
    assert_eq!(c[1]["timeout"], 5);
}
#[test]
fn conditional_request_settings_do_not_claim_one_branch_as_certain() {
    let c = calls(&handler(
        "let mut request=http::base_url(\"https://old.test\").timeout(5.seconds());if choose {request=http::base_url(\"https://new.test\").timeout(5.seconds());}request.get(\"/me\").await;",
    ));
    assert_eq!(c.len(), 1);
    assert_eq!(c[0]["host"], "");
    assert_eq!(c[0]["timeout"], 5);
}
#[test]
fn callback_parameter_does_not_inherit_an_outer_clients_host() {
    let c = calls(&handler(
        "let request=http::base_url(\"https://outer.test\");run(|request:PendingRequest|{request.get(\"/me\");});",
    ));
    assert_eq!(c.len(), 1);
    assert_eq!(c[0]["host"], "");
}
#[test]
fn curl_disabling_post_does_not_report_stale_post() {
    let c = calls(&handler(
        "let mut easy=curl::easy::Easy::new();easy.url(\"https://legacy.test\")?;easy.post(true)?;easy.post(false)?;easy.perform()?;",
    ));
    assert_eq!(c[0]["method"], "GET");
}
