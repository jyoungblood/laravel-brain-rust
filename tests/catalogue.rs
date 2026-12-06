#![cfg(feature = "database")]
mod common;
#[tokio::test]
async fn sqlite_catalogue_reads_columns_indexes_foreign_keys_without_writing_data() {
    let dir = tempfile::tempdir().unwrap();
    let url = format!(
        "sqlite://{}?mode=rwc",
        dir.path().join("fixture.sqlite").display()
    );
    let pool = sqlx::SqlitePool::connect(&url).await.unwrap();
    sqlx::query("CREATE TABLE users (id INTEGER PRIMARY KEY, email TEXT NOT NULL)")
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("CREATE TABLE posts (id INTEGER PRIMARY KEY, user_id INTEGER NOT NULL REFERENCES users(id), title TEXT)").execute(&pool).await.unwrap();
    sqlx::query("INSERT INTO users (email) VALUES ('fixture@example.test')")
        .execute(&pool)
        .await
        .unwrap();
    pool.close().await;
    let catalogue = laravel_brain::catalogue::inspect(&url.replace("rwc", "ro"))
        .await
        .unwrap();
    assert_eq!(
        catalogue.tables["posts"]["schema"]["foreignKeys"][0]["columns"][0],
        "user_id"
    );
    assert_eq!(
        catalogue.tables["users"]["schema"]["columns"][1]["nullable"],
        false
    );
    let mut scan = laravel_brain::scan(&common::fixture("lifecycle")).unwrap();
    laravel_brain::catalogue::apply(&mut scan, &catalogue);
    let post = common::node(&scan, "model::crate::models::Post");
    assert_eq!(
        post.data["security"]["issues"][0]["type"],
        "MISSING_FK_INDEX"
    );
    let erd = scan.manifest["tabs"]
        .as_array()
        .unwrap()
        .iter()
        .find(|t| t["id"] == "erd--models")
        .unwrap();
    assert_eq!(
        erd["securityCount"], 1,
        "catalogue findings must update the displayed tab risk count"
    );
    let pool = sqlx::SqlitePool::connect(&url).await.unwrap();
    assert_eq!(
        sqlx::query_scalar::<_, i64>("SELECT COUNT(*) FROM users")
            .fetch_one(&pool)
            .await
            .unwrap(),
        1
    );
    pool.close().await;
}

#[tokio::test]
async fn sqlite_composite_expression_and_partial_indexes_preserve_meaning() {
    let dir = tempfile::tempdir().unwrap();
    let url = format!(
        "sqlite://{}?mode=rwc",
        dir.path().join("edge.sqlite").display()
    );
    let pool = sqlx::SqlitePool::connect(&url).await.unwrap();
    for sql in [
        "CREATE TABLE users (a INTEGER, b INTEGER, PRIMARY KEY (b,a)) WITHOUT ROWID",
        "CREATE TABLE posts (id INTEGER PRIMARY KEY, user_id INTEGER, tenant_id INTEGER, FOREIGN KEY(user_id,tenant_id) REFERENCES users(b,a))",
        "CREATE INDEX partial_owner ON posts(user_id,tenant_id) WHERE tenant_id > 0",
        "CREATE INDEX expression_owner ON posts(abs(id),user_id,tenant_id)",
    ] {
        sqlx::query(sql).execute(&pool).await.unwrap();
    }
    pool.close().await;
    let c = laravel_brain::catalogue::inspect(&url.replace("rwc", "ro"))
        .await
        .unwrap();
    let users = &c.tables["users"]["schema"];
    assert_eq!(
        users["indexes"][0]["columns"],
        serde_json::json!(["b", "a"])
    );
    assert!(
        users["columns"]
            .as_array()
            .unwrap()
            .iter()
            .all(|c| c["autoIncrement"] == false)
    );
    let indexes = c.tables["posts"]["schema"]["indexes"].as_array().unwrap();
    assert!(indexes.iter().any(|i| i["name"] == "expression_owner"
        && i["columns"] == serde_json::json!([null, "user_id", "tenant_id"])));
    assert!(
        indexes
            .iter()
            .any(|i| i["name"] == "partial_owner" && i["partial"] == true)
    );
    let mut scan = laravel_brain::scan(&common::fixture("lifecycle")).unwrap();
    laravel_brain::catalogue::apply(&mut scan, &c);
    assert!(
        common::node(&scan, "model::crate::models::Post").data["security"]["issues"]
            .as_array()
            .unwrap()
            .iter()
            .any(|i| i["type"] == "MISSING_FK_INDEX")
    );
}

#[tokio::test]
async fn sqlite_rowid_aliases_are_distinct_from_nullable_legacy_primary_keys() {
    let dir = tempfile::tempdir().unwrap();
    let url = format!("sqlite://{}?mode=rwc", dir.path().join("keys.db").display());
    let pool = sqlx::SqlitePool::connect(&url).await.unwrap();
    for sql in [
        "CREATE TABLE ordinary(id INTEGER PRIMARY KEY, note TEXT DEFAULT 'WITHOUT ROWID')",
        "CREATE TABLE descending(id INTEGER PRIMARY KEY DESC)",
        "CREATE TABLE composite(a INTEGER,b INTEGER,PRIMARY KEY(a,b))",
    ] {
        sqlx::query(sql).execute(&pool).await.unwrap();
    }
    pool.close().await;
    let c = laravel_brain::catalogue::inspect(&url.replace("rwc", "ro"))
        .await
        .unwrap();
    assert_eq!(
        c.tables["ordinary"]["schema"]["columns"][0]["autoIncrement"],
        true
    );
    assert_eq!(
        c.tables["descending"]["schema"]["columns"][0]["autoIncrement"],
        false
    );
    assert_eq!(
        c.tables["descending"]["schema"]["columns"][0]["nullable"],
        true
    );
    assert_eq!(
        c.tables["composite"]["schema"]["columns"][0]["nullable"],
        true
    );
}

#[test]
fn replacing_catalogue_removes_stale_findings_and_preserves_other_rules() {
    let mut scan = laravel_brain::scan(&common::fixture("lifecycle")).unwrap();
    let model = scan
        .graph
        .nodes
        .iter_mut()
        .find(|n| n.id == "model::crate::models::Post")
        .unwrap();
    model.data["security"] = serde_json::json!({"issues":[{"type":"OTHER_RULE","severity":"high","message":"other finding"}],"riskLevel":"high"});
    let mut catalogue = laravel_brain::catalogue::Catalogue::default();
    catalogue.tables.insert("posts".into(),serde_json::json!({"schema":{"indexes":[],"foreignKeys":[{"name":"post_user","columns":["user_id"]}]},"stats":{}}));
    laravel_brain::catalogue::apply(&mut scan, &catalogue);
    assert_eq!(
        common::node(&scan, "model::crate::models::Post").data["security"]["issues"]
            .as_array()
            .unwrap()
            .len(),
        2
    );
    catalogue.tables.get_mut("posts").unwrap()["schema"]["indexes"] =
        serde_json::json!([{"columns":["user_id"]}]);
    laravel_brain::catalogue::apply(&mut scan, &catalogue);
    let node = common::node(&scan, "model::crate::models::Post");
    assert_eq!(node.data["security"]["issues"].as_array().unwrap().len(), 1);
    assert_eq!(node.data["security"]["riskLevel"], "high");
    assert!(scan.graph.nodes.iter().all(|n| {
        n.data["security"]["issues"]
            .as_array()
            .is_none_or(|issues| issues.iter().all(|i| i["origin"] != "database-catalogue"))
    }));
}
