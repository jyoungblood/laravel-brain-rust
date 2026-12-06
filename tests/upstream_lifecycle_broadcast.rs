mod upstream_lifecycle_support;
use laravel_brain::graph::Scan;
use upstream_lifecycle_support::*;
fn broadcasts() -> Scan {
    run(
        r#"use laravel::event::Event;use laravel::broadcast::{Broadcast,Channel,Channels};
#[derive(Event)]#[event(broadcast(private="orders.{id}",name="order.shipped"))]pub struct OrderShipped{pub id:u64}
#[derive(Event)]#[event(broadcast(presence="presence-room.{room_id}"))]pub struct RoomJoined{pub room_id:u64}
#[derive(Event)]#[event(broadcast(private="orders.summary"))]pub struct OrderPinned;
#[derive(Event)]#[event(broadcast(private="{team}.updates"))]pub struct TeamFeedUpdated{pub team:String}
#[derive(Event)]#[event(broadcast(private="{scope}.{reference}"))]pub struct WhollyComputedChannel{pub scope:String,pub reference:String}
#[derive(Event)]pub struct PlainEvent;
fn channels(channels:&mut Channels){channels.private("orders.{order_id}",auth);channels.presence("presence-room.{room_id}",presence);channels.private("orders.updates",auth);channels.private("{tenant}.{stream}",auth);}
pub async fn auth()->bool{true}pub async fn presence()->Option<laravel::broadcast::Member>{None}
"#,
    )
}
fn payload<'a>(s: &'a Scan, name: &str) -> &'a serde_json::Value {
    &node(s, &format!("type::crate::{name}")).data["broadcast"]
}
fn targets(s: &Scan, name: &str) -> Vec<String> {
    s.graph
        .edges
        .iter()
        .filter(|e| e.source == format!("type::crate::{name}") && e.kind == "event-to-channel")
        .map(|e| e.target.clone())
        .collect()
}
// Upstream: BroadcastAnalyzerTest.php | reads only the events that advertise themselves as broadcasting
#[test]
fn plain_events_have_no_broadcast_metadata() {
    let s = broadcasts();
    assert!(payload(&s, "OrderShipped").is_object());
    assert!(!payload(&s, "PlainEvent").is_object());
}
// Upstream: BroadcastAnalyzerTest.php | renders a channel built from a property with the property in its place
// Upstream: BroadcastAnalyzerTest.php | renders an interpolated channel the same as a concatenated one
// Port: Rust's broadcast derive accepts field interpolation in literal channel patterns.
#[test]
fn channel_patterns_preserve_field_placeholders() {
    let s = broadcasts();
    let order = &payload(&s, "OrderShipped")["channels"][0];
    assert_eq!(order["name"], "orders.{id}");
    assert_eq!(order["kind"], "private");
    assert_eq!(order["computed"], false);
    let room = &payload(&s, "RoomJoined")["channels"][0];
    assert_eq!(room["name"], "presence-room.{room_id}");
    assert_eq!(room["kind"], "presence");
}
// Upstream: BroadcastAnalyzerTest.php | reads the name subscribers actually listen for
#[test]
fn explicit_broadcast_name() {
    let s = broadcasts();
    assert_eq!(payload(&s, "OrderShipped")["alias"], "order.shipped");
    assert!(payload(&s, "RoomJoined")["alias"].is_null());
}
// Upstream: BroadcastEdgesTest.php | joins an event to the channel route that authorises it, across two spellings
#[test]
fn channel_placeholder_names_match_authorization_pattern() {
    assert_eq!(
        targets(&broadcasts(), "OrderShipped"),
        vec!["channel::orders.{order_id}"]
    );
}
// Upstream: BroadcastEdgesTest.php | joins a presence channel and a plain one the same way
// Port: Rust public broadcasts have no authorization route; the applicable presence/private route joins share pattern matching.
#[test]
fn presence_channel_matches_authorization_pattern() {
    assert_eq!(
        targets(&broadcasts(), "RoomJoined"),
        vec!["channel::presence-room.{room_id}"]
    );
}
// Upstream: BroadcastEdgesTest.php | does not let a placeholder match a literal segment
#[test]
fn literal_event_segment_does_not_match_route_placeholder() {
    assert!(targets(&broadcasts(), "OrderPinned").is_empty());
}
// Upstream: BroadcastEdgesTest.php | does not let a placeholder on the event side swallow a declared literal
#[test]
fn event_placeholder_does_not_match_literal_route_segment() {
    assert!(targets(&broadcasts(), "TeamFeedUpdated").is_empty());
}
// Upstream: BroadcastEdgesTest.php | refuses a computed name even when its shape would fit a declared channel
#[test]
fn entirely_computed_pattern_is_not_a_proven_channel() {
    let s = broadcasts();
    assert!(targets(&s, "WhollyComputedChannel").is_empty());
    let c = &payload(&s, "WhollyComputedChannel")["channels"][0];
    assert_eq!(c["computed"], true);
    assert_eq!(c["declared"], false);
}
// Upstream: BroadcastChannelTabTest.php | shows the events that broadcast onto a channel in that channel’s tab
#[test]
fn channel_tab_contains_incoming_event() {
    let s = broadcasts();
    let tab = &s.tabs[&format!(
        "channel-{}",
        laravel_brain::digest("channel::orders.{order_id}")
    )];
    assert!(
        tab.nodes
            .iter()
            .any(|n| n.id == "type::crate::OrderShipped")
    );
}
// Upstream: BroadcastChannelTabTest.php | does not drag the broadcasting event’s own subtree into the channel tab
#[test]
fn channel_tab_does_not_follow_event_listeners() {
    let root = project(
        r#"use laravel::event::{Event,listener};use laravel::broadcast::Channels;#[derive(Event)]#[event(broadcast(private="announcements"))]pub struct Announced;#[listener]pub async fn consume(_:Event<Announced>){work();}fn work(){}fn channels(channels:&mut Channels){channels.private("announcements",auth);}pub async fn auth()->bool{true}"#,
    );
    let s = laravel_brain::scan(root.path()).unwrap();
    let tab = &s.tabs[&format!(
        "channel-{}",
        laravel_brain::digest("channel::announcements")
    )];
    assert!(tab.nodes.iter().any(|n| n.id == "type::crate::Announced"));
    assert!(
        !tab.nodes
            .iter()
            .any(|n| n.id == "fn::crate::consume" || n.id == "fn::crate::work")
    );
}
fn manual() -> Scan {
    run(
        r#"use laravel::event::Event;use laravel::broadcast::{Broadcast,Channel,Channels};#[derive(Event)]#[event(broadcast)]pub struct Computed{pub tenant:String}impl Broadcast for Computed{fn broadcast_on(&self)->laravel::Result<Vec<Channel>>{Ok(vec![Channel::private(self.channel_name())?])}}impl Computed{fn channel_name(&self)->String{format!("{}",self.tenant)}}#[derive(Event)]#[event(broadcast(immediately))]pub struct Custom{pub id:u64}impl Broadcast for Custom{fn broadcast_on(&self)->laravel::Result<Vec<Channel>>{Ok(vec![Channel::presence(format!("room.{}",self.id))?])}fn broadcast_as(&self)->&str{"room.changed"}fn broadcast_with(&self)->laravel::Result<serde_json::Value>{Ok(serde_json::json!({"id":self.id}))}fn broadcast_when(&self)->bool{self.id>0}}fn channels(c:&mut Channels){c.presence("room.{room_id}",auth);}async fn auth()->Option<laravel::broadcast::Member>{None}"#,
    )
}
// Upstream: BroadcastAnalyzerTest.php | reports a channel it cannot read as computed instead of guessing one
// Upstream: BroadcastEdgesTest.php | draws no edge for a channel whose name is only known at runtime
#[test]
fn dynamic_channel_is_explicit_and_unwired() {
    let s = manual();
    let c = &payload(&s, "Computed")["channels"][0];
    assert_eq!(c["computed"], true);
    assert_eq!(c["kind"], "private");
    assert_eq!(c["declared"], false);
    assert!(targets(&s, "Computed").is_empty());
}
// Upstream: BroadcastAnalyzerTest.php | tells a queued broadcast from one sent there and then
#[test]
fn immediate_broadcast_differs_from_queued_default() {
    assert_eq!(payload(&manual(), "Custom")["queued"], false);
    assert_eq!(payload(&broadcasts(), "OrderShipped")["queued"], true);
}
// Upstream: BroadcastAnalyzerTest.php | reports the promises an event makes about its payload and its queue
// Upstream: BroadcastEdgesTest.php | carries what the event promises onto the node
// Port: Rust queue placement is global/per-dispatch, not a per-event property; custom payload, conditional delivery and immediate delivery are per-event trait/macro contracts.
#[test]
fn manual_broadcast_facts_and_pattern() {
    let s = manual();
    let p = payload(&s, "Custom");
    assert_eq!(p["alias"], "room.changed");
    assert_eq!(p["customPayload"], true);
    assert_eq!(p["conditional"], true);
    assert_eq!(p["channels"][0]["name"], "room.{id}");
    assert_eq!(p["channels"][0]["declared"], true);
    assert_eq!(p["channels"][0]["kind"], "presence");
    assert_eq!(targets(&s, "Custom"), vec!["channel::room.{room_id}"]);
}
fn registered(configured: Option<&str>) -> Scan {
    let root = project(
        r#"use laravel::broadcast::Channels;pub mod tenant{pub struct TenantChannel;impl TenantChannel{pub fn private(&mut self,name:&str,handler:fn()) {}}}fn channels(channels:&mut Channels,tenant:&mut crate::tenant::TenantChannel){channels.private("orders.{order_id}",auth);tenant.private("tenant.orders.{order_id}",callback);}pub async fn auth()->bool{true}fn callback(){}"#,
    );
    if let Some(registrar) = configured {
        config(
            root.path(),
            &format!("\n[package.metadata.laravel-brain.channels]\nregistrars=[{registrar:?}]\n"),
        );
    }
    laravel_brain::scan(root.path()).unwrap()
}
// Upstream: ChannelAnalyzerTest.php | finds channels registered through the Broadcast facade
// Port: Rust registers channel authorization through a typed Channels receiver.
#[test]
fn native_channel_registration() {
    let s = registered(None);
    assert!(
        s.graph
            .nodes
            .iter()
            .any(|n| n.id == "channel::orders.{order_id}")
    );
}
// Upstream: ChannelAnalyzerTest.php | ignores a wrapper class that was not configured as a registrar
#[test]
fn unconfigured_channel_wrapper_is_not_assumed() {
    let s = registered(None);
    assert!(
        !s.graph
            .nodes
            .iter()
            .any(|n| n.id == "channel::tenant.orders.{order_id}")
    );
}
// Upstream: ChannelAnalyzerTest.php | finds channels registered through a configured registrar
// Upstream: ChannelAnalyzerTest.php | accepts a registrar written as a fully qualified class name
// Upstream: ChannelAnalyzerTest.php | keeps recognising the Broadcast facade when registrars are configured
#[test]
fn configured_registrar_short_and_qualified_names() {
    for name in ["TenantChannel", "crate::tenant::TenantChannel"] {
        let s = registered(Some(name));
        for id in [
            "channel::orders.{order_id}",
            "channel::tenant.orders.{order_id}",
        ] {
            assert!(s.graph.nodes.iter().any(|n| n.id == id), "{name}: {id}");
        }
    }
}
