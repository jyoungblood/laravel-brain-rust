use laravel_brain::{
    catalogue::{self, Catalogue},
    graph::Scan,
    scan,
};
use serde_json::{Value, json};
use std::{collections::BTreeMap, fs};
fn model_scan() -> Scan {
    let p = tempfile::tempdir().unwrap();
    fs::create_dir(p.path().join("src")).unwrap();
    fs::write(p.path().join("Cargo.toml"),"[package]\nname='catalogue-parity'\nversion='0.1.0'\n[dependencies]\nlaravel-rust='=0.2.0'\n").unwrap();
    fs::write(
        p.path().join("src/lib.rs"),
        "use laravel::model::model;#[model(table=\"line_items\")]pub struct LineItem{pub id:i64}",
    )
    .unwrap();
    scan(p.path()).unwrap()
}
fn apply(indexes: Vec<Vec<&str>>, keys: Vec<&str>) -> Value {
    let mut s = model_scan();
    let c = Catalogue {
        driver: "fixture".into(),
        tables: BTreeMap::from([(
            "line_items".into(),
            json!({"schema":{"columns":[],"indexes":indexes.into_iter().map(|cols|json!({"name":"ix","columns":cols,"unique":false,"primary":false})).collect::<Vec<_>>(),"foreignKeys":[{"name":"line_items_order_id_foreign","columns":keys,"foreignTable":"orders","foreignColumns":["id"]}]},"stats":{}}),
        )]),
    };
    catalogue::apply(&mut s, &c);
    s.graph
        .nodes
        .iter()
        .find(|n| n.kind == "model")
        .unwrap()
        .data["security"]
        .clone()
}
// Upstream: TableSchemaTest.php | flags a foreign key with no index at all
// Upstream: TableSchemaTest.php | accepts an index on exactly the key
// Upstream: TableSchemaTest.php | accepts a composite index that leads with the key
// Upstream: TableSchemaTest.php | still flags a composite index that does not lead with the key
// Upstream: TableSchemaTest.php | accepts a leading prefix match for a composite key
// Upstream: TableSchemaTest.php | flags a composite key whose columns appear in the wrong order
// Upstream: TableSchemaTest.php | raises nothing at all for a table whose keys are covered
#[test]
fn foreign_key_index_coverage_respects_order_and_leading_prefix() {
    for (indexes, keys, warnings) in [
        (vec![], vec!["order_id"], 1),
        (vec![vec!["order_id"]], vec!["order_id"], 0),
        (vec![vec!["order_id", "created_at"]], vec!["order_id"], 0),
        (vec![vec!["created_at", "order_id"]], vec!["order_id"], 1),
        (
            vec![vec!["tenant_id", "order_id", "created_at"]],
            vec!["tenant_id", "order_id"],
            0,
        ),
        (
            vec![vec!["order_id", "tenant_id"]],
            vec!["tenant_id", "order_id"],
            1,
        ),
    ] {
        let security = apply(indexes, keys);
        assert_eq!(security["issues"].as_array().map_or(0, Vec::len), warnings);
    }
}
// Upstream: TableSchemaTest.php | raises a finding in the shape the graph already uses for routes
#[test]
fn foreign_key_finding_uses_upstream_rule_identifier_and_context() {
    let security = apply(vec![], vec!["order_id"]);
    assert_eq!(security["riskLevel"], "medium");
    assert_eq!(security["issues"][0]["type"], "MISSING_FK_INDEX");
    assert!(
        security["issues"][0]["message"]
            .as_str()
            .unwrap()
            .contains("order_id")
    );
    assert!(
        security["issues"][0]["message"]
            .as_str()
            .unwrap()
            .contains("orders")
    );
}
// Upstream: TableStatsCollectorTest.php | carries every measured figure through to the array the graph stores
#[test]
fn measured_figures_survive_catalogue_application() {
    let mut s = model_scan();
    let stats = json!({"rows":1_402_881,"tableBytes":30_220_288,"indexBytes":12_058_624,"totalBytes":42_278_912,"rowsEstimated":true});
    let c = Catalogue {
        driver: "fixture".into(),
        tables: BTreeMap::from([("line_items".into(), json!({"schema":{},"stats":stats}))]),
    };
    catalogue::apply(&mut s, &c);
    assert_eq!(
        s.graph
            .nodes
            .iter()
            .find(|n| n.kind == "model")
            .unwrap()
            .data["tableStats"],
        stats
    );
}
// Upstream: TableStatsCollectorTest.php | reports a total size for every table the connection holds
// Upstream: TableStatsCollectorTest.php | leaves a figure the driver cannot answer for as null rather than zero
#[cfg(feature = "database")]
#[tokio::test]
async fn sqlite_catalogue_lists_tables_and_preserves_unknown_measurements() {
    let p = tempfile::tempdir().unwrap();
    let url = format!("sqlite://{}?mode=rwc", p.path().join("db.sqlite").display());
    let pool = sqlx::SqlitePool::connect(&url).await.unwrap();
    sqlx::query("CREATE TABLE widgets(id INTEGER PRIMARY KEY,name TEXT)")
        .execute(&pool)
        .await
        .unwrap();
    pool.close().await;
    let c = catalogue::inspect(&url.replace("rwc", "ro")).await.unwrap();
    assert!(c.tables.contains_key("widgets"));
    assert!(c.tables["widgets"]["stats"]["rows"].is_null());
    assert!(c.tables["widgets"]["stats"]["indexBytes"].is_null());
}
// Upstream: TableStatsCollectorTest.php | hands back no collector at all when the connection cannot be resolved
// Upstream: SchemaInspectorConnectionTest.php | reads no schema rather than failing when the connection cannot be opened
// Port: Rust exposes Result instead of PHP null; a connection failure supplies no catalogue and does not affect source scanning.
#[cfg(feature = "database")]
#[tokio::test]
async fn unavailable_database_yields_no_catalogue_and_source_scan_still_works() {
    assert!(
        catalogue::inspect("sqlite:///no/such/laravel-brain/database.sqlite?mode=ro")
            .await
            .is_err()
    );
    assert!(model_scan().graph.nodes.iter().any(|n| n.kind == "model"));
}
