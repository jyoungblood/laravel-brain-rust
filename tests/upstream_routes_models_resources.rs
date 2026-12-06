use laravel_brain::{graph::Scan, scan};
use std::fs;
fn run(body: &str) -> Scan {
    let p = tempfile::tempdir().unwrap();
    fs::create_dir(p.path().join("src")).unwrap();
    fs::write(p.path().join("Cargo.toml"),"[package]\nname='resource-parity'\nversion='0.1.0'\nedition='2024'\n[dependencies]\nlaravel-rust='=0.2.0'\nserde='1'\nserde_json='1'\n").unwrap();
    fs::write(
        p.path().join("src/lib.rs"),
        format!("use laravel::http::Json;use serde::Serialize;{body}"),
    )
    .unwrap();
    scan(p.path()).unwrap()
}
// Upstream: ResourceEdgeTest.php | emits a resource edge for new Resource()
// Upstream: ResourceEdgeTest.php | wires action → resource and resource → resource edges into the graph
// Upstream: ResourceEdgeTest.php | descends into a resource to link its nested resource composition
// Port: Json<T> and Serialize structs are native response resources; nested payload structs replace JsonResource composition.
#[test]
fn json_response_and_nested_serializable_payloads_are_resource_nodes() {
    let s = run(
        r#"#[derive(Serialize)]struct UserResource{id:i64,orders:Vec<OrderResource>}#[derive(Serialize)]struct OrderResource{total:i64}async fn handler()->Json<UserResource>{Json(UserResource{id:1,orders:vec![]})}"#,
    );
    assert!(
        s.graph
            .nodes
            .iter()
            .any(|n| n.id == "type::crate::UserResource" && n.kind == "resource")
    );
    assert!(
        s.graph
            .nodes
            .iter()
            .any(|n| n.id == "type::crate::OrderResource" && n.kind == "resource")
    );
    assert!(
        s.graph
            .edges
            .iter()
            .any(|e| e.source == "fn::crate::handler"
                && e.target == "type::crate::UserResource"
                && e.kind == "action-to-resource"
                && e.label == "transforms")
    );
    assert!(
        s.graph
            .edges
            .iter()
            .any(|e| e.source == "type::crate::UserResource"
                && e.target == "type::crate::OrderResource"
                && e.kind == "resource-to-resource")
    );
}
// Upstream: ResourceEdgeTest.php | emits a resource edge for Resource::make()
// Upstream: ResourceEdgeTest.php | emits a resource edge for Resource::collection()
// Port: Native Json<Response> / Json<Vec<Response>> identify serializer boundaries, including values obtained through associated constructors.
#[test]
fn constructed_and_collection_resources_are_traced() {
    let s = run(
        r#"#[derive(Serialize)]struct Resource{id:i64}impl Resource{fn make()->Self{Self{id:1}}}async fn one()->Json<Resource>{Json(Resource::make())}async fn collection()->Json<Vec<Resource>>{Json(vec![Resource::make()])}"#,
    );
    for caller in ["one", "collection"] {
        assert!(
            s.graph
                .edges
                .iter()
                .any(|e| e.source == format!("fn::crate::{caller}")
                    && e.target == "type::crate::Resource"
                    && e.kind == "action-to-resource")
        );
    }
}
// Upstream: ResourcePayloadKeysTest.php | reads the keys a resource writes, in the order it writes them
// Upstream: ResourcePayloadKeysTest.php | keeps what fills each key
// Upstream: ResourcePayloadKeysTest.php | marks a spread rather than pretending the rows above are the whole payload
// Upstream: ResourcePayloadKeysTest.php | puts the payload on the resource node the graph builds
// Port: Serde struct field order, rename, conditional omission and flatten are the native payload description.
#[test]
fn payload_keys_preserve_order_renames_values_conditions_and_flatten() {
    let s = run(
        r#"#[derive(Serialize)]struct Article{ id:i64,#[serde(rename="display_title")] title:String,#[serde(skip_serializing_if="Option::is_none")] reviewer_notes:Option<String>,#[serde(skip_serializing)] secret:String,#[serde(flatten)] meta:Meta }#[derive(Serialize)]struct Meta{version:i64}async fn show()->Json<Article>{todo!()}"#,
    );
    let n = s
        .graph
        .nodes
        .iter()
        .find(|n| n.id == "type::crate::Article")
        .unwrap();
    let rows = n.data["payloadKeys"].as_array().unwrap();
    assert_eq!(
        rows.iter()
            .map(|r| r["key"].as_str().unwrap())
            .collect::<Vec<_>>(),
        ["id", "display_title", "reviewer_notes", "..."]
    );
    assert_eq!(rows[0]["value"], "self.id");
    assert_eq!(rows[1]["value"], "self.title");
    assert_eq!(rows[2]["conditional"], "Option::is_none");
    assert_eq!(rows[3]["value"], "self.meta");
}
// Upstream: ResourceEdgeTest.php | does not emit a self-loop edge for a recursively composed resource
// Upstream: ResourceEdgeTest.php | does not resolve a new self()/static() to a phantom resource
#[test]
fn recursive_resource_has_no_self_or_phantom_resource_edge() {
    let s = run(
        r#"#[derive(Serialize)]struct Tree{children:Vec<Tree>}async fn tree()->Json<Tree>{Json(Tree{children:vec![]})}"#,
    );
    assert!(
        !s.graph
            .edges
            .iter()
            .any(|e| e.kind == "resource-to-resource" && e.source == e.target)
    );
    assert!(
        !s.graph
            .nodes
            .iter()
            .any(|n| n.id.ends_with("::Self") || n.id.ends_with("::static"))
    );
}
// Upstream: ResourceEdgeTest.php | does not emit an edge for the framework JsonResource base class
// Port: Json itself is a framework wrapper, not an application resource; primitives do not invent resource nodes.
#[test]
fn primitive_json_does_not_invent_framework_resource_nodes() {
    let s = run("async fn count()->Json<i64>{Json(1)}");
    assert!(!s.graph.nodes.iter().any(|n| n.kind == "resource"));
    assert!(!s.graph.edges.iter().any(|e| e.kind == "action-to-resource"));
}
// Upstream: ResourcePayloadKeysTest.php | says nothing about a payload the parent builds
// Upstream: ResourcePayloadKeysTest.php | says nothing about a payload built up over several statements
// Port: Native custom Serialize implementations build payloads imperatively; source analysis must not label private struct fields as serialized keys.
#[test]
fn custom_serialization_does_not_claim_private_fields_are_payload() {
    let s = run(
        r#"struct Resource{secret:String}impl serde::Serialize for Resource{fn serialize<S>(&self,s:S)->Result<S::Ok,S::Error>where S:serde::Serializer {s.serialize_str("public")}}async fn handler()->Json<Resource>{todo!()}"#,
    );
    let n = s
        .graph
        .nodes
        .iter()
        .find(|n| n.id == "type::crate::Resource")
        .unwrap();
    assert_eq!(n.kind, "resource");
    assert_eq!(n.data["payloadKeys"], serde_json::json!([]));
}
#[test]
fn container_serde_rename_and_transparent_follow_actual_payload_shape() {
    let s = run(
        r#"#[derive(Serialize)]#[serde(rename_all="camelCase")]struct Resource{first_name:String,http_status:i64}async fn handler()->Json<Resource>{todo!()}"#,
    );
    let n = s
        .graph
        .nodes
        .iter()
        .find(|n| n.id == "type::crate::Resource")
        .unwrap();
    assert_eq!(n.data["payloadKeys"][0]["key"], "firstName");
    assert_eq!(n.data["payloadKeys"][1]["key"], "httpStatus");
}
// Upstream: ResourceEdgeTest.php | still traces the model queried alongside the resource
#[test]
fn resource_output_does_not_hide_its_model_query() {
    let s = run(
        "use laravel::model::model;#[model]struct User{pub id:i64}#[derive(Serialize)]struct UserResource{id:i64}async fn handler()->Json<UserResource>{let users=User::query().get().await?;Json(UserResource{id:1})}",
    );
    assert!(
        s.graph
            .edges
            .iter()
            .any(|e| e.source == "fn::crate::handler" && e.target == "model::crate::User")
    );
    assert!(
        s.graph
            .edges
            .iter()
            .any(|e| e.source == "fn::crate::handler" && e.kind == "action-to-resource")
    );
}
// Upstream: ResourcePayloadKeysTest.php | prints a key that is not a literal as the expression it is
// Port: serde_json::json! expression keys are preserved alongside literal keys instead of omitted.
#[test]
fn dynamic_json_payload_keys_remain_visible_as_expressions() {
    let s = run(
        r#"struct Article;impl Article{const FIELD_SLUG:&'static str="slug";}async fn handler()->Json<serde_json::Value>{Json(serde_json::json!({"id":7,(Article::FIELD_SLUG):"hello"}))}"#,
    );
    let n = s.graph.nodes.iter().find(|n| n.kind == "resource").unwrap();
    let rows = n.data["payloadKeys"].as_array().unwrap();
    assert_eq!(rows[0]["key"], "id");
    assert_eq!(rows[0]["value"], "7");
    assert!(rows[1]["key"].as_str().unwrap().contains("FIELD_SLUG"));
    assert_eq!(rows[1]["value"], "\"hello\"");
}
