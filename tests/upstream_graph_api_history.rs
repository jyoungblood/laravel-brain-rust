use laravel_brain::{graph::Graph, history};
use serde_json::json;
use std::{fs, path::Path};
#[path = "support/git.rs"]
mod git_fixture;
fn git(root: &Path, args: &[&str]) -> String {
    let out = git_fixture::command()
        .arg("-C")
        .arg(root)
        .args(args)
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8_lossy(&out.stdout).trim().into()
}
fn repo() -> tempfile::TempDir {
    let r = tempfile::tempdir().unwrap();
    git(r.path(), &["init", "-b", "main"]);
    git(r.path(), &["config", "user.name", "Test User"]);
    git(r.path(), &["config", "user.email", "test@example.com"]);
    git(r.path(), &["config", "commit.gpgsign", "false"]);
    r
}
fn commit(r: &Path, file: &str, body: &str, subject: &str) {
    if let Some(p) = r.join(file).parent() {
        fs::create_dir_all(p).unwrap();
    }
    fs::write(r.join(file), body).unwrap();
    git(r, &["add", file]);
    git(r, &["commit", "-m", subject]);
}
fn history(r: &Path) -> serde_json::Value {
    history::file_history(r, "foo.rs").unwrap()
}
fn graph(files: &[&str]) -> Graph {
    let mut g = Graph::new("test", "test");
    for f in files {
        g.node(*f, "service", *f, json!({"file":f}));
    }
    g
}
// Upstream: GitHistoryInspectorTest.php | reads the last commit that added a new file
#[test]
fn added_file() {
    let r = repo();
    commit(r.path(), "foo.rs", "fn hello() {}\n", "Add foo");
    let h = history(r.path());
    assert_eq!(h["authorName"], "Test User");
    assert_eq!(h["authorEmail"], "test@example.com");
    assert_eq!(h["subject"], "Add foo");
    assert_eq!(h["hash"].as_str().unwrap().len(), 40);
    assert_eq!(h["shortHash"].as_str().unwrap().len(), 7);
    assert!(h["diff"].as_str().unwrap().contains("--- /dev/null"));
    assert!(h["diff"].as_str().unwrap().contains("new file mode"));
    assert_eq!(h["newContent"], "fn hello() {}\n");
    assert!(h["oldContent"].is_null());
    for k in ["truncated", "newContentTruncated", "oldContentTruncated"] {
        assert_eq!(h[k], false);
    }
    assert!(h["remoteCommitUrl"].is_null());
}
// Upstream: GitHistoryInspectorTest.php | shows only the incremental change on a later commit, not the whole file
#[test]
fn changed_file() {
    let r = repo();
    commit(r.path(), "foo.rs", "fn hello() {}\n", "Add");
    commit(r.path(), "foo.rs", "fn goodbye() {}\n", "Change");
    let h = history(r.path());
    let d = h["diff"].as_str().unwrap();
    assert!(d.contains("-fn hello()"));
    assert!(d.contains("+fn goodbye()"));
    assert!(!d.contains("new file mode"));
    assert_eq!(h["oldContent"], "fn hello() {}\n");
    assert_eq!(h["newContent"], "fn goodbye() {}\n");
}
// Upstream: GitHistoryInspectorTest.php | returns null for a file that was never committed
#[test]
fn untracked() {
    let r = repo();
    fs::write(r.path().join("foo.rs"), "").unwrap();
    assert!(history(r.path()).is_null());
}
// Upstream: GitHistoryInspectorTest.php | returns null when the directory is not a git repository at all
#[test]
fn not_repository() {
    let r = tempfile::tempdir().unwrap();
    fs::write(r.path().join("foo.rs"), "").unwrap();
    assert!(history(r.path()).is_null());
}
// Upstream: GitHistoryInspectorTest.php | parses a commit subject containing punctuation into exactly the right fields
#[test]
fn subject_punctuation() {
    let r = repo();
    let subject = "fix: handle \"quotes\" & pipes | ok";
    commit(r.path(), "foo.rs", "fn x() {}", subject);
    let h = history(r.path());
    assert_eq!(h["subject"], subject);
    assert_eq!(h["authorName"], "Test User");
    assert_eq!(h["authorEmail"], "test@example.com");
}
// Upstream: GitHistoryInspectorTest.php | truncates a diff that exceeds the byte cap
#[test]
fn bounded_history() {
    let r = repo();
    commit(r.path(), "foo.rs", &"// echo x\n".repeat(30_000), "large");
    let h = history(r.path());
    assert_eq!(h["truncated"], true);
    assert!(h["diff"].as_str().unwrap().contains("[diff truncated"));
    assert_eq!(h["newContentTruncated"], true);
    assert!(h["newContent"].as_str().unwrap().len() < 201_000);
}
// Upstream: GitHistoryInspectorTest.php | degrades gracefully for a merge commit, whose metadata parses even when git shows no patch for it
#[test]
fn merge_history() {
    let r = repo();
    commit(r.path(), "foo.rs", "fn initial() {}", "base");
    git(r.path(), &["checkout", "-b", "branch"]);
    commit(r.path(), "foo.rs", "fn branch() {}", "branch");
    git(r.path(), &["checkout", "main"]);
    commit(r.path(), "foo.rs", "fn main() {}", "main");
    let _ = git_fixture::command()
        .arg("-C")
        .arg(r.path())
        .args(["merge", "branch", "--no-edit"])
        .output()
        .unwrap();
    commit(r.path(), "foo.rs", "fn merged() {}", "Resolve merge");
    let h = history(r.path());
    assert_eq!(h["subject"], "Resolve merge");
    assert_eq!(h["authorName"], "Test User");
    assert!(h["diff"].is_string());
}
fn remote_link(remote: &str, expected: Option<&str>) {
    let r = repo();
    commit(r.path(), "foo.rs", "fn x() {}", "x");
    git(r.path(), &["remote", "add", "origin", remote]);
    let h = history(r.path());
    if let Some(base) = expected {
        assert_eq!(
            h["remoteCommitUrl"],
            format!("{base}/{}", h["hash"].as_str().unwrap())
        );
    } else {
        assert!(h["remoteCommitUrl"].is_null());
    }
}
// Upstream: GitHistoryInspectorTest.php | builds a GitHub commit URL from an https origin
#[test]
fn github_https() {
    remote_link(
        "https://github.com/acme/repo.git",
        Some("https://github.com/acme/repo/commit"),
    );
}
// Upstream: GitHistoryInspectorTest.php | builds the same GitHub commit URL from an scp-like ssh origin
#[test]
fn github_scp() {
    remote_link(
        "git@github.com:acme/repo.git",
        Some("https://github.com/acme/repo/commit"),
    );
}
// Upstream: GitHistoryInspectorTest.php | builds a GitLab -/commit/ URL, preserving a nested subgroup, from both origin forms
#[test]
fn gitlab() {
    for remote in [
        "https://gitlab.company.com/group/sub/repo.git",
        "git@gitlab.company.com:group/sub/repo.git",
    ] {
        remote_link(
            remote,
            Some("https://gitlab.company.com/group/sub/repo/-/commit"),
        );
    }
}
// Upstream: GitHistoryInspectorTest.php | builds a Bitbucket commits/ URL
#[test]
fn bitbucket() {
    remote_link(
        "https://bitbucket.org/acme/repo.git",
        Some("https://bitbucket.org/acme/repo/commits"),
    );
}
// Upstream: GitHistoryInspectorTest.php | never leaks embedded credentials from the origin URL into the commit URL
#[test]
fn credentials() {
    remote_link(
        "https://user:secret@gitlab.company.com/group/repo.git",
        Some("https://gitlab.company.com/group/repo/-/commit"),
    );
}
// Upstream: GitHistoryInspectorTest.php | returns a null remoteCommitUrl for an origin with no parseable host
#[test]
fn invalid_remote() {
    remote_link("not-a-url", None);
}
// Upstream: GitChurnAnalyzerTest.php | counts commits per file and records the most recent date
#[test]
fn churn_counts() {
    let r = repo();
    commit(r.path(), "foo.rs", "fn one() {}", "one");
    commit(r.path(), "foo.rs", "fn two() {}", "two");
    commit(r.path(), "bar.rs", "fn bar() {}", "bar");
    let mut g = graph(&["foo.rs", "bar.rs"]);
    history::annotate(r.path(), &mut g);
    assert_eq!(g.nodes[0].data["churn"]["commitCount"], 2);
    assert_eq!(g.nodes[1].data["churn"]["commitCount"], 1);
    assert_eq!(g.nodes[0].data["churn"]["lastAuthor"], "Test User");
    assert_eq!(
        g.nodes[0].data["churn"]["lastChangedAt"],
        git(r.path(), &["log", "-1", "--format=%as"])
    );
}
// Upstream: GitChurnAnalyzerTest.php | records the author of the most recent commit, not an earlier one
#[test]
fn latest_author() {
    let r = repo();
    git(r.path(), &["config", "user.name", "Alice"]);
    commit(r.path(), "foo.rs", "fn one() {}", "one");
    git(r.path(), &["config", "user.name", "Bob"]);
    commit(r.path(), "foo.rs", "fn two() {}", "two");
    let mut g = graph(&["foo.rs"]);
    history::annotate(r.path(), &mut g);
    assert_eq!(g.nodes[0].data["churn"]["lastAuthor"], "Bob");
}
// Upstream: GitChurnAnalyzerTest.php | excludes merge commits from the count
#[test]
fn excludes_merges() {
    let r = repo();
    commit(r.path(), "foo.rs", "fn one() {}", "one");
    git(r.path(), &["checkout", "-b", "branch"]);
    commit(r.path(), "foo.rs", "fn two() {}", "two");
    git(r.path(), &["checkout", "main"]);
    commit(r.path(), "bar.rs", "fn bar() {}", "bar");
    git(r.path(), &["merge", "--no-ff", "branch", "-m", "merge"]);
    let mut g = graph(&["foo.rs", "bar.rs"]);
    history::annotate(r.path(), &mut g);
    assert_eq!(g.nodes[0].data["churn"]["commitCount"], 2);
    assert_eq!(g.nodes[1].data["churn"]["commitCount"], 1);
}
// Upstream: GitChurnAnalyzerTest.php | excludes commits older than the since window
#[test]
fn since_window() {
    let r = repo();
    fs::write(r.path().join("old.rs"), "fn old() {}").unwrap();
    git(r.path(), &["add", "old.rs"]);
    let out = git_fixture::command()
        .arg("-C")
        .arg(r.path())
        .args(["commit", "-m", "old"])
        .env("GIT_AUTHOR_DATE", "2015-01-01T12:00:00Z")
        .env("GIT_COMMITTER_DATE", "2015-01-01T12:00:00Z")
        .output()
        .unwrap();
    assert!(out.status.success());
    commit(r.path(), "foo.rs", "fn current() {}", "new");
    let mut g = graph(&["old.rs", "foo.rs"]);
    history::annotate(r.path(), &mut g);
    assert!(g.nodes[0].data["churn"].is_null());
    assert_eq!(g.nodes[1].data["churn"]["commitCount"], 1);
}
// Upstream: GitChurnAnalyzerTest.php | returns an empty array for an untracked directory with no commits
#[test]
fn empty_churn() {
    let r = repo();
    let mut g = graph(&["foo.rs"]);
    history::annotate(r.path(), &mut g);
    assert!(g.nodes[0].data["churn"].is_null());
}
// Upstream: GitChurnAnalyzerTest.php | returns an empty array when the directory is not a git repository at all
#[test]
fn missing_churn() {
    let r = tempfile::tempdir().unwrap();
    let mut g = graph(&["foo.rs"]);
    history::annotate(r.path(), &mut g);
    assert!(g.nodes[0].data["churn"].is_null());
}
// Upstream: GitChurnAnalyzerTest.php | keys results by the scanned root joined with git relative paths, not the outer repo root
#[test]
fn nested_project_churn() {
    let r = repo();
    commit(
        r.path(),
        "app/Controller.rs",
        "fn controller() {}",
        "nested",
    );
    commit(r.path(), "outside.rs", "fn outside() {}", "outside");
    let mut g = graph(&["Controller.rs", "outside.rs"]);
    history::annotate(&r.path().join("app"), &mut g);
    assert_eq!(g.nodes[0].data["churn"]["commitCount"], 1);
    assert!(g.nodes[1].data["churn"].is_null());
}
// Upstream: GitChurnAnalyzerTest.php | truncates output beyond the byte cap without crashing
#[test]
fn bounded_churn() {
    let r = repo();
    for i in 0..5 {
        commit(
            r.path(),
            "foo.rs",
            &format!("fn version_{i}() {{}}"),
            "change",
        );
    }
    let mut g = graph(&["foo.rs"]);
    history::annotate_with_options(r.path(), &mut g, "90 days ago", 50);
    let count = g.nodes[0].data["churn"]["commitCount"]
        .as_u64()
        .unwrap_or(0);
    assert!(count < 5);
    assert!(g.nodes.iter().all(|n| n.data["file"] == "foo.rs"));
}
#[test]
fn history_in_nested_crate_reads_both_blobs() {
    let r = repo();
    commit(r.path(), "app/foo.rs", "fn old() {}", "first");
    commit(r.path(), "app/foo.rs", "fn new() {}", "second");
    let h = history(&r.path().join("app"));
    assert_eq!(h["oldContent"], "fn old() {}");
    assert_eq!(h["newContent"], "fn new() {}");
}
fn project_repo() -> tempfile::TempDir {
    let r = repo();
    fs::write(r.path().join("Cargo.toml"),"[package]\nname='churn'\nversion='0.1.0'\nedition='2024'\n[dependencies]\nlaravel-rust='=0.2.0'\n").unwrap();
    let code = "use laravel::prelude::*;fn routes(r:&mut Router){r.get(\"/orders\",index);}fn index(){if true{}else if false{}for x in 0..1{}}";
    commit(r.path(), "src/lib.rs", code, "initial");
    commit(
        r.path(),
        "src/lib.rs",
        &format!("{code}\n// touched"),
        "touch",
    );
    r
}
// Upstream: ProjectAnalyzerChurnTest.php | ranks the controller file and stamps churn on its node, inside a subgraph, not only the full graph
#[test]
fn churn_in_subgraphs() {
    let r = project_repo();
    let s = laravel_brain::scan(r.path()).unwrap();
    let risk = &s.manifest["riskiestFiles"][0];
    assert_eq!(risk["file"], "src/lib.rs");
    assert_eq!(risk["commitCount"], 2);
    let cc = risk["maxComplexity"].as_u64().unwrap();
    assert!(cc > 1);
    assert_eq!(risk["riskScore"], cc * 2);
    assert!(s.tabs.values().flat_map(|g| &g.nodes).any(
        |n| n.data["churn"]["commitCount"] == 2 && n.data["churn"]["lastAuthor"] == "Test User"
    ));
}
// Upstream: ProjectAnalyzerChurnTest.php | produces no riskiestFiles when churn is disabled
#[test]
fn disabled_churn() {
    let r = project_repo();
    let path = r.path().join("Cargo.toml");
    let mut cargo = fs::read_to_string(&path).unwrap();
    cargo.push_str("\n[package.metadata.laravel-brain.churn]\nenabled=false\n");
    fs::write(path, cargo).unwrap();
    let s = laravel_brain::scan(r.path()).unwrap();
    assert!(s.manifest.get("riskiestFiles").is_none());
    assert!(s.graph.nodes.iter().all(|n| n.data.get("churn").is_none()));
}
#[test]
fn disabling_churn_invalidates_cached_snapshot() {
    let r = project_repo();
    let snapshot = r.path().join("graph.json");
    let first = laravel_brain::store::rescan(r.path(), &snapshot).unwrap();
    assert!(first.manifest.get("riskiestFiles").is_some());
    let path = r.path().join("Cargo.toml");
    let mut cargo = fs::read_to_string(&path).unwrap();
    cargo.push_str("\n[package.metadata.laravel-brain.churn]\nenabled=false\n");
    fs::write(path, cargo).unwrap();
    let second = laravel_brain::store::rescan(r.path(), &snapshot).unwrap();
    assert!(second.manifest.get("riskiestFiles").is_none());
    assert!(
        second
            .graph
            .nodes
            .iter()
            .all(|n| n.data.get("churn").is_none())
    );
}
