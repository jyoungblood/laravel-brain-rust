use laravel_brain::{graph::Scan, scan};
use serde_json::Value;
use std::fs;
fn analyze(body: &str) -> Scan {
    let root = tempfile::tempdir().unwrap();
    fs::create_dir(root.path().join("src")).unwrap();
    fs::write(root.path().join("Cargo.toml"),"[package]\nname='flow-parity'\nversion='0.1.0'\nedition='2024'\n[dependencies]\nlaravel-rust='=0.2.0'\n").unwrap();
    fs::write(root.path().join("src/lib.rs"),format!(r#"use laravel::model::{{model,HasMany}};
 #[model(table="orders")]pub struct Order{{pub id:i64,#[has_many(foreign_key="order_id")]pub customers:HasMany<Customer>}}
 #[model(table="customers")]pub struct Customer{{pub id:i64,pub order_id:i64,#[has_many(foreign_key="customer_id")]pub addresses:HasMany<Address>}}
 #[model(table="addresses")]pub struct Address{{pub id:i64,pub customer_id:i64}}
 pub async fn handle(orders:Vec<Order>,ids:Vec<i64>){{{body}}}"#)).unwrap();
    scan(root.path()).unwrap()
}
fn steps(s: &Scan) -> &Value {
    &s.graph
        .nodes
        .iter()
        .find(|n| n.id == "fn::crate::handle")
        .unwrap()
        .data["flowSteps"]
}
// Upstream: FlowExtractorTest.php | surfaces an N+1 that was hidden inside a callback
#[test]
fn query_inside_callback_loop_is_flagged() {
    let s = analyze(
        "laravel::db::transaction(async |_| {for id in ids {Order::find(id).await?;} Ok(())}).await?;",
    );
    let inner = &steps(&s)[0]["body"][0];
    assert_eq!(inner["type"], "loop");
    assert!(inner["label"].as_str().unwrap().contains("for"));
    assert_eq!(inner["body"][0]["n1"], true);
}
// Upstream: FlowExtractorTest.php | does not call a callback that merely contains a query an N+1
#[test]
fn callback_alone_is_not_a_loop() {
    let s = analyze("laravel::db::transaction(async |_| {Order::find(1).await?; Ok(())}).await?;");
    assert_ne!(steps(&s)[0]["n1"], true);
    assert_ne!(steps(&s)[0]["body"][0]["n1"], true);
}
// Upstream: FlowExtractorTest.php | flags a relation read off the value a loop is iterating
// Port: Rust relation queries are explicit async method calls; plain field reads do not query.
#[test]
fn relation_query_uses_loop_binding() {
    let s = analyze("for order in orders {order.customers().get().await?;}");
    assert_eq!(steps(&s)[0]["n1"], true);
}
// Upstream: FlowExtractorTest.php | follows the relation chain back to the loop value
// Port: Query each native relation explicitly; loaded relation fields never execute SQL.
#[test]
fn nested_relation_query_keeps_model_receiver() {
    let s = analyze(
        "for order in orders {let customers=order.customers().get().await?;for customer in customers {customer.addresses().get().await?;}}",
    );
    assert_eq!(steps(&s)[0]["n1"], true);
    assert_eq!(steps(&s)[0]["body"][1]["n1"], true);
}
// Upstream: FlowExtractorTest.php | does not call an ordinary collaborator call in a loop a query
#[test]
fn ordinary_loop_collaborator_is_not_query() {
    let s = analyze("for id in ids {release_claim.execute(id);}");
    assert_ne!(steps(&s)[0]["n1"], true);
}
// Upstream: FlowExtractorTest.php | does not flag reading a property of something the loop does not bind
#[test]
fn unrelated_property_is_not_query() {
    let s = analyze("for id in ids {let timeout=config.timeout;}");
    assert_ne!(steps(&s)[0]["n1"], true);
}
// Upstream: FlowExtractorTest.php | still flags an explicit query in a loop, whatever it is called on
#[test]
fn explicit_query_marks_loop_and_statement() {
    let s = analyze("for id in ids {let order=Order::query().find(id).await?;}");
    assert_eq!(steps(&s)[0]["n1"], true);
    assert_eq!(steps(&s)[0]["body"][0]["n1"], true);
}
// Upstream: FlowExtractorTest.php | leaves a relation read alone when the application autoloads relations
// Port: Rust HasMany stores eagerly loaded values; reading its field cannot trigger SQL.
#[test]
fn loaded_relation_field_is_not_query() {
    let s = analyze("for order in orders {let customers=order.customers;}");
    assert_ne!(steps(&s)[0]["n1"], true);
}
// Upstream: FlowExtractorTest.php | still flags an explicit query even when relations are autoloaded
// Port: A loaded Rust relation field does not suppress separately executed model queries.
#[test]
fn loaded_fields_do_not_hide_explicit_queries() {
    let s = analyze(
        "for order in orders {let customers=order.customers;Order::find(order.id).await?;}",
    );
    assert_eq!(steps(&s)[0]["n1"], true);
}
// Upstream: FlowExtractorTest.php | forgets a loop variable once the loop has ended
// Port: A later local with the same name shadows the model; its ordinary method is not SQL.
#[test]
fn loop_binding_does_not_leak() {
    let s = analyze(
        "for order in orders {order.customers().get().await?;}let order=service;for id in ids {order.customers().get();}",
    );
    assert_eq!(steps(&s)[0]["n1"], true);
    assert_ne!(steps(&s)[2]["n1"], true);
}
#[test]
fn raw_query_loop_is_flagged_but_iterator_query_is_not() {
    let s = analyze(
        "for order in Order::query().get().await? {laravel::db::select!(\"SELECT * FROM customers\").await?;}",
    );
    assert_eq!(
        steps(&s)[0]["body"][0]["n1"],
        true,
        "{}",
        serde_json::to_string_pretty(&s.graph.nodes).unwrap()
    );
    let s = analyze("for order in Order::query().get().await? {let id=order.id;}");
    assert_ne!(steps(&s)[0]["n1"], true);
}
