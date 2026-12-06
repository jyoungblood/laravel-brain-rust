//! Bounded Git history reads for source changes and churn/complexity rankings.
//! Missing Git history leaves analysis available without history annotations.
use crate::graph::Graph;
use serde_json::{Value, json};
use std::{
    collections::BTreeMap,
    io::Read,
    path::Path,
    process::{Command, Stdio},
};
const HISTORY_LIMIT: usize = 200_000;
const CHURN_LIMIT: usize = 20_000_000;

// Drain stdout to EOF while retaining only the configured prefix. Never leave git
// blocked on a full pipe, and never allocate in proportion to repository history.
fn git_bounded(root: &Path, args: &[&str], cap: usize) -> Option<(String, bool)> {
    let mut child = Command::new("git")
        .arg("-C")
        .arg(root)
        .args(args)
        .env("GIT_OPTIONAL_LOCKS", "0")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    let mut stdout = child.stdout.take()?;
    let mut bytes = Vec::new();
    let mut truncated = false;
    let mut buffer = [0u8; 8192];
    loop {
        let count = match stdout.read(&mut buffer) {
            Ok(0) => break,
            Ok(count) => count,
            Err(_) => {
                let _ = child.kill();
                let _ = child.wait();
                return None;
            }
        };
        let keep = count.min(cap.saturating_sub(bytes.len()));
        bytes.extend_from_slice(&buffer[..keep]);
        truncated |= keep < count;
    }
    if !child.wait().ok()?.success() {
        return None;
    }
    // Discard an incomplete UTF-8 suffix rather than adding a replacement byte
    // beyond the byte budget. Git source files may otherwise contain Unicode.
    if truncated {
        while std::str::from_utf8(&bytes)
            .err()
            .is_some_and(|e| e.error_len().is_none())
        {
            bytes.pop();
        }
    }
    Some((String::from_utf8_lossy(&bytes).into_owned(), truncated))
}
fn git(root: &Path, args: &[&str]) -> Option<String> {
    git_bounded(root, args, HISTORY_LIMIT).map(|(out, _)| out)
}
pub(crate) fn fingerprint(root: &Path) -> String {
    git_bounded(
        root,
        &[
            "log",
            "--no-merges",
            "--relative",
            "--since=90 days ago",
            "--format=%H",
            "--",
            "*.rs",
        ],
        CHURN_LIMIT,
    )
    .map(|(out, _)| out)
    .unwrap_or_default()
}
pub fn annotate(root: &Path, graph: &mut Graph) {
    annotate_with_options(root, graph, "90 days ago", CHURN_LIMIT);
}
/// Stamp source nodes from a bounded, recent git history window.
pub fn annotate_with_options(root: &Path, graph: &mut Graph, since: &str, max_bytes: usize) {
    let Some((mut log, truncated)) = git_bounded(
        root,
        &[
            "log",
            "--no-merges",
            "--relative",
            "--since",
            since,
            "--format=@@%as%x1f%an",
            "--name-only",
            "--",
            "*.rs",
        ],
        max_bytes,
    ) else {
        return;
    };
    if truncated {
        log.truncate(log.rfind('\n').unwrap_or(0));
    }
    let mut date = "";
    let mut author = "";
    let mut files: BTreeMap<String, (usize, String, String)> = BTreeMap::new();
    for line in log.lines() {
        if let Some(header) = line.strip_prefix("@@") {
            if let Some((d, a)) = header.split_once('\u{1f}') {
                date = d;
                author = a;
            }
        } else if !line.is_empty() && !date.is_empty() {
            let row = files
                .entry(line.into())
                .or_insert((0, date.into(), author.into()));
            row.0 += 1;
        }
    }
    for n in &mut graph.nodes {
        if let Some((count, date, author)) = n.data["file"].as_str().and_then(|f| files.get(f)) {
            n.data["churn"] = json!({"commitCount":count,"lastChangedAt":date,"lastAuthor":author});
        }
    }
}
pub fn riskiest(graph: &Graph) -> Value {
    let mut files: BTreeMap<String, Value> = BTreeMap::new();
    for n in &graph.nodes {
        if let Some(file) = n.data["file"].as_str() {
            let cc = n.data["metrics"]["cyclomaticComplexity"]
                .as_u64()
                .unwrap_or(0);
            let count = n.data["churn"]["commitCount"].as_u64().unwrap_or(0);
            if count == 0 || cc == 0 {
                continue;
            }
            let row=files.entry(file.into()).or_insert(json!({"file":file,"commitCount":count,"lastChangedAt":n.data["churn"]["lastChangedAt"],"maxComplexity":0,"riskScore":0}));
            if cc > row["maxComplexity"].as_u64().unwrap_or(0) {
                row["maxComplexity"] = json!(cc);
                row["riskScore"] = json!(cc * count);
            }
        }
    }
    let mut rows: Vec<_> = files.into_values().collect();
    rows.sort_by_key(|r| std::cmp::Reverse(r["riskScore"].as_u64().unwrap_or(0)));
    json!(rows)
}
pub fn file_history(root: &Path, path: &str) -> crate::Result<Value> {
    let real = crate::intelligence::source_path(root, path)?;
    let relative = real
        .strip_prefix(root.canonicalize()?)?
        .to_string_lossy()
        .into_owned();
    let Some(log) = git(
        root,
        &[
            "log",
            "-1",
            "--format=%H%n%h%n%an%n%ae%n%aI%n%s",
            "--",
            &relative,
        ],
    ) else {
        return Ok(Value::Null);
    };
    let fields: Vec<_> = log.lines().collect();
    if fields.len() < 6 {
        return Ok(Value::Null);
    }
    let hash = fields[0];
    let (mut diff, truncated) = git_bounded(
        root,
        &[
            "show",
            "--format=",
            "--no-ext-diff",
            "--no-textconv",
            hash,
            "--",
            &relative,
        ],
        HISTORY_LIMIT,
    )
    .unwrap_or_default();
    if truncated {
        diff.push_str("\n[diff truncated at 200000 bytes]\n");
    }
    // Git blob paths are repository-relative even when scanning a nested crate.
    let prefix = git(root, &["rev-parse", "--show-prefix"]).unwrap_or_default();
    let blob_path = format!("{}{relative}", prefix.trim());
    let old = git_bounded(
        root,
        &["show", &format!("{hash}^:{blob_path}")],
        HISTORY_LIMIT,
    );
    let new = git_bounded(
        root,
        &["show", &format!("{hash}:{blob_path}")],
        HISTORY_LIMIT,
    );
    let remote =
        git(root, &["remote", "get-url", "origin"]).and_then(|s| commit_url(s.trim(), hash));
    let (old, old_truncated) = bounded_content(old);
    let (new, new_truncated) = bounded_content(new);
    Ok(
        json!({"hash":hash,"shortHash":fields[1],"remoteCommitUrl":remote,"authorName":fields[2],"authorEmail":fields[3],"date":fields[4],"subject":fields[5],"diff":diff,"truncated":truncated,"newContent":new,"oldContent":old,"newContentTruncated":new_truncated,"oldContentTruncated":old_truncated}),
    )
}

fn bounded_content(content: Option<(String, bool)>) -> (Option<String>, bool) {
    match content {
        Some((text, truncated)) => (Some(text), truncated),
        None => (None, false),
    }
}
fn commit_url(remote: &str, hash: &str) -> Option<String> {
    let normalized = if !remote.contains("://") {
        let (host, path) = remote.split_once(':')?;
        let host = host.rsplit('@').next()?;
        format!("https://{host}/{path}")
    } else {
        remote.to_owned()
    };
    let url = reqwest::Url::parse(&normalized).ok()?;
    if !["http", "https", "ssh"].contains(&url.scheme()) {
        return None;
    }
    let host = url.host_str()?;
    let kind = if host.contains("gitlab") {
        "-/commit"
    } else if host.contains("bitbucket") {
        "commits"
    } else {
        "commit"
    };
    let path = url.path().trim_end_matches('/').trim_end_matches(".git");
    if path.is_empty() {
        return None;
    }
    // A web link never contains an SSH scheme, credentials, query string, or fragment.
    Some(format!("https://{host}{path}/{kind}/{hash}"))
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn remote_links_normalize_transports_and_never_leak_credentials() {
        for remote in [
            "git@github.com:org/repo.git",
            "ssh://git@github.com/org/repo.git",
            "https://token:secret@github.com/org/repo.git?token=secret#fragment",
        ] {
            assert_eq!(
                commit_url(remote, "abc").as_deref(),
                Some("https://github.com/org/repo/commit/abc")
            );
        }
        assert_eq!(
            commit_url("git@gitlab.com:org/group/repo.git", "abc").as_deref(),
            Some("https://gitlab.com/org/group/repo/-/commit/abc")
        );
        assert_eq!(
            commit_url("https://bitbucket.org/org/repo.git", "abc").as_deref(),
            Some("https://bitbucket.org/org/repo/commits/abc")
        );
        assert!(commit_url("file:///tmp/repo", "abc").is_none());
    }
}
