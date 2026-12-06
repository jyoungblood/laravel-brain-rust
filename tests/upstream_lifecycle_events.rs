mod upstream_lifecycle_support;
use laravel_brain::graph::Scan;
use serde_json::json;
use upstream_lifecycle_support::*;
fn events() -> Scan {
    run(r#"use laravel::event::{Event,listener};
#[derive(Event)]pub struct OrderPlaced{pub order:i64,pub channel:String,secret:String}
#[derive(Event)]pub struct OrderShipped{pub order:i64,secret:String}
#[derive(Event)]pub struct OrderIgnored;
pub trait AbstractDomainEvent{}
pub struct Receipt;
#[listener]pub async fn notify(event:Event<OrderPlaced>){OrderShipped{order:event.order,secret:String::new()}.dispatch().await;let receipt=Receipt;}
pub mod handlers{pub async fn store(){super::OrderPlaced{order:1,channel:String::new(),secret:String::new()}.dispatch().await;}}
pub fn routes(route:&mut laravel::routing::Router){route.post("/orders",handlers::store);}
"#)
}
// Upstream: EventAnalyzerTest.php | finds every event class in the configured directories
#[test]
fn event_inventory_includes_undispatched_events() {
    let s = events();
    for n in ["OrderPlaced", "OrderShipped", "OrderIgnored"] {
        assert_eq!(node(&s, &format!("type::crate::{n}")).kind, "event");
    }
}
// Upstream: EventAnalyzerTest.php | skips an abstract base event, which is never dispatched
// Port: Rust's non-instantiable trait is the abstract contract; concrete Event implementations are dispatchable.
#[test]
fn abstract_event_contract_is_not_event_instance() {
    assert_ne!(
        node(&events(), "type::crate::AbstractDomainEvent").kind,
        "event"
    );
}
// Upstream: EventAnalyzerTest.php | reads promoted constructor properties as payload
// Upstream: EventAnalyzerTest.php | leaves out non-public properties, which a consumer cannot read
#[test]
fn event_payload_is_public_fields() {
    let s = events();
    assert_eq!(
        node(&s, "type::crate::OrderPlaced").data["event"]["properties"],
        json!(["order", "channel"])
    );
    assert_eq!(
        node(&s, "type::crate::OrderShipped").data["event"]["properties"],
        json!(["order"])
    );
}
// Upstream: EventAnalyzerTest.php | finds the events a listener dispatches, continuing the chain
// Upstream: EventsTabTest.php | links a listener back to the event it fires, so a chain is visible
#[test]
fn event_chain_dispatches_second_event() {
    let s = events();
    assert!(s.graph.edges.iter().any(|e| e.source == "fn::crate::notify"
        && e.target == "type::crate::OrderShipped"
        && e.kind == "listener-to-event"));
    let tab = &s.tabs["events--choreography"];
    assert!(
        tab.nodes
            .iter()
            .any(|n| n.id == "type::crate::OrderShipped")
    );
    assert!(tab.edges.iter().any(|e| e.kind == "event-to-listener"));
}
// Upstream: EventAnalyzerTest.php | ignores a constructed class that is not a known event
// Upstream: EventsTabTest.php | does not invent a second hop to an event it does not know
#[test]
fn ordinary_construction_is_not_event_dispatch() {
    let s = events();
    assert!(
        !s.graph.edges.iter().any(|e| e.source == "fn::crate::notify"
            && e.target == "type::crate::Receipt"
            && e.kind == "listener-to-event")
    );
    assert_ne!(node(&s, "type::crate::Receipt").kind, "event");
}
// Upstream: EventFactsTest.php | stamps an event node on a graph that is not the events tab
// Upstream: EventFactsTest.php | keeps the data the graph builder already put on the node
// Upstream: ListenerReachesTheRouteTabTest.php | keeps the listener reachable from the tab of the route that dispatches it
#[test]
fn route_tab_keeps_event_metadata_and_listener() {
    let s = events();
    let tab = &s.tabs[&format!("route-{}", laravel_brain::digest("route::POST::/orders"))];
    let n = tab
        .nodes
        .iter()
        .find(|n| n.id == "type::crate::OrderPlaced")
        .unwrap();
    assert_eq!(n.data["event"]["listenerCount"], 1);
    assert_eq!(n.data["file"], "src/lib.rs");
    assert_eq!(n.data["fqcn"], "crate::OrderPlaced");
    assert!(tab.nodes.iter().any(|n| n.id == "fn::crate::notify"));
}
// Upstream: EventFactsTest.php | leaves nodes of every other type alone
#[test]
fn event_facts_do_not_leak_to_other_kinds() {
    let s = events();
    for n in &s.graph.nodes {
        if n.kind != "event" {
            assert!(n.data.get("event").is_none(), "{}", n.id);
        }
    }
}
// Upstream: EventFactsTest.php | treats an event it has never heard of as an orphan rather than failing
// Upstream: EventsTabTest.php | marks an event nothing listens to
#[test]
fn undispatched_unconsumed_event_is_orphan() {
    let s = events();
    assert_eq!(
        node(&s, "type::crate::OrderIgnored").data["event"]["orphan"],
        true
    );
}
// Upstream: EventsTabTest.php | counts the listeners attached to an event
#[test]
fn event_counts_listener() {
    let s = events();
    let e = &node(&s, "type::crate::OrderPlaced").data["event"];
    assert_eq!(e["listenerCount"], 1);
    assert_eq!(e["orphan"], false);
}
// Upstream: EventsTabTest.php | builds no tab when the application has no events
#[test]
fn no_empty_events_tab() {
    assert!(
        !run("pub fn ordinary(){}")
            .tabs
            .contains_key("events--choreography")
    );
}
// Upstream: EventsTabTest.php | keeps an event named only by a listener edge
#[test]
fn events_tab_contains_listener_node() {
    assert!(
        events().tabs["events--choreography"]
            .nodes
            .iter()
            .any(|n| n.id == "fn::crate::notify")
    );
}
// Upstream: ListenerReachesTheRouteTabTest.php | puts the dispatched event on one node, not two
#[test]
fn event_has_one_canonical_identity() {
    let s = events();
    assert_eq!(
        s.graph
            .nodes
            .iter()
            .filter(|n| n.kind == "event" && n.data["fqcn"] == "crate::OrderPlaced")
            .count(),
        1
    );
}
// Upstream: ListenerAnalyzerTest.php | connects a dispatched event to its listener in the graph
#[test]
fn event_listener_edge_is_labeled() {
    let s = events();
    let e = s
        .graph
        .edges
        .iter()
        .find(|e| {
            e.source == "type::crate::OrderPlaced"
                && e.target == "fn::crate::notify"
                && e.kind == "event-to-listener"
        })
        .unwrap();
    assert_eq!(e.label, "handled by");
}
// Upstream: ListenerAnalyzerTest.php | discovers an event → listener edge by convention
// Upstream: ListenerAnalyzerTest.php | discovers an invokable listener
// Upstream: ListenerAnalyzerTest.php | discovers a listener registered via the #[AsEventListener] attribute
// Port: Rust discovers tagged function listeners; a Rust function value is its invokable callback.
#[test]
fn tagged_listener_discovery() {
    let s = events();
    let edges = s
        .graph
        .edges
        .iter()
        .filter(|e| {
            e.source == "type::crate::OrderPlaced"
                && e.target == "fn::crate::notify"
                && e.kind == "event-to-listener"
        })
        .collect::<Vec<_>>();
    assert_eq!(edges.len(), 1);
}
// Upstream: ListenerAnalyzerTest.php | discovers a listener registered via the $listen array
// Upstream: ListenerAnalyzerTest.php | resolves a single (non-array) listener value in $listen
// Upstream: ListenerAnalyzerTest.php | resolves an aliased event import and the [Class, method] tuple form
// Port: Rust's explicit Dispatcher::listen(callback) receives a typed callback rather than PHP's array/string representations.
#[test]
fn explicit_listener_registration_resolves_alias_and_method() {
    let s = run(
        r#"use laravel::event::{Event,Dispatcher};#[derive(Event)]pub struct PaymentCaptured;use PaymentCaptured as Paid;pub struct Shipment;impl Shipment{pub async fn on_captured(_:Event<Paid>){}}fn register(events:&mut Dispatcher){events.listen(Shipment::on_captured);}"#,
    );
    assert!(
        s.graph
            .edges
            .iter()
            .any(|e| e.source == "type::crate::PaymentCaptured"
                && e.target == "fn::crate::Shipment::on_captured"
                && e.kind == "event-to-listener")
    );
    assert_eq!(
        node(&s, "fn::crate::Shipment::on_captured").kind,
        "listener"
    );
}
// Upstream: EventFactsTest.php | counts a listener once when several edges name it
// Upstream: ListenerAnalyzerTest.php | does not duplicate a listener registered by both convention and $listen
#[test]
fn automatic_and_explicit_listener_edges_deduplicate() {
    let s = run(
        r#"use laravel::event::{Event,listener,Dispatcher};#[derive(Event)]pub struct Placed;#[listener]pub async fn notify(_:Event<Placed>){}fn register(events:&mut Dispatcher){events.listen(notify);events.listen(notify);}"#,
    );
    assert_eq!(
        s.graph
            .edges
            .iter()
            .filter(|e| e.source == "type::crate::Placed"
                && e.target == "fn::crate::notify"
                && e.kind == "event-to-listener")
            .count(),
        1
    );
    assert_eq!(
        node(&s, "type::crate::Placed").data["event"]["listenerCount"],
        1
    );
}
// Upstream: ListenerAnalyzerTest.php | does not emit an edge for a listener registered nowhere
#[test]
fn unregistered_listener_looking_function_has_no_subscription() {
    let s = run(
        r#"use laravel::event::Event;#[derive(Event)]pub struct Placed;pub mod listeners{pub async fn unregistered(_:super::Event<super::Placed>) {}}"#,
    );
    assert!(!s.graph.edges.iter().any(|e| e.kind == "event-to-listener"));
}
// Upstream: EventAnalyzerTest.php | names events that only a listener edge knows about
#[test]
fn event_outside_conventional_module_is_linked() {
    let s = run(
        r#"use laravel::event::{Event,listener};pub mod legacy{#[derive(laravel::event::Event)]pub struct Refunded;}#[listener]pub async fn charge(_:Event<legacy::Refunded>){}"#,
    );
    assert!(
        s.graph
            .edges
            .iter()
            .any(|e| e.source == "type::crate::legacy::Refunded"
                && e.target == "fn::crate::charge"
                && e.kind == "event-to-listener")
    );
}
// Upstream: ListenerAnalyzerTest.php | discovers a listener registered via a class-level #[AsEventListener] attribute
// Port: Rust permits #[listener(queued)] on an impl block with the handle callback.
#[test]
fn queued_impl_registers_handle_not_failed_hook() {
    let s = run(
        r#"use laravel::event::{Event,listener};#[derive(Event,laravel::queue::Queueable)]pub struct InvoiceRequested;pub struct ProcessInvoice;#[listener(queued)]impl ProcessInvoice{pub async fn handle(_:Event<InvoiceRequested>){}pub async fn failed(_:Event<InvoiceRequested>,error:&laravel::Error){}}"#,
    );
    let edges = s
        .graph
        .edges
        .iter()
        .filter(|e| e.source == "type::crate::InvoiceRequested" && e.kind == "event-to-listener")
        .collect::<Vec<_>>();
    assert_eq!(edges.len(), 1);
    assert_eq!(edges[0].target, "fn::crate::ProcessInvoice::handle");
}
// Upstream: ListenerAnalyzerTest.php | reads the positional method argument of #[AsEventListener]
// Upstream: ListenerAnalyzerTest.php | resolves the Class@method and string-FQCN-key forms in $listen
// Port: The selected Rust callback is a function path; it does not have PHP's string/Class@method encoding.
#[test]
fn explicit_registration_keeps_selected_callback() {
    let s = run(
        r#"use laravel::event::{Event,Dispatcher};#[derive(Event)]pub struct PodcastArchived;pub struct ArchivePodcast;impl ArchivePodcast{pub async fn archive(_:Event<PodcastArchived>){}pub async fn ignored(_:Event<PodcastArchived>){}}fn register(events:&mut Dispatcher){events.listen(ArchivePodcast::archive);}"#,
    );
    let edges = s
        .graph
        .edges
        .iter()
        .filter(|e| e.source == "type::crate::PodcastArchived" && e.kind == "event-to-listener")
        .collect::<Vec<_>>();
    assert_eq!(edges.len(), 1);
    assert_eq!(edges[0].target, "fn::crate::ArchivePodcast::archive");
}
// Upstream: ListenerAnalyzerTest.php | discovers subscriber handlers from listen() calls and the returned map
// Port: Rust has imperative Dispatcher::listen registrations; its dispatcher has no returned subscriber-map API.
#[test]
fn subscriber_registration_lists_multiple_handlers() {
    let s = run(
        r#"use laravel::event::{Event,Dispatcher};#[derive(Event)]pub struct PasswordReset;#[derive(Event)]pub struct AccountDeleted;pub struct Subscriber;impl Subscriber{pub async fn reset(_:Event<PasswordReset>){}pub async fn deleted(_:Event<AccountDeleted>){}pub fn subscribe(events:&mut Dispatcher){events.listen(Self::reset);events.listen(Self::deleted);}}"#,
    );
    for (event, callback) in [("PasswordReset", "reset"), ("AccountDeleted", "deleted")] {
        assert!(
            s.graph
                .edges
                .iter()
                .any(|e| e.source == format!("type::crate::{event}")
                    && e.target == format!("fn::crate::Subscriber::{callback}")
                    && e.kind == "event-to-listener")
        );
    }
}
