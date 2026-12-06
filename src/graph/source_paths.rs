//! Deterministic, portable source-directory expansion. No shell or application code runs.
use std::{
    collections::BTreeSet,
    path::{Path, PathBuf},
};
pub fn glob_directories(pattern: &Path) -> Vec<PathBuf> {
    fn braces(pattern: &str) -> Vec<String> {
        if let Some(start) = pattern.find('{')
            && let Some(end) = pattern[start..].find('}').map(|i| i + start)
        {
            return pattern[start + 1..end]
                .split(',')
                .flat_map(|part| {
                    braces(&format!(
                        "{}{part}{}",
                        &pattern[..start],
                        &pattern[end + 1..]
                    ))
                })
                .collect();
        }
        vec![pattern.into()]
    }
    fn matches(pattern: &str, name: &str) -> bool {
        let p: Vec<_> = pattern.chars().collect();
        let n: Vec<_> = name.chars().collect();
        let mut row = vec![false; n.len() + 1];
        row[0] = true;
        for c in p {
            let mut next = vec![false; n.len() + 1];
            if c == '*' {
                next[0] = row[0];
            }
            for j in 1..=n.len() {
                next[j] = if c == '*' {
                    row[j] || next[j - 1]
                } else {
                    row[j - 1] && (c == '?' || c == n[j - 1])
                };
            }
            row = next;
        }
        row[n.len()]
    }
    let mut found = BTreeSet::new();
    for expanded in braces(&pattern.to_string_lossy()) {
        let path = Path::new(&expanded);
        let mut candidates = vec![if path.is_absolute() {
            PathBuf::from("/")
        } else {
            PathBuf::new()
        }];
        for part in path.components() {
            use std::path::Component;
            let Component::Normal(segment) = part else {
                if let Component::ParentDir = part {
                    candidates.clear();
                    break;
                }
                continue;
            };
            let pattern = segment.to_string_lossy();
            let mut next = vec![];
            for base in candidates {
                if pattern.contains(['*', '?']) {
                    if let Ok(entries) = std::fs::read_dir(if base.as_os_str().is_empty() {
                        Path::new(".")
                    } else {
                        &base
                    }) {
                        for entry in entries.flatten() {
                            if entry.path().is_dir()
                                && matches(&pattern, &entry.file_name().to_string_lossy())
                            {
                                next.push(entry.path());
                            }
                        }
                    }
                } else {
                    let path = base.join(segment);
                    if path.is_dir() {
                        next.push(path);
                    }
                }
            }
            candidates = next;
        }
        found.extend(candidates.into_iter().filter(|p| p.is_dir()));
    }
    found.into_iter().collect()
}

#[derive(Default)]
pub struct SourceDirectories {
    memo: std::collections::BTreeMap<(PathBuf, Vec<String>), Vec<String>>,
}
impl SourceDirectories {
    pub fn clear(&mut self) {
        self.memo.clear();
    }
    pub fn resolve(&mut self, root: &Path, patterns: &[&str]) -> Vec<String> {
        let key = (
            root.to_owned(),
            patterns.iter().map(|s| s.to_string()).collect(),
        );
        if let Some(cached) = self.memo.get(&key) {
            return cached.clone();
        }
        let mut resolved = BTreeSet::new();
        for pattern in patterns {
            for path in glob_directories(&root.join(pattern)) {
                if let Ok(real) = path.canonicalize()
                    && let Ok(base) = root.canonicalize()
                    && real.starts_with(&base)
                    && let Ok(relative) = path.strip_prefix(root)
                {
                    resolved.insert(relative.to_string_lossy().replace('\\', "/"));
                }
            }
        }
        let resolved: Vec<_> = resolved.into_iter().collect();
        self.memo.insert(key, resolved.clone());
        resolved
    }
    pub fn contains(root: &Path, directories: &[&str], file: &Path) -> bool {
        let Ok(relative) = file.strip_prefix(root) else {
            return false;
        };
        if relative
            .components()
            .any(|c| matches!(c, std::path::Component::ParentDir))
        {
            return false;
        }
        directories.iter().any(|dir| relative.starts_with(dir))
    }
    pub fn class_file_prefixes(&mut self, root: &Path, patterns: &[&str]) -> Vec<String> {
        let dirs = self.resolve(root, patterns);
        let mut out = vec![];
        for dir in dirs {
            if dir == "src" {
                out.push("src/http/handlers/".into());
            }
            out.push(format!("{dir}/"));
        }
        out
    }
}
#[derive(Default)]
pub struct ProjectFileIndex {
    memo: std::collections::BTreeMap<(PathBuf, Vec<String>), Vec<PathBuf>>,
}
impl ProjectFileIndex {
    pub fn clear(&mut self) {
        self.memo.clear();
    }
    pub fn find_file(&mut self, root: &Path, directories: &[&str], name: &str) -> Option<PathBuf> {
        fn walk(path: &Path, root: &Path, seen: &mut BTreeSet<PathBuf>, files: &mut Vec<PathBuf>) {
            let Ok(real) = path.canonicalize() else {
                return;
            };
            if !real.starts_with(root) || !seen.insert(real) {
                return;
            }
            let Ok(entries) = std::fs::read_dir(path) else {
                return;
            };
            let mut paths: Vec<_> = entries.flatten().map(|e| e.path()).collect();
            paths.sort();
            for p in paths {
                if p.is_dir() {
                    walk(&p, root, seen, files)
                } else if p.is_file() && p.canonicalize().is_ok_and(|p| p.starts_with(root)) {
                    files.push(p);
                }
            }
        }
        let key = (
            root.into(),
            directories.iter().map(|s| s.to_string()).collect(),
        );
        let files = self.memo.entry(key).or_insert_with(|| {
            let mut files = vec![];
            if let Ok(real) = root.canonicalize() {
                for dir in directories {
                    walk(&root.join(dir), &real, &mut BTreeSet::new(), &mut files);
                }
            }
            files
        });
        files
            .iter()
            .find(|p| p.file_name().is_some_and(|n| n == name))
            .cloned()
    }
}
#[derive(Debug, Clone)]
pub struct LocalPackage {
    pub namespace: String,
    pub directory: PathBuf,
    pub entry: PathBuf,
    pub dependencies: std::collections::BTreeMap<String, String>,
}
/// The selected Cargo package plus its declared in-project path dependencies.
/// Registry/git dependencies and unrelated workspace members are intentionally not loaded.
pub fn cargo_packages(root: &Path) -> Vec<LocalPackage> {
    use std::collections::BTreeMap;
    fn read(path: &Path) -> Option<toml::Value> {
        toml::from_str(&std::fs::read_to_string(path).ok()?).ok()
    }
    fn visit(
        project: &Path,
        directory: &Path,
        namespace: &str,
        out: &mut Vec<LocalPackage>,
        seen: &mut BTreeMap<PathBuf, String>,
        workspace: &toml::Value,
    ) -> Option<String> {
        let directory = directory.canonicalize().ok()?;
        if !directory.starts_with(project) {
            return None;
        }
        if let Some(namespace) = seen.get(&directory) {
            return Some(namespace.clone());
        }
        let cargo = read(&directory.join("Cargo.toml"))?;
        cargo.get("package")?;
        let namespace = if out.iter().any(|p| p.namespace == namespace) {
            format!(
                "{namespace}_{}",
                crate::digest(&directory.to_string_lossy())
            )
        } else {
            namespace.into()
        };
        let entry = directory.join(
            cargo
                .get("lib")
                .and_then(|v| v.get("path"))
                .and_then(toml::Value::as_str)
                .unwrap_or("src/lib.rs"),
        );
        if namespace != "crate" && !entry.is_file() {
            return None;
        }
        seen.insert(directory.clone(), namespace.clone());
        let index = out.len();
        out.push(LocalPackage {
            namespace: namespace.clone(),
            directory: directory.clone(),
            entry,
            dependencies: BTreeMap::new(),
        });
        for group in ["dependencies", "dev-dependencies"] {
            if let Some(deps) = cargo.get(group).and_then(toml::Value::as_table) {
                for (alias, declared) in deps {
                    let inherited =
                        declared.get("workspace").and_then(toml::Value::as_bool) == Some(true);
                    let value = if inherited {
                        workspace
                            .get("workspace")
                            .and_then(|w| w.get("dependencies"))
                            .and_then(|d| d.get(alias))
                            .unwrap_or(declared)
                    } else {
                        declared
                    };
                    let Some(path) = value.get("path").and_then(toml::Value::as_str) else {
                        continue;
                    };
                    let dependency = if inherited {
                        project.join(path)
                    } else {
                        directory.join(path)
                    };
                    if let Some(target) = visit(
                        project,
                        &dependency,
                        &alias.replace('-', "_"),
                        out,
                        seen,
                        workspace,
                    ) {
                        out[index]
                            .dependencies
                            .insert(alias.replace('-', "_"), target);
                    }
                }
            }
        }
        Some(namespace)
    }
    let Ok(project) = root.canonicalize() else {
        return vec![];
    };
    let Some(workspace) = read(&project.join("Cargo.toml")) else {
        return vec![];
    };
    let mut out = vec![];
    visit(
        &project,
        &project,
        "crate",
        &mut out,
        &mut BTreeMap::new(),
        &workspace,
    );
    out
}

/// Tokenize literal namespace/embed arguments without building a recursive AST.
/// Used only to extend input hashes; real view discovery still proves receivers.
pub(crate) fn literal_view_directories(source: &str) -> Vec<String> {
    use proc_macro2::{TokenStream, TokenTree};
    let Ok(tokens) = source.parse::<TokenStream>() else {
        return vec![];
    };
    let mut pending = vec![tokens];
    let mut out = vec![];
    while let Some(tokens) = pending.pop() {
        let tokens: Vec<_> = tokens.into_iter().collect();
        for (i, token) in tokens.iter().enumerate() {
            if let TokenTree::Group(group) = token {
                pending.push(group.stream());
            }
            let TokenTree::Ident(name) = token else {
                continue;
            };
            let group = if name == "namespace"
                && i > 0
                && matches!(&tokens[i-1],TokenTree::Punct(p) if p.as_char()=='.')
            {
                tokens.get(i + 1)
            } else if name == "embed"
                && matches!(tokens.get(i+1),Some(TokenTree::Punct(p)) if p.as_char()=='!')
            {
                tokens.get(i + 2)
            } else {
                None
            };
            if let Some(TokenTree::Group(group)) = group {
                let arguments: Vec<_> = group.stream().into_iter().collect();
                let literal = if name == "namespace" {
                    arguments.get(2)
                } else {
                    arguments.first()
                };
                if let Some(TokenTree::Literal(literal)) = literal
                    && let Ok(value) = syn::parse_str::<syn::LitStr>(&literal.to_string())
                {
                    out.push(value.value());
                }
            }
        }
    }
    out
}
