//! Opt-in database metadata. No .env loading, migrations, application boot, or data writes.
use crate::{Result, graph::Scan};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{collections::BTreeMap, path::Path};
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct Catalogue {
    pub driver: String,
    pub tables: BTreeMap<String, Value>,
}
pub fn apply(scan: &mut Scan, catalogue: &Catalogue) {
    fn apply_graph(graph: &mut crate::graph::Graph, c: &Catalogue) {
        for node in &mut graph.nodes {
            if let Some(issues) = node
                .data
                .get_mut("security")
                .and_then(|s| s.get_mut("issues"))
                .and_then(Value::as_array_mut)
            {
                issues.retain(|i| i["origin"] != "database-catalogue");
                let ranks = ["none", "low", "medium", "high", "critical"];
                let risk = issues
                    .iter()
                    .filter_map(|i| i["severity"].as_str())
                    .max_by_key(|s| ranks.iter().position(|r| r == s).unwrap_or(0))
                    .unwrap_or("none")
                    .to_owned();
                node.data["security"]["riskLevel"] = json!(risk);
            }
        }
        for node in &mut graph.nodes {
            if node.kind != "model" {
                continue;
            }
            let Some(table) = node.data["table"].as_str().and_then(|t| c.tables.get(t)) else {
                continue;
            };
            node.data["schema"] = table["schema"].clone();
            node.data["tableStats"] = table["stats"].clone();
            node.data["schemaSource"] = json!(format!("{} database catalogue", c.driver));
            let indexes = table["schema"]["indexes"]
                .as_array()
                .cloned()
                .unwrap_or_default();
            let mut issues = vec![];
            for fk in table["schema"]["foreignKeys"]
                .as_array()
                .into_iter()
                .flatten()
            {
                let cols = fk["columns"].as_array().cloned().unwrap_or_default();
                let covered = indexes.iter().any(|i| {
                    i["partial"] != true
                        && i["columns"]
                            .as_array()
                            .is_some_and(|a| a.starts_with(&cols))
                });
                if !covered {
                    issues.push(json!({"origin":"database-catalogue","type":"MISSING_FK_INDEX","severity":"medium","message":format!("Foreign key {} ({}) referencing {} has no index covering its leading columns",fk["name"],cols.iter().filter_map(Value::as_str).collect::<Vec<_>>().join(", "),fk["foreignTable"]),"file":node.data["file"],"line":node.data["line"]}));
                }
            }
            if !issues.is_empty() {
                if !node.data["security"].is_object() {
                    node.data["security"] = json!({"exposure":"","riskLevel":"medium","issues":[]});
                }
                if !node.data["security"]["issues"].is_array() {
                    node.data["security"]["issues"] = json!([]);
                }
                node.data["security"]["issues"]
                    .as_array_mut()
                    .unwrap()
                    .extend(issues);
                if !["high", "critical"]
                    .iter()
                    .any(|risk| node.data["security"]["riskLevel"] == *risk)
                {
                    node.data["security"]["riskLevel"] = json!("medium");
                }
            }
        }
    }
    apply_graph(&mut scan.graph, catalogue);
    scan.graph.aggregate_security();
    for graph in scan.tabs.values_mut() {
        apply_graph(graph, catalogue);
        for node in &mut graph.nodes {
            if let Some(source) = scan.graph.nodes.iter().find(|n| n.id == node.id)
                && source.data["security"].is_object()
            {
                node.data["security"] = source.data["security"].clone();
            }
        }
    }
    if let Some(tabs) = scan.manifest["tabs"].as_array_mut() {
        for tab in tabs {
            if let Some(graph) = tab["id"].as_str().and_then(|id| scan.tabs.get(id)) {
                let (count, risk) = graph.security_summary();
                let other = tab["issueCount"]
                    .as_u64()
                    .unwrap_or(0)
                    .saturating_sub(tab["securityCount"].as_u64().unwrap_or(0));
                tab["securityCount"] = json!(count);
                tab["issueCount"] = json!(other + count as u64);
                tab["riskLevel"] = json!(risk);
            }
        }
    }
    scan.capabilities["liveDatabase"] = json!(true);
    scan.capabilities["databaseDriver"] = json!(catalogue.driver);
}
pub fn apply_file(scan: &mut Scan, path: &Path) -> Result<()> {
    let catalogue: Catalogue = serde_json::from_slice(&std::fs::read(path)?)?;
    apply(scan, &catalogue);
    Ok(())
}
#[cfg(feature = "database")]
pub async fn inspect(url: &str) -> Result<Catalogue> {
    use sqlx::{Row, any::AnyPoolOptions};
    sqlx::any::install_default_drivers();
    let driver = if url.starts_with("sqlite:") {
        "sqlite"
    } else if url.starts_with("mysql:") {
        "mysql"
    } else if url.starts_with("postgres:") || url.starts_with("postgresql:") {
        "postgres"
    } else {
        return Err("Supported catalogue drivers: SQLite, MySQL, PostgreSQL".into());
    };
    // Only SELECT / PRAGMA metadata queries are issued. Values are parameters; identifiers are quoted.
    let pool = AnyPoolOptions::new()
        .max_connections(1)
        .connect(url)
        .await?;
    let mut catalogue = Catalogue {
        driver: driver.into(),
        tables: BTreeMap::new(),
    };
    let table_sql = match driver {
        "sqlite" => {
            "SELECT name FROM sqlite_master WHERE type='table' AND name NOT LIKE 'sqlite_%' ORDER BY name"
        }
        "mysql" => {
            "SELECT TABLE_NAME AS name FROM information_schema.TABLES WHERE TABLE_SCHEMA=DATABASE() AND TABLE_TYPE='BASE TABLE' ORDER BY TABLE_NAME"
        }
        _ => {
            "SELECT tablename::text AS name FROM pg_tables WHERE schemaname=current_schema() ORDER BY tablename"
        }
    };
    let tables = sqlx::query(table_sql).fetch_all(&pool).await?;
    for row in tables {
        let table: String = row.try_get("name")?;
        let mut columns = vec![];
        let mut indexes = vec![];
        let mut foreign_keys = vec![];
        let mut stats = json!({"rows":null,"tableBytes":null,"indexBytes":null,"totalBytes":null,"rowsEstimated":true});
        if driver == "sqlite" {
            for row in sqlx::query("SELECT * FROM pragma_table_info(?)")
                .bind(&table)
                .fetch_all(&pool)
                .await?
            {
                let name: String = row.try_get("name")?;
                let ty: String = row.try_get("type")?;
                let pk: i64 = row.try_get("pk")?;
                columns.push(json!({"name":name,"type":ty,"nullable":row.try_get::<i64,_>("notnull")?==0,"default":row.try_get::<Option<String>,_>("dflt_value")?,"autoIncrement":pk>0&&ty.eq_ignore_ascii_case("INTEGER")}));
                if pk > 0 {
                    indexes.push(json!({"name":"PRIMARY","columns":[name],"unique":true,"primary":true,"position":pk}));
                }
            }
            indexes.sort_by_key(|i| i["position"].as_u64().unwrap_or(0));
            let primary: Vec<_> = indexes
                .iter()
                .flat_map(|i| i["columns"].as_array().unwrap().clone())
                .collect();
            let primary_count = primary.len();
            indexes.clear();
            if !primary.is_empty() {
                indexes
                    .push(json!({"name":"PRIMARY","columns":primary,"unique":true,"primary":true}));
            }
            for row in sqlx::query("SELECT * FROM pragma_index_list(?)")
                .bind(&table)
                .fetch_all(&pool)
                .await?
            {
                let name: String = row.try_get("name")?;
                let mut cols = vec![];
                for col in sqlx::query("SELECT * FROM pragma_index_info(?) ORDER BY seqno")
                    .bind(&name)
                    .fetch_all(&pool)
                    .await?
                {
                    cols.push(col.try_get::<Option<String>, _>("name")?);
                }
                indexes.push(json!({"name":name,"columns":cols,"unique":row.try_get::<i64,_>("unique")?==1,"primary":row.try_get::<String,_>("origin")?=="pk","partial":row.try_get::<i64,_>("partial")?==1}));
            }
            // A true INTEGER PRIMARY KEY aliases rowid and has no separate PK index.
            // DESC, composite keys, and WITHOUT ROWID tables have a real PK index.
            let rowid_pk = primary_count == 1
                && !indexes
                    .iter()
                    .any(|i| i["primary"] == true && i["name"] != "PRIMARY");
            for column in &mut columns {
                column["autoIncrement"] = json!(rowid_pk && column["autoIncrement"] == true);
                if column["autoIncrement"] == true {
                    column["nullable"] = json!(false);
                }
            }
            let mut grouped: BTreeMap<i64, Value> = BTreeMap::new();
            for row in sqlx::query("SELECT * FROM pragma_foreign_key_list(?) ORDER BY id,seq")
                .bind(&table)
                .fetch_all(&pool)
                .await?
            {
                let id: i64 = row.try_get("id")?;
                let value=grouped.entry(id).or_insert(json!({"name":format!("fk_{table}_{id}"),"columns":[],"foreignTable":row.try_get::<String,_>("table")?,"foreignColumns":[],"onDelete":row.try_get::<String,_>("on_delete")?,"onUpdate":row.try_get::<String,_>("on_update")?}));
                value["columns"]
                    .as_array_mut()
                    .unwrap()
                    .push(json!(row.try_get::<String, _>("from")?));
                value["foreignColumns"]
                    .as_array_mut()
                    .unwrap()
                    .push(json!(row.try_get::<Option<String>, _>("to")?));
            }
            foreign_keys.extend(grouped.into_values());
            // A catalogue scan deliberately does not run COUNT(*) on application tables.
        } else if driver == "mysql" {
            let query = "SELECT COLUMN_NAME, COLUMN_TYPE, IS_NULLABLE, COLUMN_DEFAULT, EXTRA FROM information_schema.COLUMNS WHERE TABLE_SCHEMA=DATABASE() AND TABLE_NAME=? ORDER BY ORDINAL_POSITION";
            for row in sqlx::query(query).bind(&table).fetch_all(&pool).await? {
                columns.push(json!({"name":row.try_get::<String,_>("COLUMN_NAME")?,"type":row.try_get::<String,_>("COLUMN_TYPE")?,"nullable":row.try_get::<String,_>("IS_NULLABLE")?=="YES","default":row.try_get::<Option<String>,_>("COLUMN_DEFAULT")?,"autoIncrement":row.try_get::<String,_>("EXTRA")?.contains("auto_increment")}));
            }
            let mut grouped: BTreeMap<String, Value> = BTreeMap::new();
            let query = "SELECT INDEX_NAME,COLUMN_NAME,CAST(NON_UNIQUE AS CHAR) AS non_unique FROM information_schema.STATISTICS WHERE TABLE_SCHEMA=DATABASE() AND TABLE_NAME=? ORDER BY INDEX_NAME,SEQ_IN_INDEX";
            for row in sqlx::query(query).bind(&table).fetch_all(&pool).await? {
                let name: String = row.try_get("INDEX_NAME")?;
                let value=grouped.entry(name.clone()).or_insert(json!({"name":name,"columns":[],"unique":row.try_get::<String,_>("non_unique")?=="0","primary":name=="PRIMARY"}));
                value["columns"]
                    .as_array_mut()
                    .unwrap()
                    .push(json!(row.try_get::<Option<String>, _>("COLUMN_NAME")?));
            }
            indexes.extend(grouped.into_values());
            let mut grouped: BTreeMap<String, Value> = BTreeMap::new();
            let query = "SELECT k.CONSTRAINT_NAME,k.COLUMN_NAME,k.REFERENCED_TABLE_NAME,k.REFERENCED_COLUMN_NAME,r.DELETE_RULE,r.UPDATE_RULE FROM information_schema.KEY_COLUMN_USAGE k JOIN information_schema.REFERENTIAL_CONSTRAINTS r ON r.CONSTRAINT_SCHEMA=k.CONSTRAINT_SCHEMA AND r.CONSTRAINT_NAME=k.CONSTRAINT_NAME AND r.TABLE_NAME=k.TABLE_NAME WHERE k.TABLE_SCHEMA=DATABASE() AND k.TABLE_NAME=? AND k.REFERENCED_TABLE_NAME IS NOT NULL ORDER BY k.CONSTRAINT_NAME,k.ORDINAL_POSITION";
            for row in sqlx::query(query).bind(&table).fetch_all(&pool).await? {
                let name: String = row.try_get("CONSTRAINT_NAME")?;
                let value=grouped.entry(name.clone()).or_insert(json!({"name":name,"columns":[],"foreignTable":row.try_get::<String,_>("REFERENCED_TABLE_NAME")?,"foreignColumns":[],"onDelete":row.try_get::<String,_>("DELETE_RULE")?,"onUpdate":row.try_get::<String,_>("UPDATE_RULE")?}));
                value["columns"]
                    .as_array_mut()
                    .unwrap()
                    .push(json!(row.try_get::<String, _>("COLUMN_NAME")?));
                value["foreignColumns"]
                    .as_array_mut()
                    .unwrap()
                    .push(json!(row.try_get::<String, _>("REFERENCED_COLUMN_NAME")?));
            }
            foreign_keys.extend(grouped.into_values());
            let query = "SELECT CAST(TABLE_ROWS AS CHAR) AS rows_count,CAST(DATA_LENGTH AS CHAR) AS table_bytes,CAST(INDEX_LENGTH AS CHAR) AS index_bytes FROM information_schema.TABLES WHERE TABLE_SCHEMA=DATABASE() AND TABLE_NAME=?";
            let row = sqlx::query(query).bind(&table).fetch_one(&pool).await?;
            let number = |key: &str| {
                row.try_get::<Option<String>, _>(key)
                    .ok()
                    .flatten()
                    .and_then(|s| s.parse::<u64>().ok())
            };
            let data = number("table_bytes");
            let index = number("index_bytes");
            stats = json!({"rows":number("rows_count"),"tableBytes":data,"indexBytes":index,"totalBytes":data.zip(index).map(|(a,b)|a+b),"rowsEstimated":true});
        } else {
            let query = "SELECT column_name::text AS column_name,data_type::text AS data_type,is_nullable::text AS is_nullable,column_default::text AS column_default,is_identity::text AS is_identity FROM information_schema.columns WHERE table_schema=current_schema() AND table_name=$1 ORDER BY ordinal_position";
            for row in sqlx::query(query).bind(&table).fetch_all(&pool).await? {
                let default: Option<String> = row.try_get("column_default")?;
                columns.push(json!({"name":row.try_get::<String,_>("column_name")?,"type":row.try_get::<String,_>("data_type")?,"nullable":row.try_get::<String,_>("is_nullable")?=="YES","default":default,"autoIncrement":row.try_get::<String,_>("is_identity")?=="YES"||default.as_deref().is_some_and(|s|s.starts_with("nextval("))}));
            }
            let mut grouped: BTreeMap<String, Value> = BTreeMap::new();
            let query = "SELECT ix.relname::text AS name,i.indisunique::text AS is_unique,i.indisprimary::text AS is_primary,(i.indpred IS NOT NULL)::text AS is_partial,a.attname::text AS column_name FROM pg_class t JOIN pg_namespace ns ON ns.oid=t.relnamespace JOIN pg_index i ON i.indrelid=t.oid JOIN pg_class ix ON ix.oid=i.indexrelid JOIN LATERAL unnest(i.indkey) WITH ORDINALITY AS k(attnum,pos) ON true LEFT JOIN pg_attribute a ON a.attrelid=t.oid AND a.attnum=k.attnum WHERE ns.nspname=current_schema() AND t.relname=$1 AND i.indisvalid AND k.pos <= i.indnkeyatts ORDER BY ix.relname,k.pos";
            for row in sqlx::query(query).bind(&table).fetch_all(&pool).await? {
                let name: String = row.try_get("name")?;
                let value=grouped.entry(name.clone()).or_insert(json!({"name":name,"columns":[],"unique":row.try_get::<String,_>("is_unique")?=="true","primary":row.try_get::<String,_>("is_primary")?=="true","partial":row.try_get::<String,_>("is_partial")?=="true"}));
                value["columns"]
                    .as_array_mut()
                    .unwrap()
                    .push(json!(row.try_get::<Option<String>, _>("column_name")?));
            }
            indexes.extend(grouped.into_values());
            let mut grouped: BTreeMap<String, Value> = BTreeMap::new();
            let query = "SELECT c.conname::text AS name,a.attname::text AS column_name,ft.relname::text AS foreign_table,fa.attname::text AS foreign_column,c.confdeltype::text AS on_delete,c.confupdtype::text AS on_update FROM pg_constraint c JOIN pg_class t ON t.oid=c.conrelid JOIN pg_namespace ns ON ns.oid=t.relnamespace JOIN pg_class ft ON ft.oid=c.confrelid JOIN LATERAL unnest(c.conkey,c.confkey) WITH ORDINALITY AS k(local_key,foreign_key,pos) ON true JOIN pg_attribute a ON a.attrelid=t.oid AND a.attnum=k.local_key JOIN pg_attribute fa ON fa.attrelid=ft.oid AND fa.attnum=k.foreign_key WHERE c.contype='f' AND ns.nspname=current_schema() AND t.relname=$1 ORDER BY c.conname,k.pos";
            for row in sqlx::query(query).bind(&table).fetch_all(&pool).await? {
                let name: String = row.try_get("name")?;
                let action = |s: String| match s.as_str() {
                    "a" => "NO ACTION",
                    "r" => "RESTRICT",
                    "c" => "CASCADE",
                    "n" => "SET NULL",
                    "d" => "SET DEFAULT",
                    _ => "UNKNOWN",
                };
                let value=grouped.entry(name.clone()).or_insert(json!({"name":name,"columns":[],"foreignTable":row.try_get::<String,_>("foreign_table")?,"foreignColumns":[],"onDelete":action(row.try_get("on_delete")?),"onUpdate":action(row.try_get("on_update")?)}));
                value["columns"]
                    .as_array_mut()
                    .unwrap()
                    .push(json!(row.try_get::<String, _>("column_name")?));
                value["foreignColumns"]
                    .as_array_mut()
                    .unwrap()
                    .push(json!(row.try_get::<String, _>("foreign_column")?));
            }
            foreign_keys.extend(grouped.into_values());
            let query = "SELECT GREATEST(c.reltuples,0)::bigint::text AS rows_count,pg_table_size(c.oid)::text AS table_bytes,pg_indexes_size(c.oid)::text AS index_bytes,pg_total_relation_size(c.oid)::text AS total_bytes FROM pg_class c JOIN pg_namespace ns ON ns.oid=c.relnamespace WHERE ns.nspname=current_schema() AND c.relname=$1";
            let row = sqlx::query(query).bind(&table).fetch_one(&pool).await?;
            let number = |key: &str| {
                row.try_get::<String, _>(key)
                    .ok()
                    .and_then(|s| s.parse::<u64>().ok())
            };
            stats = json!({"rows":number("rows_count"),"tableBytes":number("table_bytes"),"indexBytes":number("index_bytes"),"totalBytes":number("total_bytes"),"rowsEstimated":true});
        }
        catalogue.tables.insert(table.clone(),json!({"schema":{"table":table,"columns":columns,"indexes":indexes,"foreignKeys":foreign_keys},"stats":stats}));
    }
    pool.close().await;
    Ok(catalogue)
}
