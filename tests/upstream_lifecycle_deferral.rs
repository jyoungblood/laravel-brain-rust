mod upstream_lifecycle_support;
use upstream_lifecycle_support::*;
fn timing(event: &str, listeners: &str) -> serde_json::Value {
    let s = run(&format!(
        "use laravel::event::{{Event,listener}};#[derive(Event,laravel::queue::Queueable)]{event}pub struct Placed;{listeners}"
    ));
    node(&s, "type::crate::Placed").data["event"]["observableBeforeCommit"].clone()
}
// Upstream: QueueDeferralTest.php | reports not observable when the event defers itself, whatever listens to it
// Port: Rust's default event/listener pair defers until commit; #[listener(at_dispatch)] is an explicit override, unlike PHP's forced after-commit event contract.
#[test]
fn deferred_event_and_normal_listener_wait() {
    assert_eq!(
        timing("", "#[listener]pub async fn normal(_:Event<Placed>){}"),
        false
    );
}
// Upstream: QueueDeferralTest.php | reports not observable when nothing listens, because nobody can act early
#[test]
fn immediate_orphan_is_not_observable() {
    assert_eq!(timing("#[event(at_dispatch)]", ""), false);
}
// Upstream: QueueDeferralTest.php | reports not observable when every listener is queued and the queue waits for the commit
#[test]
fn queued_listener_waits_even_when_event_is_immediate() {
    assert_eq!(
        timing(
            "#[event(at_dispatch)]",
            "#[listener(queued)]pub async fn queued(_:Event<Placed>){}"
        ),
        false
    );
}
// Upstream: QueueDeferralTest.php | reports observable when a listener runs synchronously, however the queue is configured
#[test]
fn synchronous_immediate_listener_observes() {
    assert_eq!(
        timing(
            "#[event(at_dispatch)]",
            "#[listener]pub async fn normal(_:Event<Placed>){}"
        ),
        true
    );
    assert_eq!(
        timing(
            "",
            "#[listener(at_dispatch)]pub async fn early(_:Event<Placed>){}"
        ),
        true
    );
}
// Upstream: QueueDeferralTest.php | reports observable when one listener of several is synchronous
#[test]
fn one_early_listener_is_enough() {
    assert_eq!(
        timing(
            "",
            "#[listener(queued)]pub async fn queued(_:Event<Placed>){}#[listener(at_dispatch)]pub async fn early(_:Event<Placed>){}"
        ),
        true
    );
}
// Upstream: QueueDeferralTest.php | reads ShouldQueue through inheritance
// Port: Rust expresses the queued contract directly on #[listener(queued)] functions/impls, with no class inheritance.
#[test]
fn queued_contract_distinguishes_function_and_impl() {
    let s = run(
        "use laravel::event::{Event,listener};#[derive(Event,laravel::queue::Queueable)]pub struct Placed;#[listener]pub async fn normal(_:Event<Placed>){}pub struct Queue;#[listener(queued)]impl Queue{pub async fn handle(_:Event<Placed>){}}",
    );
    assert_eq!(
        node(&s, "fn::crate::normal").data["listener"]["queued"],
        false
    );
    assert_eq!(
        node(&s, "fn::crate::Queue::handle").data["listener"]["queued"],
        true
    );
}
