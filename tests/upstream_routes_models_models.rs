use laravel_brain::{graph::Scan, scan};
use std::fs;
fn run(body: &str) -> Scan {
    let p = tempfile::tempdir().unwrap();
    fs::create_dir(p.path().join("src")).unwrap();
    fs::write(
        p.path().join("Cargo.toml"),
        "[package]\nname='models-parity'\nversion='0.1.0'\n[dependencies]\nlaravel-rust='=0.2.0'\n",
    )
    .unwrap();
    fs::write(
        p.path().join("src/lib.rs"),
        format!("use laravel::model::{{model,morph,HasMany,BelongsTo,MorphTo,MorphType}};{body}"),
    )
    .unwrap();
    scan(p.path()).unwrap()
}
// Upstream: ModelAnalyzerTest.php | detects relationships on User model
// Upstream: ModelAnalyzerTest.php | detects belongsTo relationship on Order model
// Upstream: ModelAnalyzerTest.php | resolves a related model in the same namespace
#[test]
fn native_relationships_resolve_same_module_models() {
    let s = run(
        "#[model]struct User{pub id:i64,#[has_many]pub orders:HasMany<Order>}#[model]struct Order{pub id:i64,pub user_id:i64,#[belongs_to]pub user:BelongsTo<User>}",
    );
    let user = s
        .graph
        .nodes
        .iter()
        .find(|n| n.id == "model::crate::User")
        .unwrap();
    let order = s
        .graph
        .nodes
        .iter()
        .find(|n| n.id == "model::crate::Order")
        .unwrap();
    assert_eq!(user.data["relationships"][0]["type"], "hasMany");
    assert_eq!(order.data["relationships"][0]["type"], "belongsTo");
    assert_eq!(order.data["relationships"][0]["related"], "crate::User");
    assert!(!s.graph.nodes.iter().any(|n| n.id == "model::User"));
    assert_eq!(s.tabs["erd--models"].edges.len(), 2);
}
// Upstream: ModelAnalyzerTest.php | carries the alias the application registered for the model
// Upstream: MorphMapTest.php | answers the alias a mapped model persists under
#[test]
fn explicit_native_morph_alias_reaches_model_metadata() {
    let s = run("#[model(morph=\"parcel\")]struct Order{pub id:i64}");
    let n = s
        .graph
        .nodes
        .iter()
        .find(|n| n.id == "model::crate::Order")
        .unwrap();
    assert_eq!(n.data["erd"]["morphAlias"], "parcel");
}
#[test]
fn native_morph_enum_targets_and_default_aliases_match_framework() {
    let s = run(
        "#[model]struct BlogPost{pub id:i64}#[model(morph=\"clip\")]struct Video{pub id:i64}#[morph]enum Commentable{Post(BlogPost),Video(Video)}#[model]struct Comment{pub id:i64,pub commentable_type:MorphType<Commentable>,pub commentable_id:i64,#[morph_to]pub commentable:MorphTo<Commentable>}",
    );
    let post = s
        .graph
        .nodes
        .iter()
        .find(|n| n.id == "model::crate::BlogPost")
        .unwrap();
    assert_eq!(post.data["erd"]["morphAlias"], "blog_post");
    for target in ["model::crate::BlogPost", "model::crate::Video"] {
        assert!(
            s.graph
                .edges
                .iter()
                .any(|e| e.source == "model::crate::Comment"
                    && e.target == target
                    && e.kind == "model-relationship")
        );
    }
}
// Upstream: ModelAnalyzerTest.php | detects dispatchesEvents on Order model
// Port: Laravel Rust emits typed Created<M>/Updated<M>/Deleted<M> model events; listener registration makes the source event visible.
#[test]
fn native_model_event_reaches_its_registered_listener() {
    let s = run(
        "use laravel::event::{listener,Event};use laravel::model::Created;#[model]struct Order{pub id:i64}#[listener]async fn placed(event:Event<Created<Order>>){}",
    );
    assert!(
        s.graph
            .edges
            .iter()
            .any(|e| e.source == "model::crate::Order"
                && e.target == "type::laravel::model::Created<crate::Order>"
                && e.kind == "model-to-event")
    );
    assert!(s.graph.edges.iter().any(|e| e.source
        == "type::laravel::model::Created<crate::Order>"
        && e.target == "fn::crate::placed"
        && e.kind == "event-to-listener"));
}
