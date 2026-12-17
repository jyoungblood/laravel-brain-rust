mod actions;
mod brain;
mod brain_security;
mod delivery;
mod effects;
mod inventory;
mod macros;
mod metadata;
mod policies;
mod providers;
mod relationships;
mod resources;
mod routing;
mod validation;
mod views;
use super::graph::*;
use crate::Result;
use proc_macro2::Span;
use quote::ToTokens;
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::{Path, PathBuf},
};
use syn::{spanned::Spanned, visit::Visit, *};

#[derive(Clone, Default)]
struct Scope {
    imports: BTreeMap<String, Vec<String>>,
    glob: bool,
    globs: Vec<String>,
}
#[derive(Clone)]
struct Model {
    item: ItemStruct,
    module: String,
    file: String,
}
#[derive(Clone)]
struct Function {
    item: ItemFn,
    module: String,
    file: String,
}

pub struct Source {
    laravel_minor: Option<u32>,
    local_dependencies: BTreeMap<(String, String), String>,
    parsed_files: BTreeMap<PathBuf, syn::File>,
    cache_operations: bool,
    outgoing_http: bool,
    transactions: bool,
    job_groups: bool,
    dispatch_helpers: BTreeSet<String>,
    files: BTreeMap<String, String>,
    extern_crates: BTreeSet<String>,
    items: Vec<(Item, String, String)>,
    scopes: BTreeMap<String, Scope>,
    models: BTreeMap<String, Model>,
    functions: BTreeMap<String, Function>,
    other_types: BTreeSet<String>,
    aliases: BTreeMap<String, (String, String)>,
    root: PathBuf,
    crate_name: String,
}

fn location(file: &str, span: Span) -> Location {
    Location {
        file: file.into(),
        line: span.start().line,
        column: span.start().column + 1,
    }
}
fn check_nesting(content: &str) -> Result<()> {
    let mut content = content.trim_start_matches('\u{feff}');
    if content.starts_with("#!") && !content.starts_with("#![") {
        content = content.split_once('\n').map_or("", |(_, rest)| rest);
    }
    // proc_macro2 lexes delimiters with an explicit stack, respecting strings and
    // comments. Drain groups iteratively too, before allowing syn's recursive AST.
    let Ok(tokens) = content.parse::<proc_macro2::TokenStream>() else {
        return Ok(());
    };
    let mut pending = vec![(tokens.into_iter(), 0usize)];
    let mut max_depth = 0;
    while let Some((items, depth)) = pending.last_mut() {
        match items.next() {
            Some(proc_macro2::TokenTree::Group(group)) => {
                let next = *depth + 1;
                max_depth = max_depth.max(next);
                pending.push((group.stream().into_iter(), next));
            }
            Some(_) => {}
            None => {
                pending.pop();
            }
        }
    }
    if max_depth > 512 {
        Err(
            "Source nesting exceeds the supported 512 delimiter levels; previous snapshot retained"
                .into(),
        )
    } else {
        Ok(())
    }
}
fn path_string(path: &syn::Path) -> String {
    path.segments
        .iter()
        .map(|s| s.ident.to_string())
        .collect::<Vec<_>>()
        .join("::")
}
fn has_cfg(attrs: &[Attribute]) -> bool {
    attrs
        .iter()
        .any(|a| a.path().is_ident("cfg") || a.path().is_ident("cfg_attr"))
}
fn attr_name(attr: &Attribute) -> String {
    path_string(attr.path())
}
fn conditional(graph: &mut Graph, file: &str, span: Span, subject: &str) {
    graph.notice(
        "conditional_source",
        subject,
        "Conditional source is not evaluated or asserted active by this syntax collector.",
        Some(location(file, span)),
    );
}
fn pairs(attr: &Attribute) -> std::result::Result<BTreeMap<String, String>, syn::Error> {
    let mut values = BTreeMap::new();
    if matches!(attr.meta, Meta::Path(_)) {
        return Ok(values);
    }
    attr.parse_nested_meta(|meta| {
        let key = meta
            .path
            .get_ident()
            .ok_or_else(|| meta.error("expected an identifier"))?
            .to_string();
        let value = if meta.input.peek(Token![=]) {
            let expr: Expr = meta.value()?.parse()?;
            match expr {
                Expr::Lit(ExprLit {
                    lit: Lit::Str(s), ..
                }) => s.value(),
                other => other.to_token_stream().to_string(),
            }
        } else {
            "true".into()
        };
        if values.insert(key, value).is_some() {
            return Err(meta.error("duplicate key"));
        }
        Ok(())
    })?;
    Ok(values)
}
fn import_tree(tree: &UseTree, prefix: &str, scope: &mut Scope) {
    match tree {
        UseTree::Path(p) => import_tree(&p.tree, &format!("{prefix}{}::", p.ident), scope),
        UseTree::Name(n) => {
            let (alias, target) = if n.ident == "self" {
                let target = prefix.trim_end_matches("::");
                (
                    target.rsplit("::").next().unwrap_or(target).to_string(),
                    target.to_string(),
                )
            } else {
                (n.ident.to_string(), format!("{prefix}{}", n.ident))
            };
            scope.imports.entry(alias).or_default().push(target);
        }
        UseTree::Rename(r) => {
            scope
                .imports
                .entry(r.rename.to_string())
                .or_default()
                .push(format!("{prefix}{}", r.ident));
        }
        UseTree::Group(g) => {
            for item in &g.items {
                import_tree(item, prefix, scope);
            }
        }
        UseTree::Glob(_) => {
            scope.glob = true;
            scope.globs.push(prefix.trim_end_matches("::").into());
            // Explicit exports shared by Laravel Rust 0.2 through 0.4.
            if prefix == "laravel::prelude::" {
                for (module, names) in [
                    ("auth", &["Authenticated", "Authorizable"][..]),
                    (
                        "http",
                        &[
                            "IntoResponse",
                            "Json",
                            "Query",
                            "Redirect",
                            "Request",
                            "Response",
                            "StatusCode",
                            "redirect",
                        ][..],
                    ),
                    ("routing", &["Params", "Router"][..]),
                    ("container", &["Inject"][..]),
                    ("foundation", &["Application"][..]),
                    ("validation", &["Valid"][..]),
                    ("view", &["data", "view"][..]),
                ] {
                    for name in names {
                        scope
                            .imports
                            .entry((*name).into())
                            .or_default()
                            .push(format!("laravel::{module}::{name}"));
                    }
                }
            }
        }
    }
}

impl Source {
    pub fn read(root: &Path, entry: &str, crate_name: &str, graph: &mut Graph) -> Result<Self> {
        let manifest: toml::Value = toml::from_str(&fs::read_to_string(root.join("Cargo.toml"))?)?;
        let mut extern_crates: BTreeSet<String> = ["std", "core", "alloc", "laravel"]
            .map(str::to_owned)
            .into_iter()
            .collect();
        for group in ["dependencies", "dev-dependencies"] {
            if let Some(deps) = manifest.get(group).and_then(|v| v.as_table()) {
                extern_crates.extend(deps.keys().map(|k| k.replace('-', "_")));
            }
        }
        let packages = crate::graph::source_paths::cargo_packages(root);
        let local_dependencies = packages
            .iter()
            .flat_map(|package| {
                package.dependencies.iter().map(|(alias, target)| {
                    ((package.namespace.clone(), alias.clone()), target.clone())
                })
            })
            .collect();
        // Use the application's declared minor, independent of the provider
        // compiled into Brain. Never invoke Cargo on a scanned project.
        let laravel_minor = ["dependencies", "dev-dependencies"]
            .into_iter()
            .find_map(|group| {
                manifest
                    .get(group)?
                    .as_table()?
                    .iter()
                    .find_map(|(name, dep)| {
                        if dep
                            .get("package")
                            .and_then(toml::Value::as_str)
                            .unwrap_or(name)
                            != "laravel-rust"
                        {
                            return None;
                        }
                        let version = dep.get("version").unwrap_or(dep).as_str()?;
                        version
                            .trim_start_matches(['=', '^', '~', ' '])
                            .strip_prefix("0.")?
                            .split('.')
                            .next()?
                            .parse()
                            .ok()
                    })
            });
        let mut source = Self {
            laravel_minor,
            local_dependencies,
            parsed_files: BTreeMap::new(),
            dispatch_helpers: manifest
                .get("package")
                .and_then(|p| p.get("metadata"))
                .and_then(|m| m.get("laravel-brain"))
                .and_then(|b| {
                    b.get("dispatch-helpers")
                        .or_else(|| b.get("dispatch_helpers"))
                })
                .and_then(toml::Value::as_array)
                .map(|a| {
                    a.iter()
                        .filter_map(|v| v.as_str().map(str::to_owned))
                        .collect()
                })
                .unwrap_or_default(),
            job_groups: manifest
                .get("package")
                .and_then(|p| p.get("metadata"))
                .and_then(|m| m.get("laravel-brain"))
                .and_then(|b| b.get("job-groups").or_else(|| b.get("job_groups")))
                .and_then(|c| c.get("enabled"))
                .and_then(toml::Value::as_bool)
                .unwrap_or(true),
            transactions: manifest
                .get("package")
                .and_then(|p| p.get("metadata"))
                .and_then(|m| m.get("laravel-brain"))
                .and_then(|b| b.get("transactions"))
                .and_then(|c| c.get("enabled"))
                .and_then(toml::Value::as_bool)
                .unwrap_or(true),
            outgoing_http: manifest
                .get("package")
                .and_then(|p| p.get("metadata"))
                .and_then(|m| m.get("laravel-brain"))
                .and_then(|b| b.get("outgoing-http").or_else(|| b.get("outgoing_http")))
                .and_then(|c| c.get("enabled"))
                .is_none_or(|v| v.as_bool().unwrap_or(v.as_integer() != Some(0))),
            cache_operations: manifest
                .get("package")
                .and_then(|p| p.get("metadata"))
                .and_then(|m| m.get("laravel-brain"))
                .and_then(|b| {
                    b.get("cache-operations")
                        .or_else(|| b.get("cache_operations"))
                })
                .and_then(|c| c.get("enabled"))
                .is_none_or(|v| v.as_bool().unwrap_or(v.as_integer() != Some(0))),
            files: crate::source_fingerprints(root)?,
            extern_crates,
            items: vec![],
            scopes: BTreeMap::new(),
            models: BTreeMap::new(),
            functions: BTreeMap::new(),
            other_types: BTreeSet::new(),
            aliases: BTreeMap::new(),
            root: root.canonicalize()?,
            crate_name: crate_name.into(),
        };
        source.load_file(
            &root.join(entry),
            "crate",
            root.join(entry)
                .parent()
                .ok_or("Source entry has no parent")?,
            graph,
            &mut BTreeSet::new(),
        )?;
        for package in packages.iter().filter(|p| p.namespace != "crate") {
            source.load_file(
                &package.entry,
                &package.namespace,
                package
                    .entry
                    .parent()
                    .ok_or("Dependency library has no parent")?,
                graph,
                &mut BTreeSet::new(),
            )?;
        }
        Ok(source)
    }
    pub fn parsed_file_count(&self) -> usize {
        self.parsed_files.len()
    }

    fn load_file(
        &mut self,
        path: &Path,
        module: &str,
        module_dir: &Path,
        graph: &mut Graph,
        stack: &mut BTreeSet<PathBuf>,
    ) -> Result<()> {
        let canonical = path
            .canonicalize()
            .map_err(|e| format!("Cannot read source module {}: {e}", path.display()))?;
        if !canonical.starts_with(&self.root) {
            return Err("Source module escapes selected project".into());
        }
        if !stack.insert(canonical.clone()) {
            return Err("Cyclic module file inclusion".into());
        }
        let file = canonical
            .strip_prefix(&self.root)?
            .to_string_lossy()
            .replace('\\', "/");
        let parsed = if let Some(parsed) = self.parsed_files.get(&canonical) {
            parsed.clone()
        } else {
            let content = fs::read_to_string(&canonical)?;
            check_nesting(&content).map_err(|e| format!("{}: {e}", canonical.display()))?;
            let parsed = syn::parse_file(&content)
                .map_err(|e| format!("Rust syntax error in {file}: {e}"))?;
            self.parsed_files.insert(canonical.clone(), parsed.clone());
            parsed
        };
        self.load_items(&parsed.items, module, &file, module_dir, graph, stack)?;
        stack.remove(&canonical);
        Ok(())
    }

    fn load_items(
        &mut self,
        items: &[Item],
        module: &str,
        file: &str,
        module_dir: &Path,
        graph: &mut Graph,
        stack: &mut BTreeSet<PathBuf>,
    ) -> Result<()> {
        let mut scope = Scope::default();
        for item in items {
            if let Item::Use(u) = item {
                if has_cfg(&u.attrs) {
                    conditional(graph, file, u.span(), module);
                    // Conditional imports poison their binding so another declaration cannot win by accident.
                    let mut conditional_scope = Scope::default();
                    import_tree(&u.tree, "", &mut conditional_scope);
                    for name in conditional_scope.imports.keys() {
                        scope
                            .imports
                            .entry(name.clone())
                            .or_default()
                            .push("<conditional>".into());
                    }
                    scope.glob |= conditional_scope.glob;
                } else {
                    import_tree(&u.tree, "", &mut scope);
                }
            }
        }
        let mut explicit = Scope::default();
        for item in items {
            if let Item::Use(u) = item
                && !has_cfg(&u.attrs)
            {
                let mut s = Scope::default();
                import_tree(&u.tree, "", &mut s);
                if !s.glob {
                    for (k, v) in s.imports {
                        explicit.imports.entry(k).or_default().extend(v);
                    }
                }
            }
        }
        for (key, value) in explicit.imports {
            if !scope
                .imports
                .get(&key)
                .is_some_and(|v| v.iter().any(|p| p == "<conditional>"))
            {
                scope.imports.insert(key, value);
            }
        }
        // Local declarations take precedence over prelude glob exports.
        if scope.globs.iter().any(|g| g == "laravel::prelude") {
            for item in items {
                let name = match item {
                    Item::Struct(t) => Some(t.ident.to_string()),
                    Item::Enum(t) => Some(t.ident.to_string()),
                    Item::Type(t) => Some(t.ident.to_string()),
                    _ => None,
                };
                if let Some(name) = name {
                    scope.imports.remove(&name);
                }
            }
        }
        self.scopes.insert(module.into(), scope);
        for item in items {
            self.items.push((item.clone(), module.into(), file.into()));
            match item {
                Item::Mod(m) => {
                    let name = format!("{module}::{}", m.ident);
                    if has_cfg(&m.attrs) {
                        conditional(graph, file, m.span(), &name);
                        continue;
                    }
                    if let Some(attr) = m.attrs.iter().find(|a| a.path().is_ident("path")) {
                        if let Meta::NameValue(nv) = &attr.meta
                            && let Expr::Lit(ExprLit {
                                lit: Lit::Str(path),
                                ..
                            }) = &nv.value
                            && m.content.is_none()
                        {
                            let target = module_dir.join(path.value());
                            self.load_file(
                                &target,
                                &name,
                                target.parent().ok_or("Module path has no parent")?,
                                graph,
                                stack,
                            )?;
                        } else {
                            graph.notice(
                                "unsupported_module_path",
                                &name,
                                "Only literal paths on external modules are supported.",
                                Some(location(file, m.span())),
                            );
                        }
                        continue;
                    }
                    let dir = module_dir.join(m.ident.to_string());
                    if let Some((_, items)) = &m.content {
                        self.load_items(items, &name, file, &dir, graph, stack)?;
                    } else {
                        let flat = module_dir.join(format!("{}.rs", m.ident));
                        let nested = dir.join("mod.rs");
                        if flat.exists() && nested.exists() {
                            return Err(format!("Ambiguous module files for {name}").into());
                        }
                        self.load_file(
                            if flat.exists() { &flat } else { &nested },
                            &name,
                            &dir,
                            graph,
                            stack,
                        )?;
                    }
                }
                Item::Struct(s) => {
                    let name = format!("{module}::{}", s.ident);
                    if has_cfg(&s.attrs) {
                        conditional(graph, file, s.span(), &name);
                        self.other_types.insert(name);
                        continue;
                    }
                    if s.attrs.iter().any(|a| self.is_model_attr(module, a)) {
                        self.models.insert(
                            name,
                            Model {
                                item: s.clone(),
                                module: module.into(),
                                file: file.into(),
                            },
                        );
                    } else {
                        self.other_types.insert(name);
                    }
                }
                Item::Type(t) => {
                    self.other_types.insert(format!("{module}::{}", t.ident));
                    if !has_cfg(&t.attrs)
                        && t.generics.params.is_empty()
                        && let Type::Path(p) = t.ty.as_ref()
                    {
                        self.aliases.insert(
                            format!("{module}::{}", t.ident),
                            (module.into(), path_string(&p.path)),
                        );
                    } else {
                        graph.notice(
                            "unsupported_type_alias",
                            &format!("{module}::{}", t.ident),
                            "Conditional or generic alias is unresolved.",
                            Some(location(file, t.span())),
                        );
                    }
                }
                Item::Enum(e) => {
                    self.other_types.insert(format!("{module}::{}", e.ident));
                }
                Item::Fn(f) => {
                    let name = format!("{module}::{}", f.sig.ident);
                    if has_cfg(&f.attrs) {
                        conditional(graph, file, f.span(), &name);
                        continue;
                    }
                    self.functions.insert(
                        name,
                        Function {
                            item: f.clone(),
                            module: module.into(),
                            file: file.into(),
                        },
                    );
                }
                Item::Macro(m) if m.ident.is_some() && m.mac.path.is_ident("macro_rules") => {}
                Item::Macro(m) => graph.notice(
                    "unsupported_macro",
                    &path_string(&m.mac.path),
                    "Item macro output is not expanded.",
                    Some(location(file, m.span())),
                ),
                _ => {}
            }
        }
        Ok(())
    }

    fn normalize_path(&self, module: &str, path: &str) -> String {
        let crate_root = module.split("::").next().unwrap_or("crate");
        if path == "crate" {
            return crate_root.into();
        }
        if let Some(tail) = path.strip_prefix("crate::") {
            return format!("{crate_root}::{tail}");
        }
        let (head, tail) = path.split_once("::").unwrap_or((path, ""));
        if let Some(target) = self
            .local_dependencies
            .get(&(crate_root.to_owned(), head.to_owned()))
        {
            return if tail.is_empty() {
                target.clone()
            } else {
                format!("{target}::{tail}")
            };
        }
        if head == crate_root {
            return path.into();
        }
        if let Some(rest) = path.strip_prefix("self::") {
            return format!("{module}::{rest}");
        }
        if path.starts_with("super::") {
            let mut owner = module;
            let mut tail = path;
            while let Some(rest) = tail.strip_prefix("super::") {
                let Some((parent, _)) = owner.rsplit_once("::") else {
                    return "<invalid-parent>".into();
                };
                owner = parent;
                tail = rest;
            }
            return format!("{owner}::{tail}");
        }
        if self
            .extern_crates
            .contains(path.split("::").next().unwrap_or(""))
        {
            return path.into();
        }
        format!("{module}::{path}")
    }

    /// Resolve scoped imports, local globs and aliases without global name guessing.
    fn resolve(&self, module: &str, path: &str) -> Option<String> {
        self.resolve_bounded(module, path, &mut 256)
    }
    fn declared(&self, path: &str) -> bool {
        self.functions.contains_key(path)
            || self.models.contains_key(path)
            || self.other_types.contains(path)
            || self.scopes.contains_key(path)
            || self
                .items
                .iter()
                .any(|(i, m, _)| matches!(i,Item::Trait(t) if format!("{m}::{}",t.ident)==path))
    }
    fn resolve_bounded(&self, module: &str, path: &str, budget: &mut usize) -> Option<String> {
        if *budget == 0 {
            return None;
        }
        *budget -= 1;
        let mut current = self.normalize_path(module, path);
        let mut seen = BTreeSet::new();
        for _ in 0..32 {
            if !seen.insert(current.clone()) {
                return None;
            }
            let segments: Vec<_> = current.split("::").collect();
            let mut changed = false;
            for i in 1..segments.len() {
                let owner = segments[..i].join("::");
                let prefix = segments[..=i].join("::");
                if let Some((module, target)) = self.aliases.get(&prefix) {
                    let target = self.normalize_path(module, target);
                    let tail = segments[i + 1..].join("::");
                    current = if tail.is_empty() {
                        target
                    } else {
                        format!("{target}::{tail}")
                    };
                    changed = true;
                    break;
                }
                let Some(scope) = self.scopes.get(&owner) else {
                    continue;
                };
                let direct = segments[..=i].join("::");
                if !scope.imports.contains_key(segments[i]) && !self.declared(&direct) {
                    let mut candidates = BTreeSet::new();
                    for glob in &scope.globs {
                        let root = self.normalize_path(&owner, glob);
                        if !self.scopes.contains_key(&root) {
                            continue;
                        }
                        let candidate = format!("{root}::{}", segments[i]);
                        if let Some(candidate) = self.resolve_bounded(&owner, &candidate, budget)
                            && self.declared(&candidate)
                        {
                            candidates.insert(candidate);
                        }
                    }
                    if candidates.len() > 1 {
                        return None;
                    }
                    if let Some(candidate) = candidates.into_iter().next() {
                        let tail = segments[i + 1..].join("::");
                        current = if tail.is_empty() {
                            candidate
                        } else {
                            format!("{candidate}::{tail}")
                        };
                        changed = true;
                        break;
                    }
                }
                if let Some(targets) = scope.imports.get(segments[i]) {
                    if targets.len() != 1 || targets[0] == "<conditional>" {
                        return None;
                    }
                    let target = self.normalize_path(&owner, &targets[0]);
                    let tail = segments[i + 1..].join("::");
                    current = if tail.is_empty() {
                        target
                    } else {
                        format!("{target}::{tail}")
                    };
                    changed = true;
                    break;
                }
            }
            if !changed {
                return Some(current);
            }
        }
        None
    }

    fn is_model_attr(&self, module: &str, attr: &Attribute) -> bool {
        self.resolve(module, &attr_name(attr)).as_deref() == Some("laravel::model::model")
    }

    pub fn add_models(&self, graph: &mut Graph) {
        for (symbol, model) in &self.models {
            let id = format!("model:{symbol}");
            let table = model
                .item
                .attrs
                .iter()
                .find(|a| self.is_model_attr(&model.module, a))
                .and_then(|a| pairs(a).ok())
                .and_then(|p| p.get("table").cloned())
                .map(|value| DeclaredValue {
                    value,
                    origin: "explicit".into(),
                })
                .or_else(|| {
                    Some(DeclaredValue {
                        value: conventional_table(&model.item.ident.to_string()),
                        origin: self.laravel_minor.map_or_else(
                            || "laravel-rust-convention".into(),
                            |minor| format!("laravel-rust-0.{minor}-convention"),
                        ),
                    })
                });
            if table.is_none() {
                graph.notice(
                    "unknown_table",
                    symbol,
                    "Convention-derived table names are not inferred yet.",
                    Some(location(&model.file, model.item.span())),
                );
            }
            let mut fields = Vec::new();
            for field in &model.item.fields {
                let Some(name) = &field.ident else {
                    continue;
                };
                let subject = format!("{symbol}::{name}");
                if has_cfg(&field.attrs) {
                    conditional(graph, &model.file, field.span(), &subject);
                    continue;
                }
                let rel = field.attrs.iter().find(|a| {
                    let name = attr_name(a);
                    name.starts_with("belongs_to")
                        || name.starts_with("has_")
                        || name.starts_with("morph")
                });
                fields.push(super::graph::Field {
                    name: name.to_string(),
                    rust_type: field.ty.to_token_stream().to_string(),
                    location: location(&model.file, field.span()),
                    relationship: rel.map(attr_name),
                });
                if let Some(attr) = rel {
                    self.add_relationship(symbol, model, field, attr, graph);
                }
            }
            graph.nodes.push(Node {
                id,
                kind: "model".into(),
                label: model.item.ident.to_string(),
                symbol: Some(symbol.clone()),
                location: Some(location(&model.file, model.item.span())),
                fields,
                table,
                route: None,
            });
        }
        self.add_builder_relationships(graph);
    }

    fn add_relationship(
        &self,
        symbol: &str,
        model: &Model,
        field: &syn::Field,
        attr: &Attribute,
        graph: &mut Graph,
    ) {
        let kind = attr_name(attr);
        let field_name = field.ident.as_ref().unwrap().to_string();
        let subject = format!("{symbol}::{field_name}");
        let loc = location(&model.file, attr.span());
        let expected_wrapper = match kind.as_str() {
            "belongs_to" => "BelongsTo",
            "has_one" => "HasOne",
            "has_many" => "HasMany",
            "belongs_to_many" => "BelongsToMany",
            "has_many_through" => "HasManyThrough",
            "has_one_through" => "HasOneThrough",
            "morph_many" => "MorphMany",
            "morph_one" => "MorphOne",
            "morph_to" => "MorphTo",
            "morph_to_many" => "MorphToMany",
            "morphed_by_many" => "MorphedByMany",
            _ => {
                graph.notice(
                    "unsupported_relationship",
                    &subject,
                    &format!("{kind} is inventoried but has no relationship edge."),
                    Some(loc),
                );
                return;
            }
        };
        let Type::Path(wrapper) = &field.ty else {
            graph.notice(
                "unresolved_relationship",
                &subject,
                "Expected a typed relationship wrapper.",
                Some(loc),
            );
            return;
        };
        if wrapper.qself.is_some()
            || self
                .resolve(&model.module, &path_string(&wrapper.path))
                .as_deref()
                != Some(&format!("laravel::model::{expected_wrapper}"))
        {
            graph.notice(
                "unresolved_relationship",
                &subject,
                "Relationship wrapper could not be resolved to Laravel.",
                Some(loc),
            );
            return;
        }
        let Some(mut target) = first_type(&wrapper.path) else {
            graph.notice(
                "unresolved_relationship",
                &subject,
                "Expected one target type.",
                Some(loc),
            );
            return;
        };
        let mut optional = false;
        if let Type::Path(p) = target
            && path_string(&p.path) == "Option"
            && !self
                .other_types
                .contains(&format!("{}::Option", model.module))
            && !self.scopes[&model.module].imports.contains_key("Option")
        {
            optional = true;
            let Some(inner) = single_type(&p.path) else {
                return;
            };
            target = inner;
        }
        let Type::Path(target) = target else {
            graph.notice(
                "unresolved_relationship",
                &subject,
                "Target is not a supported named type.",
                Some(loc),
            );
            return;
        };
        let resolved = if target.qself.is_none()
            && target
                .path
                .segments
                .iter()
                .all(|s| matches!(s.arguments, PathArguments::None))
        {
            self.resolve(&model.module, &path_string(&target.path))
        } else {
            None
        };
        let targets: Vec<String> = if kind == "morph_to" {
            resolved
                .as_ref()
                .and_then(|symbol| {
                    self.items.iter().find_map(|(item, module, _)| {
                        if let Item::Enum(en) = item
                            && format!("{module}::{}", en.ident) == *symbol
                            && en.attrs.iter().any(|a| {
                                self.resolve(module, &attr_name(a)).as_deref()
                                    == Some("laravel::model::morph")
                            })
                        {
                            Some(
                                en.variants
                                    .iter()
                                    .filter(|v| !has_cfg(&v.attrs))
                                    .filter_map(|v| {
                                        let field = v.fields.iter().next()?;
                                        brain::type_path(&field.ty)
                                            .and_then(|p| self.resolve(module, &p))
                                            .filter(|p| self.models.contains_key(p))
                                    })
                                    .collect(),
                            )
                        } else {
                            None
                        }
                    })
                })
                .unwrap_or_default()
        } else {
            resolved
                .filter(|s| self.models.contains_key(s))
                .into_iter()
                .collect()
        };
        if targets.is_empty() {
            graph.notice(
                "unresolved_relationship",
                &subject,
                "Relationship target or polymorphic enum is unavailable in the scanned source.",
                Some(loc),
            );
            return;
        }
        let mut values = BTreeMap::new();
        if let Meta::List(list) = &attr.meta {
            use syn::parse::Parser;
            let arguments = syn::punctuated::Punctuated::<Expr, Token![,]>::parse_terminated
                .parse2(list.tokens.clone());
            if let Ok(arguments) = arguments {
                for arg in arguments {
                    if let Expr::Assign(assign) = arg
                        && let (
                            Expr::Path(key),
                            Expr::Lit(ExprLit {
                                lit: Lit::Str(value),
                                ..
                            }),
                        ) = (assign.left.as_ref(), assign.right.as_ref())
                    {
                        values.insert(path_string(&key.path), value.value());
                    }
                }
            }
        }
        let keys = values
            .into_iter()
            .map(|(k, value)| {
                (
                    k,
                    DeclaredValue {
                        value,
                        origin: "explicit".into(),
                    },
                )
            })
            .collect::<BTreeMap<_, _>>();
        if keys.len() != 2 {
            graph.notice("unknown_relationship_keys", &subject, "Unspecified relationship keys remain unknown; framework conventions are not inferred.", Some(loc.clone()));
        }
        for resolved in targets {
            graph.edges.push(Edge {
                id: if kind == "morph_to" {
                    format!("relationship:{subject}:{resolved}")
                } else {
                    format!("relationship:{subject}")
                },
                from: format!("model:{symbol}"),
                to: format!("model:{resolved}"),
                kind: kind.clone(),
                field: Some(field_name.clone()),
                keys: keys.clone(),
                cardinality: Some(
                    if expected_wrapper.contains("Many") {
                        "many"
                    } else if optional {
                        "zero_or_one"
                    } else {
                        "one"
                    }
                    .into(),
                ),
                evidence: vec![Evidence {
                    kind: "source_declaration".into(),
                    rule: "laravel-0.2/relationship-attribute-and-wrapper/v1".into(),
                    location: Some(loc.clone()),
                    pointer: None,
                }],
            });
        }
    }

    pub fn add_handler(&self, reported: &str, id: &str, graph: &mut Graph) {
        let symbol = reported
            .strip_prefix(&format!("{}::", self.crate_name))
            .map(|tail| format!("crate::{tail}"));
        let function = symbol.as_ref().and_then(|s| self.functions.get(s));
        graph.nodes.push(Node {
            id: id.into(),
            kind: "handler".into(),
            label: reported.into(),
            symbol: symbol.clone(),
            location: function.map(|f| location(&f.file, f.item.sig.span())),
            fields: vec![],
            table: None,
            route: None,
        });
        let Some(function) = function else {
            graph.notice("unresolved_handler", reported, "Registered target is a closure, generated symbol, external handler, or unavailable source. No source reference is inferred.", None);
            return;
        };
        let mut paths = SignaturePaths(Vec::new());
        for input in &function.item.sig.inputs {
            if let FnArg::Typed(arg) = input {
                paths.visit_type(&arg.ty);
            }
        }
        if let ReturnType::Type(_, ty) = &function.item.sig.output {
            paths.visit_type(ty);
        }
        let generics: BTreeSet<_> = function
            .item
            .sig
            .generics
            .type_params()
            .map(|p| p.ident.to_string())
            .collect();
        let mut used = BTreeSet::new();
        for path in paths.0 {
            let name = path_string(&path.path);
            let loc = location(&function.file, path.span());
            if path.qself.is_some() || generics.contains(name.split("::").next().unwrap_or("")) {
                graph.notice(
                    "unresolved_type",
                    reported,
                    &format!("Generic or associated type {name} is not resolved."),
                    Some(loc),
                );
                continue;
            }
            let resolved = self.resolve(&function.module, &name);
            if let Some(target) = resolved.as_ref().filter(|s| self.models.contains_key(*s)) {
                if !used.insert(target.clone()) {
                    continue;
                }
                graph.edges.push(Edge {
                    id: format!("type_reference:{id}:{target}"),
                    from: id.into(),
                    to: format!("model:{target}"),
                    kind: "type_reference".into(),
                    field: None,
                    keys: BTreeMap::new(),
                    cardinality: None,
                    evidence: vec![Evidence {
                        kind: "source_reference".into(),
                        rule: "rust/handler-signature-type/v1".into(),
                        location: Some(loc),
                        pointer: None,
                    }],
                });
            } else if (resolved.is_none()
                || self.models.values().any(|m| m.item.ident == name)
                || self.scopes[&function.module].glob)
                && ![
                    "String", "str", "Option", "Result", "Vec", "i64", "u64", "bool", "usize",
                ]
                .contains(&name.as_str())
            {
                graph.notice(
                    "unresolved_type",
                    reported,
                    &format!("Signature type {name} does not resolve to a known model."),
                    Some(loc),
                );
            }
        }
        graph.notice("handler_body_not_analyzed", reported, "Only signature type references are extracted. Calls, local references, macros and trait dispatch in the body are not analyzed; a type reference does not imply a query.", Some(location(&function.file, function.item.sig.span())));
    }
}

fn single_type(path: &syn::Path) -> Option<&Type> {
    let PathArguments::AngleBracketed(args) = &path.segments.last()?.arguments else {
        return None;
    };
    if args.args.len() != 1 {
        return None;
    }
    match args.args.first()? {
        GenericArgument::Type(t) => Some(t),
        _ => None,
    }
}
struct SignaturePaths(Vec<TypePath>);
impl<'ast> Visit<'ast> for SignaturePaths {
    fn visit_type_path(&mut self, path: &'ast TypePath) {
        self.0.push(path.clone());
        syn::visit::visit_type_path(self, path);
    }
}

fn first_type(path: &syn::Path) -> Option<&Type> {
    let PathArguments::AngleBracketed(args) = &path.segments.last()?.arguments else {
        return None;
    };
    args.args.iter().find_map(|a| {
        if let GenericArgument::Type(t) = a {
            Some(t)
        } else {
            None
        }
    })
}
fn snake(name: &str) -> String {
    name.chars()
        .enumerate()
        .flat_map(|(i, c)| {
            let mut s = String::new();
            if i > 0 && c.is_uppercase() {
                s.push('_');
            }
            s.extend(c.to_lowercase());
            s.chars().collect::<Vec<_>>()
        })
        .collect()
}
fn conventional_table(name: &str) -> String {
    let s = snake(name);
    if let Some((stem, word)) = s.rsplit_once('_') {
        format!("{stem}_{}", pluralizer::pluralize(word, 2, false))
    } else {
        pluralizer::pluralize(&s, 2, false)
    }
}
