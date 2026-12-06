use laravel_brain::{graph::Scan, scan};
use serde_json::Value;
use std::fs;
fn root() -> tempfile::TempDir {
    let p = tempfile::tempdir().unwrap();
    fs::create_dir(p.path().join("src")).unwrap();
    fs::write(p.path().join("Cargo.toml"),"[package]\nname='container-parity'\nversion='0.1.0'\nedition='2024'\n[dependencies]\nlaravel-rust='=0.2.0'\n").unwrap();
    p
}
fn provider(body: &str) -> String {
    format!(
        "use laravel::container::Registrar;use laravel::foundation::ServiceProvider;use std::sync::Arc;pub trait Clock:Send+Sync{{}}pub struct SystemClock;impl Clock for SystemClock{{}}pub struct AppServiceProvider;impl ServiceProvider for AppServiceProvider{{fn register(&self,app:&mut Registrar){{{body}}}}}"
    )
}
fn analyze(body: &str) -> Scan {
    let p = root();
    fs::write(p.path().join("src/lib.rs"), provider(body)).unwrap();
    scan(p.path()).unwrap()
}
fn bindings<'a>(s: &'a Scan, symbol: &str) -> Vec<&'a Value> {
    s.graph
        .nodes
        .iter()
        .find(|n| n.id == format!("type::{symbol}"))
        .unwrap()
        .data["bindings"]
        .as_array()
        .into_iter()
        .flatten()
        .collect()
}
fn singleton(s: &Scan, owner: &str, prefix: &str) {
    let bs = bindings(s, owner);
    assert_eq!(bs.len(), 1);
    assert_eq!(bs[0]["abstract"], format!("{prefix}::Clock"));
    assert_eq!(bs[0]["concrete"], format!("{prefix}::SystemClock"));
    assert_eq!(bs[0]["lifetime"], "singleton");
    assert_eq!(bs[0]["provider"], owner);
}
const BIND: &str =
    "app.singleton_as::<dyn Clock,_,_>(|_|async{Ok(Arc::new(SystemClock) as Arc<dyn Clock>)});";
// Upstream: ContainerBindingAnalyzerTest.php | extracts singleton bindings from fixture AppServiceProvider
#[test]
fn provider_singleton_identifies_contract_implementation_owner() {
    let s = analyze(BIND);
    singleton(&s, "crate::AppServiceProvider", "crate");
}
// Upstream: ContainerBindingAnalyzerTest.php | extracts bindings from a provider that opens with declare(strict_types=1)
// Port: Rust crate-level lint attributes occupy the source preamble; all Rust declarations are typed.
#[test]
fn crate_attributes_do_not_hide_provider_bindings() {
    let p = root();
    fs::write(
        p.path().join("src/lib.rs"),
        format!("#![allow(dead_code)]\n{}", provider(BIND)),
    )
    .unwrap();
    singleton(
        &scan(p.path()).unwrap(),
        "crate::AppServiceProvider",
        "crate",
    );
}
// Upstream: ContainerBindingAnalyzerTest.php | finds nothing in a packaged application while the default app/Providers path is used
// Port: Rust scans the Cargo module graph; an unlinked package directory is not an application module.
#[test]
fn unlinked_provider_is_not_discovered() {
    let p = root();
    fs::write(p.path().join("src/lib.rs"), "").unwrap();
    fs::create_dir_all(p.path().join("packages/billing/src/providers")).unwrap();
    fs::write(
        p.path().join("packages/billing/src/providers/mod.rs"),
        provider(BIND),
    )
    .unwrap();
    let s = scan(p.path()).unwrap();
    assert!(
        s.graph
            .nodes
            .iter()
            .all(|n| n.data.get("bindings").is_none())
    );
}
// Upstream: ContainerBindingAnalyzerTest.php | reads bindings from providers that live in packages
// Upstream: ServiceProviderAnalyzerTest.php | reads providers that live in packages
// Port: #[path] is Rust's explicit source-root mapping; provider trait hooks are eager in Laravel Rust0.2.
#[test]
fn linked_package_provider_is_discovered() {
    let p = root();
    fs::write(
        p.path().join("src/lib.rs"),
        "#[path=\"../packages/billing/src/providers/mod.rs\"]pub mod packaged;",
    )
    .unwrap();
    fs::create_dir_all(p.path().join("packages/billing/src/providers")).unwrap();
    fs::write(
        p.path().join("packages/billing/src/providers/mod.rs"),
        provider(BIND),
    )
    .unwrap();
    let s = scan(p.path()).unwrap();
    singleton(&s, "crate::packaged::AppServiceProvider", "crate::packaged");
    let n = s
        .graph
        .nodes
        .iter()
        .find(|n| n.id == "type::crate::packaged::AppServiceProvider")
        .unwrap();
    assert_eq!(n.kind, "service_provider");
    assert_eq!(n.data["provider"]["deferred"], false);
}
// Upstream: ContainerBindingAnalyzerTest.php | reaches a provider nested more than one directory deep
#[test]
fn deeply_nested_provider_is_discovered() {
    let p = root();
    fs::write(p.path().join("src/lib.rs"), "pub mod package;").unwrap();
    fs::create_dir_all(p.path().join("src/package/providers/nested/deeper")).unwrap();
    for (path, text) in [
        ("src/package/mod.rs", "pub mod providers;"),
        ("src/package/providers/mod.rs", "pub mod nested;"),
        ("src/package/providers/nested/mod.rs", "pub mod deeper;"),
    ] {
        fs::write(p.path().join(path), text).unwrap();
    }
    fs::write(
        p.path().join("src/package/providers/nested/deeper/mod.rs"),
        provider(
            "app.bind_as::<dyn Clock,_,_>(|_|async{Ok(Arc::new(SystemClock) as Arc<dyn Clock>)});",
        ),
    )
    .unwrap();
    let s = scan(p.path()).unwrap();
    let bs = bindings(
        &s,
        "crate::package::providers::nested::deeper::AppServiceProvider",
    );
    assert_eq!(bs.len(), 1);
    assert_eq!(
        bs[0]["abstract"],
        "crate::package::providers::nested::deeper::Clock"
    );
    assert_eq!(
        bs[0]["concrete"],
        "crate::package::providers::nested::deeper::SystemClock"
    );
    assert_eq!(bs[0]["method"], "bind_as");
}
// Upstream: ContainerBindingAnalyzerTest.php | still reads app/Providers when it is among the configured paths
// Port: A normal module and an explicit #[path] module coexist in Cargo's source graph.
#[test]
fn linked_package_does_not_hide_normal_provider() {
    let p = root();
    fs::write(
        p.path().join("src/lib.rs"),
        "pub mod providers;#[path=\"../packages/other.rs\"]pub mod other;",
    )
    .unwrap();
    fs::create_dir(p.path().join("packages")).unwrap();
    fs::write(p.path().join("packages/other.rs"), "").unwrap();
    fs::write(p.path().join("src/providers.rs"), provider(BIND)).unwrap();
    singleton(
        &scan(p.path()).unwrap(),
        "crate::providers::AppServiceProvider",
        "crate::providers",
    );
}
// Upstream: ContainerBindingAnalyzerTest.php | records a single-argument self-binding with the abstract as its own concrete
// Upstream: ServiceProviderAnalyzerTest.php | counts the single-argument singleton form as a registration
// Upstream: ServiceProviderAnalyzerTest.php | reads the $singletons property array as registrations
// Port: Rust singleton(factory) in the provider register hook replaces the PHP $singletons property; provider.bindingKeys must contain exactly the inferred concrete type. Rust has transient bind, not PHP scoped lifetime.
#[test]
fn inferred_self_binding_keeps_concrete_identity() {
    let s = analyze("app.singleton(|_|async{Ok(SystemClock)});");
    let bs = bindings(&s, "crate::AppServiceProvider");
    assert_eq!(bs.len(), 1);
    assert_eq!(bs[0]["abstract"], "crate::SystemClock");
    assert_eq!(bs[0]["concrete"], "crate::SystemClock");
    assert_eq!(bs[0]["lifetime"], "singleton");
    let n = s
        .graph
        .nodes
        .iter()
        .find(|n| n.id == "type::crate::AppServiceProvider")
        .unwrap();
    assert_eq!(
        n.data["provider"]["bindingKeys"],
        serde_json::json!(["crate::SystemClock"])
    );
}
// Upstream: ContainerBindingAnalyzerTest.php | ignores bind-like calls whose receiver is not the container
#[test]
fn unrelated_receiver_never_registers_container_types() {
    let s = analyze(
        "let collection=Something;collection.singleton(|_|async{Ok(SystemClock)});collection.bind_as::<dyn Clock,_,_>(|_|async{Ok(Arc::new(SystemClock))});",
    );
    assert!(bindings(&s, "crate::AppServiceProvider").is_empty());
}
// Upstream: ContainerBindingAnalyzerTest.php | survives a first-class callable spelled like a registration
// Port: A Rust function-item reference is not an invocation; actual registration beside it still appears.
#[test]
fn function_item_reference_is_not_a_registration() {
    let s = analyze(&format!(
        "let register=Registrar::singleton::<SystemClock,Factory,FutureType>;{BIND}"
    ));
    singleton(&s, "crate::AppServiceProvider", "crate");
}
#[test]
fn conditional_factory_does_not_claim_one_concrete() {
    let s = analyze(
        "app.singleton_as::<dyn Clock,_,_>(|_|async{if flag {Ok(Arc::new(SystemClock))}else{other()}});",
    );
    let bs = bindings(&s, "crate::AppServiceProvider");
    assert_eq!(bs[0]["abstract"], "crate::Clock");
    assert!(bs[0]["concrete"].is_null());
    assert!(
        s.diagnostics
            .iter()
            .any(|d| d["code"] == "dynamic_container_binding")
    );
}
