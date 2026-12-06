#![allow(dead_code)]
use std::{fs, path::Path};
// Cargo excludes nested packages from archives. Store manifests as templates and
// materialize them outside the checkout so both source and packaged tests use the
// same fixture data without writing into the package under test.
fn copy_fixture_files(from: &Path, to: &Path) {
    fs::create_dir_all(to).unwrap();
    for entry in fs::read_dir(from).unwrap() {
        let entry = entry.unwrap();
        if entry.file_name() == "target" || entry.file_name() == ".brain" {
            continue;
        }
        let name = if entry.file_name() == "Cargo.toml.in" {
            "Cargo.toml".into()
        } else {
            entry.file_name()
        };
        if entry.file_type().unwrap().is_dir() {
            copy_fixture_files(&entry.path(), &to.join(name));
        } else {
            fs::copy(entry.path(), to.join(name)).unwrap();
        }
    }
}

pub struct Fixture(tempfile::TempDir);

impl std::ops::Deref for Fixture {
    type Target = Path;

    fn deref(&self) -> &Self::Target {
        self.0.path()
    }
}

pub fn fixture(name: &str) -> Fixture {
    Fixture(copy_fixture(name))
}

pub fn copy_fixture(name: &str) -> tempfile::TempDir {
    let temp = tempfile::Builder::new()
        .prefix("brain fixture with spaces ")
        .tempdir()
        .unwrap();
    copy_fixture_files(
        &Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("fixtures")
            .join(name),
        temp.path(),
    );
    temp
}
pub fn node<'a>(scan: &'a laravel_brain::graph::Scan, id: &str) -> &'a laravel_brain::graph::Node {
    scan.graph
        .nodes
        .iter()
        .find(|n| n.id == id)
        .unwrap_or_else(|| panic!("Missing node: {id}"))
}
pub fn edge(scan: &laravel_brain::graph::Scan, from: &str, to: &str) -> bool {
    scan.graph
        .edges
        .iter()
        .any(|e| e.source == from && e.target == to)
}
