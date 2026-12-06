mod upstream_lifecycle_support;
use laravel_brain::graph::Scan;
use upstream_lifecycle_support::*;
fn observers() -> Scan {
    run(
        r#"use laravel::event::{Event,listener,Dispatcher};use laravel::model::{model,Created,Updated};
#[model(table="orders")]pub struct Order{pub id:i64}#[model(table="products")]pub struct Product{pub id:i64}#[model(table="tags")]pub struct Tag{pub id:i64}
#[listener]pub async fn order_observer(_:Event<Created<Order>>){}
#[listener]pub async fn product_observer(_:Event<Created<Product>>){}
#[listener]pub async fn product_audit(_:Event<Updated<Product>>){}
use Created as WasCreated;use Tag as Tagged;pub async fn tag_observer(_:Event<WasCreated<Tagged>>){}
fn register(events:&mut Dispatcher){events.listen(tag_observer);events.listen(product_observer);}
"#,
    )
}
fn observers_for(s: &Scan, model: &str) -> Vec<String> {
    s.graph
        .edges
        .iter()
        .filter(|e| e.source == format!("model::crate::{model}") && e.kind == "model-to-observer")
        .map(|e| e.target.clone())
        .collect()
}
// Upstream: ObserverAnalyzerTest.php | discovers an observer registered via a single #[ObservedBy] attribute
// Port: Laravel Rust observes model events through tagged typed listeners.
#[test]
fn single_model_observer() {
    assert_eq!(
        observers_for(&observers(), "Order"),
        vec!["fn::crate::order_observer"]
    );
}
// Upstream: ObserverAnalyzerTest.php | discovers every observer in an #[ObservedBy([...])] array attribute
#[test]
fn every_observer_of_model_is_present() {
    let s = observers();
    let observers = observers_for(&s, "Product");
    assert_eq!(observers.len(), 2);
    assert!(observers.contains(&"fn::crate::product_observer".into()));
    assert!(observers.contains(&"fn::crate::product_audit".into()));
}
// Upstream: ObserverAnalyzerTest.php | discovers an observer registered via Model::observe() in a provider
// Upstream: ObserverAnalyzerTest.php | discovers an observer from the array form of Model::observe()
// Port: Explicit Rust Dispatcher::listen callbacks replace Model::observe registration forms.
#[test]
fn explicit_model_event_observer() {
    assert_eq!(
        observers_for(&observers(), "Tag"),
        vec!["fn::crate::tag_observer"]
    );
}
// Upstream: ObserverAnalyzerTest.php | de-duplicates an observer registered by both #[ObservedBy] and observe()
#[test]
fn discovered_and_explicit_observer_deduplicates() {
    assert_eq!(
        observers_for(&observers(), "Product")
            .iter()
            .filter(|s| *s == "fn::crate::product_observer")
            .count(),
        1
    );
}
// Upstream: ObserverAnalyzerTest.php | does not invent observers for a model that registers none
#[test]
fn observer_does_not_leak_between_models() {
    let s = observers();
    assert_eq!(
        observers_for(&s, "Order"),
        vec!["fn::crate::order_observer"]
    );
    assert!(observers_for(&s, "NonExistent").is_empty());
}
// Upstream: ObserverAnalyzerTest.php | resolves an aliased #[ObservedBy] import to the real observer FQCN
// Upstream: ObserverAnalyzerTest.php | resolves a string-literal observer reference in observe()
// Port: Rust uses resolved function/type paths rather than runtime string callback names.
#[test]
fn aliased_model_event_resolves() {
    let s = observers();
    assert_eq!(observers_for(&s, "Tag"), vec!["fn::crate::tag_observer"]);
}
// Upstream: ObserverAnalyzerTest.php | wires a model → observer edge into the graph
// Upstream: ObserverAnalyzerTest.php | hangs the observer edge off the same model node as the fired-event edge
#[test]
fn canonical_model_connects_event_and_observer() {
    let s = observers();
    assert_eq!(
        s.graph
            .nodes
            .iter()
            .filter(|n| n.id == "model::crate::Order")
            .count(),
        1
    );
    assert!(
        s.graph
            .edges
            .iter()
            .any(|e| e.source == "model::crate::Order"
                && e.target == "fn::crate::order_observer"
                && e.kind == "model-to-observer"
                && e.label == "observed by")
    );
    assert!(
        s.graph
            .edges
            .iter()
            .any(|e| e.source == "model::crate::Order"
                && e.target == "type::laravel::model::Created<crate::Order>"
                && e.kind == "model-to-event")
    );
}
// Upstream: ObserverAnalyzerTest.php | discovers a self/static::observe() call inside the model itself
#[test]
fn model_registers_own_event_callback_by_self() {
    let s = run(
        r#"use laravel::model::{model,Created};use laravel::event::{Event,Dispatcher};#[model(table="invoices")]pub struct Invoice{pub id:i64}impl Invoice{pub async fn observed(_:Event<Created<Self>>){}pub fn register(events:&mut Dispatcher){events.listen(Self::observed);}}"#,
    );
    assert_eq!(
        observers_for(&s, "Invoice"),
        vec!["fn::crate::Invoice::observed"]
    );
}
