//! Source-level translations of the pinned PHP behavior tests.
use laravel_brain::{graph::Scan, scan};
use serde_json::{Value, json};
use std::fs;
fn fixture(body: &str) -> tempfile::TempDir {
    let root = tempfile::tempdir().unwrap();
    fs::create_dir(root.path().join("src")).unwrap();
    fs::write(root.path().join("Cargo.toml"),"[package]\nname='upstream-source'\nversion='0.1.0'\nedition='2024'\n[dependencies]\nlaravel-rust='=0.2.0'\nreqwest='0.13'\n").unwrap();
    fs::write(
        root.path().join("src/lib.rs"),
        format!("use laravel::cache; use laravel::routing::Router; {body}"),
    )
    .unwrap();
    root
}
fn run(body: &str) -> Scan {
    scan(fixture(body).path()).unwrap()
}
fn handler(body: &str) -> Scan {
    run(&format!("pub async fn handler(){{{body}}}"))
}
fn data(s: &Scan) -> &Value {
    &s.graph
        .nodes
        .iter()
        .find(|n| n.id == "fn::crate::handler")
        .unwrap()
        .data
}

// Upstream: FlowExtractorTest.php | shows the work inside a DB::transaction, not just the wrapper
// Upstream: FlowExtractorTest.php | marks a step carrying a body as the type the viewer descends into
#[test]
fn flow_transaction_callback_is_visible_with_its_real_children() {
    let s = handler("laravel::db::transaction(|| async {payer.charge();ledger.record();}).await?;");
    let steps = &data(&s)["flowSteps"];
    assert_eq!(steps.as_array().unwrap().len(), 1);
    assert_eq!(steps[0]["type"], "loop");
    assert!(steps[0]["label"].as_str().unwrap().contains("transaction"));
    assert_eq!(steps[0]["body"].as_array().unwrap().len(), 2);
    assert!(
        steps[0]["body"][0]["label"]
            .as_str()
            .unwrap()
            .contains("charge")
    );
    assert!(
        steps[0]["body"][1]["label"]
            .as_str()
            .unwrap()
            .contains("record")
    );
}

// Upstream: FlowExtractorTest.php | descends into an arrow function too
#[test]
fn flow_descends_into_expression_closures() {
    let s = handler("items.map(|item| payer.charge(item));");
    assert!(
        data(&s)["flowSteps"][0]["body"][0]["label"]
            .as_str()
            .unwrap()
            .contains("charge")
    );
    assert_eq!(data(&s)["flowSteps"][0]["body"][0]["type"], "return");
}
// Upstream: FlowExtractorTest.php | leaves a call without a callback exactly as it was
#[test]
fn flow_plain_calls_have_no_body() {
    let s = handler("payer.charge();");
    let step = &data(&s)["flowSteps"][0];
    assert_eq!(step["type"], "call");
    assert!(step.get("body").is_none());
}
// Upstream: FlowExtractorTest.php | keeps the calls a closure makes visible to the flow, nested one level
#[test]
fn flow_preserves_nested_callback_work() {
    let s = handler("items.each(|item| {payer.charge(item);ledger.record();});");
    let b = &data(&s)["flowSteps"][0]["body"];
    assert_eq!(b.as_array().unwrap().len(), 2);
    assert!(b[0]["label"].as_str().unwrap().contains("charge"));
    assert!(b[1]["label"].as_str().unwrap().contains("record"));
}
// Upstream: FlowExtractorTest.php | labels a closure by its signature rather than its whole body
#[test]
fn flow_closure_labels_do_not_repeat_the_body() {
    let s = handler("let constraint=|query,user| {query.where_belongs_to(user);};");
    let label = data(&s)["flowSteps"][0]["label"].as_str().unwrap();
    assert!(label.contains("constraint"));
    assert!(label.contains("query"));
    assert!(!label.contains("where_belongs_to"));
}

// Upstream: FlowExtractorTest.php | labels an arrow function by its signature too
#[test]
fn flow_expression_closure_labels_hide_implementation() {
    let s = handler("let ids=items.filter(|item| item.id>10);");
    let label = data(&s)["flowSteps"][0]["label"].as_str().unwrap();
    assert!(label.contains("item"));
    assert!(!label.contains("> 10"));
}

// Upstream: FlowExtractorTest.php | charts a cache call as its own step type, not an anonymous call
#[test]
fn flow_cache_calls_expose_operation_payload() {
    let s = handler("cache::forget(\"users.index\").await?;");
    let step = &data(&s)["flowSteps"][0];
    assert_eq!(step["type"], "cache");
    assert_eq!(step["cache"]["kind"], "invalidate");
    assert_eq!(step["cache"]["method"], "forget");
    assert_eq!(step["cache"]["key"], "users.index");
}

// Upstream: FlowExtractorTest.php | charts an assignment from the cache as a cache step
#[test]
fn flow_cache_assignments_retain_binding_and_cache_type() {
    let s = handler("let users=cache::get(\"users.index\").await?;");
    let step = &data(&s)["flowSteps"][0];
    assert_eq!(step["type"], "cache");
    assert!(step["label"].as_str().unwrap().contains("users ="));
    assert_eq!(step["cache"]["kind"], "read");
}
// Upstream: FlowExtractorTest.php | leaves a returned cache read drawn as a return, with the details attached
#[test]
fn flow_cache_returns_keep_terminal_type() {
    let s = handler("return cache::get(\"users.index\").await?;");
    let step = &data(&s)["flowSteps"][0];
    assert_eq!(step["type"], "return");
    assert_eq!(step["cache"]["kind"], "read");
}
// Upstream: FlowExtractorTest.php | keeps the cache details on a remember() whose body it descends into
#[test]
fn flow_cache_callbacks_preserve_effects_and_children() {
    let s = handler("cache::remember(\"users.index\",600,|| async {return repo.all();}).await?;");
    let step = &data(&s)["flowSteps"][0];
    assert_eq!(step["type"], "loop");
    assert_eq!(step["body"].as_array().unwrap().len(), 1);
    assert_eq!(step["cache"]["kind"], "read");
    assert_eq!(step["cache"]["method"], "remember");
    assert_eq!(step["cache"]["ttl"], 600);
}
// Upstream: FlowExtractorTest.php | leaves a step that touches no cache without a cache key
#[test]
fn flow_does_not_invent_cache_payloads() {
    let s = handler("service.work();");
    assert!(data(&s)["flowSteps"][0].get("cache").is_none());
    assert!(!data(&s)["flowSteps"].to_string().contains("_span"));
}
// Upstream: FlowExtractorTest.php | detects cache operations without being asked to
#[test]
fn flow_cache_detection_is_on_by_default() {
    let s = handler("cache::forget(\"users.index\").await?;");
    assert!(data(&s)["flowSteps"][0]["cache"].is_object());
}

// Upstream: FlowExtractorTest.php | stops descending into callbacks nested past any depth real code reaches
// Port: Checks the same 200-level input and 32-level output bound through the whole CLI; the PHP extractor-only 500ms timing assertion is not applied to a full Rust scan.
#[test]
fn flow_limits_pathological_callback_nesting() {
    let mut body = "service.leaf();".to_string();
    for _ in 0..200 {
        body = format!("service.wrap(|| {{{body}}});");
    }
    let root = fixture(&format!("pub fn handler() {{{body}}}"));
    let path = root.path().join("scan.json");
    let result = std::process::Command::new(env!("CARGO_BIN_EXE_laravel-brain"))
        .args(["scan", "--project"])
        .arg(root.path())
        .arg("--store")
        .arg(&path)
        .output()
        .unwrap();
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    let value: Value = serde_json::from_slice(&fs::read(path).unwrap()).unwrap();
    let steps = &value["graph"]["nodes"]
        .as_array()
        .unwrap()
        .iter()
        .find(|n| n["id"] == "fn::crate::handler")
        .unwrap()["data"]["flowSteps"];
    assert_eq!(steps.as_array().unwrap().len(), 1);
    let mut cursor = steps;
    let mut depth = 0;
    while cursor[0]["body"].as_array().is_some_and(|a| !a.is_empty()) {
        depth += 1;
        cursor = &cursor[0]["body"];
    }
    assert!(depth > 1 && depth <= 32, "{depth} visible callback levels");
}

#[test]
fn excessive_source_nesting_is_an_error_and_retains_the_last_snapshot() {
    let root = fixture("pub fn handler() {}");
    let path = root.path().join("scan.json");
    laravel_brain::store::rescan(root.path(), &path).unwrap();
    let before = fs::read(&path).unwrap();
    let source = format!(
        "pub fn handler() {{let _={}0{};}}",
        "(".repeat(700),
        ")".repeat(700)
    );
    fs::write(root.path().join("src/lib.rs"), source).unwrap();
    let result = std::process::Command::new(env!("CARGO_BIN_EXE_laravel-brain"))
        .args(["scan", "--project"])
        .arg(root.path())
        .arg("--store")
        .arg(&path)
        .output()
        .unwrap();
    assert!(!result.status.success());
    assert!(String::from_utf8_lossy(&result.stderr).contains("512 delimiter levels"));
    assert_eq!(fs::read(path).unwrap(), before);
}

// Upstream: CacheOperationGraphTest.php | reports one row for a key the same method forgets twice
// Upstream: CacheOperationDetectorTest.php | gives two calls that say the same thing the same signature
#[test]
fn cache_operations_deduplicate_identical_facts_but_keep_different_keys() {
    let s = handler(
        "cache::forget(\"users\").await;cache::forget(\"users\").await;cache::forget(\"orders\").await;",
    );
    let ops = data(&s)["cacheOps"].as_array().unwrap();
    assert_eq!(ops.len(), 2);
    assert!(ops.iter().any(|o| o["key"] == "users"));
    assert!(ops.iter().any(|o| o["key"] == "orders"));
}

// Upstream: CacheOperationGraphTest.php | leaves a node that touches no cache without the key entirely
#[test]
fn cache_free_nodes_have_no_empty_cache_section() {
    let s = handler("service.work();");
    assert!(data(&s).get("cacheOps").is_none());
}

fn configured_cache(enabled: &str) -> Scan {
    let root = fixture(
        "pub async fn handler(){let users=cache::get(\"users\").await?;service.work();return users;}",
    );
    let path = root.path().join("Cargo.toml");
    let mut manifest = fs::read_to_string(&path).unwrap();
    if !enabled.is_empty() {
        manifest.push_str(&format!(
            "\n[package.metadata.laravel-brain.cache-operations]\nenabled={enabled}\n"
        ));
    }
    fs::write(path, manifest).unwrap();
    scan(root.path()).unwrap()
}
// Upstream: CacheOperationsConfigTest.php | detects none when the config turns them off
// Upstream: CacheOperationGraphTest.php | attaches nothing anywhere once the feature is switched off
// Upstream: CacheOperationGraphTest.php | switched off means the detection never ran, not that its answers were dropped
// Upstream: FlowExtractorTest.php | does not look for a cache call at all once detection is off
#[test]
fn disabling_cache_analysis_omits_node_and_flow_effects() {
    let off = configured_cache("false");
    assert!(
        off.graph
            .nodes
            .iter()
            .all(|n| n.data.get("cacheOps").is_none())
    );
    assert!(!data(&off)["flowSteps"].to_string().contains("\"cache\""));
    let on = configured_cache("true");
    assert!(
        data(&on)["cacheOps"]
            .as_array()
            .is_some_and(|a| !a.is_empty())
    );
    assert!(data(&on)["flowSteps"][0]["cache"].is_object());
}

// Upstream: CacheOperationsConfigTest.php | detects cache operations when the config says nothing at all
// Upstream: CacheOperationGraphTest.php | detects cache operations by default, with nobody asking for them
#[test]
fn cache_analysis_defaults_on() {
    assert!(
        !data(&configured_cache(""))["cacheOps"]
            .as_array()
            .unwrap()
            .is_empty()
    );
}
// Upstream: CacheOperationsConfigTest.php | detects cache operations when the config turns them on
#[test]
fn cache_analysis_can_be_explicitly_enabled() {
    assert!(
        !data(&configured_cache("true"))["cacheOps"]
            .as_array()
            .unwrap()
            .is_empty()
    );
}
// Upstream: CacheOperationsConfigTest.php | treats a falsy config value as off
#[test]
fn cache_analysis_accepts_zero_as_disabled() {
    assert!(data(&configured_cache("0")).get("cacheOps").is_none());
}
// Upstream: CacheOperationGraphTest.php | charts the same flow either way, minus the cache typing
// Upstream: FlowExtractorTest.php | charts the same steps with detection off, minus the cache typing
#[test]
fn cache_toggle_preserves_flow_labels_order_and_non_cache_steps() {
    let on = configured_cache("true");
    let off = configured_cache("false");
    let on = data(&on)["flowSteps"].as_array().unwrap();
    let off = data(&off)["flowSteps"].as_array().unwrap();
    assert_eq!(
        on.iter().map(|s| &s["label"]).collect::<Vec<_>>(),
        off.iter().map(|s| &s["label"]).collect::<Vec<_>>()
    );
    assert_eq!(
        on.iter()
            .map(|s| s["type"].as_str().unwrap())
            .collect::<Vec<_>>(),
        vec!["cache", "call", "return"]
    );
    assert_eq!(
        off.iter()
            .map(|s| s["type"].as_str().unwrap())
            .collect::<Vec<_>>(),
        vec!["assign", "call", "return"]
    );
}

// Upstream: CacheOperationGraphTest.php | reaches a cache call nested inside a branch
#[test]
fn cache_analysis_finds_operations_inside_branches() {
    let s = handler("if enabled {cache::store(\"redis\")?.get(\"users\").await?;}");
    assert_eq!(data(&s)["cacheOps"][0]["store"], "redis");
    assert_eq!(data(&s)["cacheOps"][0]["method"], "get");
}
// Upstream: CacheOperationGraphTest.php | survives the round trip through the graph JSON
#[test]
fn cache_facts_preserve_all_fields_in_serialized_graphs() {
    let s = handler("cache::put(\"users\",value,60).await?;");
    let decoded: Scan = serde_json::from_slice(&serde_json::to_vec(&s).unwrap()).unwrap();
    let op = &data(&decoded)["cacheOps"][0];
    for key in ["kind", "method", "key", "keyKind", "store", "tags", "ttl"] {
        assert!(op.get(key).is_some(), "{key}");
    }
}
// Upstream: CacheOperationGraphTest.php | attributes a service cache call to the service, not to the action above it
#[test]
fn cache_facts_stay_on_the_function_that_performs_them() {
    let s = run(
        "pub async fn handler(){service().await;} async fn service(){cache::remember(\"report\",60,||async{1}).await;}",
    );
    assert!(data(&s).get("cacheOps").is_none());
    assert_eq!(
        s.graph
            .nodes
            .iter()
            .find(|n| n.id == "fn::crate::service")
            .unwrap()
            .data["cacheOps"][0]["method"],
        "remember"
    );
}

// Upstream: CacheOperationDetectorTest.php | classifies each cache method by what it does to cache state
// Port: PHP forever/rememberForever have no named equivalent in Laravel Rust 0.2; the 11 shared operations are covered here.
#[test]
fn cache_methods_have_the_original_operation_kinds() {
    for (call, kind, method) in [
        ("get(\"users\")", "read", "get"),
        ("has(\"users\")", "read", "has"),
        ("remember(\"users\",60,||async{1})", "read", "remember"),
        ("put(\"users\",value,60)", "write", "put"),
        ("add(\"users\",value,60)", "write", "add"),
        ("increment(\"hits\",1)", "write", "increment"),
        ("decrement(\"hits\",1)", "write", "decrement"),
        ("forget(\"users\")", "invalidate", "forget"),
        ("flush()", "invalidate", "flush"),
        ("pull(\"users\")", "invalidate", "pull"),
        ("lock(\"deploy\",30)", "lock", "lock"),
    ] {
        let s = handler(&format!("cache::{call}.await;"));
        let op = &data(&s)["cacheOps"][0];
        assert_eq!(op["kind"], kind, "{call}");
        assert_eq!(op["method"], method, "{call}");
    }
}
// Upstream: CacheOperationDetectorTest.php | reads a literal key
#[test]
fn cache_literal_keys_are_exact() {
    let s = handler("cache::get(\"users.index\").await;");
    let op = &data(&s)["cacheOps"][0];
    assert_eq!(op["key"], "users.index");
    assert_eq!(op["keyKind"], "literal");
}
// Upstream: CacheOperationDetectorTest.php | says the key is computed instead of printing the variable holding it
#[test]
fn cache_unknown_keys_are_marked_computed() {
    let s = handler("cache::forget(key).await;");
    let op = &data(&s)["cacheOps"][0];
    assert_eq!(op["key"], "");
    assert_eq!(op["keyKind"], "computed");
}
// Upstream: CacheOperationDetectorTest.php | reports no key at all for a call that clears the whole store
#[test]
fn cache_flush_has_no_key() {
    let s = handler("cache::flush().await;");
    let op = &data(&s)["cacheOps"][0];
    assert_eq!(op["key"], "");
    assert_eq!(op["keyKind"], "none");
}
// Upstream: CacheOperationDetectorTest.php | records a literal TTL against the argument each method puts it in
// Port: The forever variant has no named Rust equivalent; no-TTL reads and computed durations remain unknown.
#[test]
fn cache_ttl_uses_the_methods_actual_argument_position() {
    for (call, expected) in [
        ("put(\"k\",value,300)", json!(300)),
        ("remember(\"k\",3600,||async{1})", json!(3600)),
        ("lock(\"k\",30)", json!(30)),
        ("get(\"k\")", Value::Null),
        ("put(\"k\",value,computed())", Value::Null),
    ] {
        let s = handler(&format!("cache::{call}.await;"));
        assert_eq!(data(&s)["cacheOps"][0]["ttl"], expected, "{call}");
    }
}
// Upstream: CacheOperationDetectorTest.php | records the store a chain names
#[test]
fn cache_named_store_is_preserved() {
    let s = handler("cache::store(\"redis\")?.get(\"users\").await;");
    assert_eq!(data(&s)["cacheOps"][0]["store"], "redis");
    assert_eq!(data(&s)["cacheOps"][0]["kind"], "read");
}
// Upstream: CacheOperationDetectorTest.php | leaves the store empty when it is not a literal
#[test]
fn cache_dynamic_store_is_not_guessed() {
    let s = handler("cache::store(name)?.get(\"users\").await;");
    assert_eq!(data(&s)["cacheOps"][0]["store"], "");
    assert_eq!(data(&s)["cacheOps"][0]["key"], "users");
}
// Upstream: CacheOperationDetectorTest.php | resolves the facade through an import alias
#[test]
fn cache_import_aliases_resolve_to_the_same_effects() {
    let s =
        run("use laravel::cache as store;pub async fn handler(){store::forget(\"users\").await;}");
    assert_eq!(data(&s)["cacheOps"][0]["kind"], "invalidate");
    assert_eq!(data(&s)["cacheOps"][0]["key"], "users");
}
// Upstream: CacheOperationDetectorTest.php | ignores a get() on something that is not the cache
// Upstream: FlowExtractorTest.php | still refuses a chain that does not start at the cache
#[test]
fn cache_lookalikes_do_not_generate_effects() {
    for body in [
        "repository.get(\"users\");",
        "repository.tags([\"users\"]).forget(\"users\");",
        "crate::Redis::get(\"users\");",
        "cache::supports_tags();",
        "cache_control(\"no-store\");",
        "mutex.lock(\"imports\").get(||1);",
    ] {
        let s = handler(body);
        assert!(data(&s).get("cacheOps").is_none(), "{body}");
        assert!(data(&s)["flowSteps"][0].get("cache").is_none());
    }
}
// Upstream: CacheOperationDetectorTest.php | does not choke on a first-class callable
#[test]
fn cache_function_references_do_not_perform_operations() {
    let s = handler("let reader=cache::get::<String>;");
    assert!(data(&s).get("cacheOps").is_none());
}
// Upstream: FlowExtractorTest.php | sees through a memoising repository to the operation on it
#[test]
fn cache_memo_repository_exposes_the_real_read() {
    let s = handler("cache::memo()?.get(\"rates\").await;");
    assert_eq!(data(&s)["cacheOps"][0]["kind"], "read");
    assert_eq!(data(&s)["cacheOps"][0]["key"], "rates");
}

// Upstream: FlowExtractorTest.php | keeps a used lock a lock, rather than reading the verb applied to it
#[test]
fn cache_lock_get_is_a_lock_not_a_read() {
    let s = handler("cache::lock(\"imports\",10)?.get(||async{1}).await;");
    assert_eq!(data(&s)["flowSteps"][0]["cache"]["kind"], "lock");
    assert_eq!(data(&s)["flowSteps"][0]["cache"]["key"], "imports");
    assert_eq!(data(&s)["cacheOps"].as_array().unwrap().len(), 1);
}

// Upstream: FlowExtractorTest.php | reads a blocking lock the same way
#[test]
fn blocking_cache_locks_remain_lock_operations() {
    let s = handler("cache::lock(\"imports\",10)?.block(5).get(||async{1}).await;");
    assert_eq!(data(&s)["flowSteps"][0]["cache"]["kind"], "lock");
    assert_eq!(data(&s)["cacheOps"].as_array().unwrap().len(), 1);
}

// Upstream: CacheOperationDetectorTest.php | renders an interpolated key the same way as a concatenated one
// Port: Rust format! captures replace PHP string interpolation; braces identify source expressions, not runtime values.
#[test]
fn cache_format_keys_keep_their_readable_pattern() {
    let s = handler("cache::get(&format!(\"user:{id}:profile\")).await;");
    let op = &data(&s)["cacheOps"][0];
    assert_eq!(op["key"], "user:{id}:profile");
    assert_eq!(op["keyKind"], "constructed");
}

// Upstream: CacheOperationDetectorTest.php | renders a concatenated key with its variable parts in braces
#[test]
fn cache_concatenated_keys_show_the_variable_parts() {
    let s = handler("cache::get(&(String::from(\"user:\")+&id.to_string()+\":profile\")).await;");
    let op = &data(&s)["cacheOps"][0];
    assert_eq!(op["key"], "user:{id}:profile");
    assert_eq!(op["keyKind"], "constructed");
}

// Upstream: CacheOperationDetectorTest.php | names a key held in a class constant rather than guessing its value
#[test]
fn cache_associated_constants_are_named_without_inventing_values() {
    let s = run(
        "struct CacheKeys;impl CacheKeys{const USERS:&str=\"users\";}pub async fn handler(){cache::forget(CacheKeys::USERS).await;}",
    );
    let op = &data(&s)["cacheOps"][0];
    assert_eq!(op["key"], "CacheKeys::USERS");
    assert_eq!(op["keyKind"], "constructed");
}

#[test]
fn flow_depth_bound_also_applies_to_expression_callbacks() {
    let mut body = "service.leaf()".to_string();
    for _ in 0..50 {
        body = format!("service.wrap(|| {body})");
    }
    let s = handler(&format!("{body};"));
    let mut cursor = &data(&s)["flowSteps"];
    let mut depth = 0;
    while cursor[0]["body"].as_array().is_some_and(|a| !a.is_empty()) {
        depth += 1;
        cursor = &cursor[0]["body"];
    }
    assert!(depth > 1 && depth <= 32, "{depth} visible callback levels");
}

// Upstream: CacheOperationDetectorTest.php | records a store named through driver() too
// Port: Rust names stores through CacheManager::store; it has no redundant driver alias.
#[test]
fn cache_manager_store_is_named() {
    let s = handler("cache::manager().store(\"array\")?.forget(\"users\").await?;");
    assert_eq!(data(&s)["cacheOps"][0]["store"], "array");
    assert_eq!(data(&s)["cacheOps"][0]["kind"], "invalidate");
}
// Upstream: CacheOperationDetectorTest.php | reads the cache() helper given one key
// Port: Rust's free helper is cache::get; arguments are statically typed rather than overloaded.
#[test]
fn cache_free_read_helper() {
    let s = handler("let theme=cache::get::<String>(\"theme\").await?;");
    let op = &data(&s)["cacheOps"][0];
    assert_eq!(op["kind"], "read");
    assert_eq!(op["method"], "get");
    assert_eq!(op["key"], "theme");
    assert_eq!(op["keyKind"], "literal");
}
// Upstream: CacheOperationDetectorTest.php | treats the cache() helper given an array as a write, keyed by the array keys
// Port: Rust's typed bulk helper is put_many([(key,value),...],ttl).
#[test]
fn cache_bulk_write_keys_and_ttl() {
    let s = handler(
        "cache::put_many([(\"theme\",\"dark\"),(\"locale\",\"en\")],120.seconds()).await?;",
    );
    let op = &data(&s)["cacheOps"][0];
    assert_eq!(op["kind"], "write");
    assert_eq!(op["key"], "theme, locale");
    assert_eq!(op["ttl"], 120);
}
// Upstream: CacheOperationDetectorTest.php | follows an operation called on the bare cache() repository
// Port: CacheManager::default_store exposes the native repository explicitly.
#[test]
fn cache_default_repository_operation() {
    let s = handler(
        "cache::manager().default_store()?.remember(\"users\",60.seconds(),async||1).await?;",
    );
    let op = &data(&s)["cacheOps"][0];
    assert_eq!(op["kind"], "read");
    assert_eq!(op["method"], "remember");
    assert_eq!(op["key"], "users");
}
// Upstream: CacheOperationGraphTest.php | attaches every cache operation an action performs to its node
// Port: PHP cache(key) helper is the Rust free get(key) helper; preserve operation order.
#[test]
fn cache_action_keeps_all_operations_in_source_order() {
    let s = handler(
        "cache::remember(\"summary\",60.seconds(),async||1).await?;cache::get::<String>(\"theme\").await?;if flag {cache::store(\"redis\")?.get::<String>(\"reports\").await?;}",
    );
    let ops = data(&s)["cacheOps"].as_array().unwrap();
    assert_eq!(
        ops.iter()
            .map(|o| o["method"].as_str().unwrap())
            .collect::<Vec<_>>(),
        vec!["remember", "get", "get"]
    );
    assert_eq!(
        ops.iter()
            .map(|o| o["key"].as_str().unwrap())
            .collect::<Vec<_>>(),
        vec!["summary", "theme", "reports"]
    );
    assert_eq!(ops[2]["store"], "redis");
}
// Upstream: CacheOperationGraphTest.php | separates reads, writes, invalidations and locks on one action
#[test]
fn cache_action_retains_distinct_effect_kinds() {
    let s = handler(
        "cache::forget(\"summary\").await?;cache::put(\"one\",1,60.seconds()).await?;cache::put_many([(\"two\",2)],60.seconds()).await?;cache::flush().await?;cache::lock(\"refresh\",10.seconds()).get(async||1).await?;cache::forget(\"summary\").await?;",
    );
    let ops = data(&s)["cacheOps"].as_array().unwrap();
    assert_eq!(
        ops.iter()
            .map(|o| o["kind"].as_str().unwrap())
            .collect::<Vec<_>>(),
        vec!["invalidate", "write", "write", "invalidate", "lock"]
    );
}
