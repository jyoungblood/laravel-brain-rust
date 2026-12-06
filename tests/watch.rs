mod common;
use std::{
    fs,
    process::{Child, Command, Stdio},
    time::{Duration, Instant},
};
struct Stop(Child);
impl Drop for Stop {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}
fn until(mut condition: impl FnMut() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(15);
    while !condition() {
        assert!(Instant::now() < deadline, "watch condition timed out");
        std::thread::sleep(Duration::from_millis(50));
    }
}
#[test]
fn watch_survives_invalid_edits_and_refreshes_catalogue_without_source_changes() {
    let project = common::copy_fixture("lifecycle");
    let out = tempfile::tempdir().unwrap();
    let snapshot = out.path().join("snapshot.json");
    let log = out.path().join("watch.log");
    let catalogue = out.path().join("catalogue.json");
    fs::write(&catalogue, r#"{"driver":"sqlite","tables":{}}"#).unwrap();
    let mut child = Stop(
        Command::new(env!("CARGO_BIN_EXE_laravel-brain"))
            .args(["scan", "--watch", "--interval", "1", "--project"])
            .arg(project.path())
            .arg("--store")
            .arg(&snapshot)
            .arg("--catalogue")
            .arg(&catalogue)
            .stdout(Stdio::null())
            .stderr(fs::File::create(&log).unwrap())
            .spawn()
            .unwrap(),
    );
    until(|| snapshot.exists());
    let before = fs::read(&snapshot).unwrap();
    let file = project.path().join("src/lib.rs");
    let source = fs::read_to_string(&file).unwrap();
    fs::write(&file, "fn broken {").unwrap();
    until(|| fs::read_to_string(&log).unwrap().contains("Rescan failed"));
    assert_eq!(fs::read(&snapshot).unwrap(), before);
    assert!(
        child.0.try_wait().unwrap().is_none(),
        "watch must survive invalid intermediate edits"
    );
    fs::write(&file, source.replace("/orders", "/updated")).unwrap();
    until(|| {
        laravel_brain::store::load(&snapshot)
            .is_ok_and(|s| s.graph.nodes.iter().any(|n| n.label == "GET /api/updated"))
    });
    let metadata = serde_json::json!({
        "driver": "sqlite",
        "tables": {
            "users": {
                "schema": {
                    "table": "users",
                    "columns": [{"name": "review_marker", "type": "TEXT"}],
                    "indexes": [],
                    "foreignKeys": [],
                },
                "stats": {},
            },
        },
    });
    fs::write(&catalogue, serde_json::to_vec(&metadata).unwrap()).unwrap();
    until(|| fs::read_to_string(&snapshot).is_ok_and(|s| s.contains("review_marker")));
}
