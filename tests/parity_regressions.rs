use laravel_brain::{graph::Graph, scan};
use std::fs;

fn source_fixture() -> tempfile::TempDir {
    let root = tempfile::tempdir().unwrap();
    fs::create_dir(root.path().join("src")).unwrap();
    fs::write(root.path().join("Cargo.toml"), "[package]\nname='parity-fixture'\nversion='0.1.0'\nedition='2024'\n[dependencies]\nlaravel-rust='=0.2.0'\n").unwrap();
    fs::write(root.path().join("src/lib.rs"), r#"
pub mod models {
    use laravel::model::{model, HasMany};
    #[model(table="users")]
    pub struct User {pub id:i64, #[has_many(foreign_key="user_id")] pub tickets:HasMany<Ticket>}
    #[model(table="tickets")]
    pub struct Ticket {pub id:i64, pub user_id:i64}
    #[model(table="projects")]
    pub struct Project {pub id:i64}
    impl User {
        pub async fn update_name(&self) { crate::services::write().await; }
    }
    impl Ticket {
        pub fn projects(&self) -> laravel::db::Builder<Project> {
            use laravel::db::col;
            Project::query().join("rel_tickets_projects", col("rel_tickets_projects.project_id").eq(Project::id))
                .filter(col("rel_tickets_projects.ticket_id").eq(&self.id))
        }
    }
}
pub mod services {
    pub async fn write() { laravel::db::transaction(async |_| { let _=crate::models::User::query().get().await; Ok(()) }).await; }
}
pub mod handlers {
    use laravel::routing::Router;
    pub fn routes(route:&mut Router) { route.get("/users",index); route.post("/users",store); }
    pub async fn index() {let _=crate::models::User::query().get().await;}
    pub async fn store() {crate::services::write().await;}
}
"#).unwrap();
    root
}
fn tab<'a>(scan: &'a laravel_brain::graph::Scan, label: &str) -> &'a Graph {
    let entry = scan.manifest["tabs"]
        .as_array()
        .unwrap()
        .iter()
        .find(|v| v["label"] == label)
        .unwrap();
    &scan.tabs[entry["id"].as_str().unwrap()]
}
#[test]
fn read_route_does_not_walk_relationships_into_uninvoked_model_methods() {
    let root = source_fixture();
    let scan = scan(root.path()).unwrap();
    let graph = tab(&scan, "GET /users");
    assert!(
        !graph
            .nodes
            .iter()
            .any(|n| n.id == "fn::crate::services::write"),
        "read-only route expanded into an unrelated write handler"
    );
    assert!(
        !graph
            .nodes
            .iter()
            .any(|n| n.id == "model::crate::models::Ticket"),
        "ERD relationships should not expand a request lifecycle"
    );
}
#[test]
fn unrelated_transactions_do_not_appear_on_read_routes_or_erd() {
    let root = source_fixture();
    let scan = scan(root.path()).unwrap();
    for label in ["GET /users", "Model ERD"] {
        assert!(
            tab(&scan, label)
                .nodes
                .iter()
                .all(|n| n.data["regions"].as_array().is_none_or(Vec::is_empty)),
            "{label} inherited transactions from another request"
        );
    }
    assert!(
        tab(&scan, "POST /users")
            .nodes
            .iter()
            .any(|n| n.data["regions"].as_array().is_some_and(|v| !v.is_empty())),
        "real transaction should still render"
    );
}
#[test]
fn custom_builder_relationships_are_present_in_erd() {
    let root = source_fixture();
    let scan = scan(root.path()).unwrap();
    let graph = tab(&scan, "Model ERD");
    assert!(
        graph
            .edges
            .iter()
            .any(|e| e.source == "model::crate::models::Ticket"
                && e.target == "model::crate::models::Project"
                && e.kind == "relationship"
                && e.label == "belongsToMany"),
        "Workhole-style joined relationship missing from ERD"
    );
}

#[test]
fn policy_actor_is_not_treated_as_the_subject_of_every_policy() {
    let root = source_fixture();
    let file = root.path().join("src/lib.rs");
    let source = fs::read_to_string(&file).unwrap()
        + r#"
    pub mod policies {
        use crate::models::{User,Ticket};
        pub struct TicketPolicy;
        #[laravel::auth::policy]
        impl TicketPolicy {
            pub fn delete(actor:&User,ticket:&Ticket)->bool { actor.id==ticket.user_id }
        }
    }
    "#;
    fs::write(file, source).unwrap();
    let scan = scan(root.path()).unwrap();
    assert!(
        scan.graph
            .edges
            .iter()
            .any(|e| e.source == "model::crate::models::Ticket"
                && e.target == "type::crate::policies::TicketPolicy"
                && e.kind == "model-to-policy")
    );
    let read = tab(&scan, "GET /users");
    assert!(
        !read.nodes.iter().any(|n| n.id.contains("TicketPolicy")),
        "the actor User must not pull every resource policy into its graph"
    );
}

#[test]
fn local_imports_and_typed_relation_accessors_resolve_calls() {
    let root = source_fixture();
    let file = root.path().join("src/lib.rs");
    let source=fs::read_to_string(&file).unwrap().replace("let _=crate::models::User::query().get().await;", "use crate::models::User; let user=User::find(1).await.unwrap(); let _=user.tickets().query().count().await;");
    fs::write(file, source).unwrap();
    let scan = scan(root.path()).unwrap();
    let read = tab(&scan, "GET /users");
    assert!(
        read.edges
            .iter()
            .any(|e| e.target == "model::crate::models::Ticket" && e.kind == "queries"),
        "relation accessors must query their target, not the owner User"
    );
}

#[test]
fn model_flags_do_not_discard_explicit_table_names() {
    let root = source_fixture();
    let file = root.path().join("src/lib.rs");
    fs::write(
        &file,
        fs::read_to_string(&file)
            .unwrap()
            .replace("model(table=\"users\")", "model(table=\"user\", hooks)"),
    )
    .unwrap();
    let scan = scan(root.path()).unwrap();
    assert_eq!(
        scan.graph
            .nodes
            .iter()
            .find(|n| n.id == "model::crate::models::User")
            .unwrap()
            .data["table"],
        "user"
    );
}

#[test]
fn request_tabs_show_one_middleware_card_and_only_the_controller_owner() {
    let root = source_fixture();
    let file = root.path().join("src/lib.rs");
    let source=fs::read_to_string(&file).unwrap().replace("route.get(\"/users\",index);", "route.middleware(crate::middleware::verified).group(|route|{route.get(\"/users\",index);});") + r#"
    pub mod middleware { pub fn verified() {} }
    "#;
    fs::write(file, source).unwrap();
    let scan = scan(root.path()).unwrap();
    let read = tab(&scan, "GET /users");
    assert_eq!(
        read.nodes.iter().filter(|n| n.kind == "middleware").count(),
        1,
        "one registration must not create duplicate middleware cards"
    );
    assert!(
        !read
            .nodes
            .iter()
            .any(|n| n.id == "module::crate::middleware")
    );
    let controller = read.nodes.iter().find(|n| n.kind == "controller").unwrap();
    assert!(
        read.edges
            .iter()
            .any(|e| e.source == "route::GET::/users" && e.target == controller.id),
        "route should enter the controller card before its action"
    );
}

#[test]
fn bootstrap_web_and_api_mounts_keep_their_middleware_and_prefixes() {
    let root = source_fixture();
    let file = root.path().join("src/lib.rs");
    let source = fs::read_to_string(&file).unwrap()
        + r#"
    pub fn configure() {
        laravel::Application::configure().with_routing(|routing, _| {
            routing.web(crate::handlers::routes);
            routing.api(|route| { route.get("/health", crate::handlers::index); });
        });
    }
    "#;
    fs::write(file, source).unwrap();
    let scan = scan(root.path()).unwrap();
    let web = scan
        .graph
        .nodes
        .iter()
        .find(|n| n.id == "route::GET::/users")
        .unwrap();
    assert!(
        web.data["middleware"]
            .as_array()
            .unwrap()
            .iter()
            .any(|v| v == "web"),
        "bootstrap web middleware was lost"
    );
    let api = scan
        .graph
        .nodes
        .iter()
        .find(|n| n.id == "route::GET::/api/health")
        .expect("API mount prefix missing");
    assert!(
        api.data["middleware"]
            .as_array()
            .unwrap()
            .iter()
            .any(|v| v == "api")
    );
    assert!(
        !scan
            .graph
            .nodes
            .iter()
            .any(|n| n.id == "route::GET::/health")
    );
    assert!(
        !scan
            .diagnostics
            .iter()
            .any(|d| d["code"] == "duplicate_source_route")
    );
}
