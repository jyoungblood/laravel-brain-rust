//! Jinja's literal view references, followed without rendering templates or running callbacks.
use super::*;
use super::{brain::type_path, effects::literal};
use crate::graph::Graph;
use serde_json::{Value, json};
pub(super) fn file_for(name: &str) -> String {
    let (prefix, name) = name
        .split_once("::")
        .map(|(namespace, name)| (format!("vendor/{namespace}/"), name))
        .unwrap_or_else(|| (String::new(), name));
    let path = if name.ends_with(".html") {
        name.to_owned()
    } else {
        format!("{}.html", name.replace('.', "/"))
    };
    format!("resources/views/{prefix}{path}")
}
fn references(source: &str) -> Vec<(String, Option<String>)> {
    let mut rest = source;
    let mut raw = false;
    let mut refs = vec![];
    while let Some(start) = rest.find('{') {
        rest = &rest[start..];
        if rest.starts_with("{#") {
            if let Some(end) = rest.find("#}") {
                rest = &rest[end + 2..];
                continue;
            } else {
                break;
            }
        }
        if !rest.starts_with("{%") {
            rest = &rest[1..];
            continue;
        }
        let Some(end) = rest.find("%}") else {
            break;
        };
        let tag = rest[2..end].trim().trim_matches('-').trim();
        rest = &rest[end + 2..];
        if tag == "raw" {
            raw = true;
            continue;
        }
        if tag == "endraw" {
            raw = false;
            continue;
        }
        if raw {
            continue;
        }
        let mut words = tag.splitn(2, char::is_whitespace);
        let kind = words.next().unwrap_or("");
        if !["include", "extends", "import", "from"].contains(&kind) {
            continue;
        }
        let expression = words.next().unwrap_or("").trim();
        if expression.starts_with('[') {
            let Some(end) = expression.find(']') else {
                refs.push((kind.into(), None));
                continue;
            };
            let mut list = &expression[1..end];
            let mut names = vec![];
            let mut valid = true;
            while !list.trim().is_empty() {
                list = list.trim_start();
                let Some(quote) = list.chars().next().filter(|c| *c == '\'' || *c == '"') else {
                    valid = false;
                    break;
                };
                let Some(end) = list[1..].find(quote) else {
                    valid = false;
                    break;
                };
                names.push(list[1..end + 1].to_string());
                list = list[end + 2..].trim_start();
                if list.is_empty() {
                    break;
                }
                if !list.starts_with(',') {
                    valid = false;
                    break;
                }
                list = &list[1..];
            }
            if valid {
                refs.extend(names.into_iter().map(|name| (kind.to_string(), Some(name))));
            } else {
                refs.push((kind.into(), None));
            }
            continue;
        }
        let value = if expression.starts_with(['\'', '"']) {
            let quote = expression.as_bytes()[0] as char;
            expression[1..].find(quote).and_then(|end| {
                let tail = expression[end + 2..].trim();
                // Concatenation/calls are dynamic; supported suffixes do not affect the view name.
                (tail.is_empty()
                    || tail.starts_with("ignore missing")
                    || tail.starts_with("with context")
                    || tail.starts_with("without context")
                    || tail.starts_with("as ")
                    || tail.starts_with("import "))
                .then(|| expression[1..end + 1].to_owned())
            })
        } else {
            None
        };
        refs.push((kind.into(), value));
    }
    refs
}
#[derive(Default)]
struct ViewPaths {
    roots: Vec<String>,
    namespaces: BTreeMap<String, String>,
}
impl ViewPaths {
    fn read(source: &Source) -> Self {
        let mut paths = Self {
            roots: vec!["resources/views".into()],
            namespaces: BTreeMap::new(),
        };
        if let Ok(text) = fs::read_to_string(source.root.join("Cargo.toml"))
            && let Ok(cargo) = toml::from_str::<toml::Value>(&text)
            && let Some(roots) = cargo
                .get("package")
                .and_then(|p| p.get("metadata"))
                .and_then(|m| m.get("laravel-brain"))
                .and_then(|m| m.get("view-paths"))
                .and_then(toml::Value::as_array)
        {
            paths.roots = roots
                .iter()
                .filter_map(toml::Value::as_str)
                .flat_map(|p| crate::graph::source_paths::glob_directories(&source.root.join(p)))
                .filter_map(|p| {
                    p.strip_prefix(&source.root)
                        .ok()
                        .map(|p| p.to_string_lossy().into_owned())
                })
                .collect();
        }
        struct NamespaceVisitor<'a> {
            source: &'a Source,
            module: &'a str,
            file: &'a str,
            variables: BTreeSet<String>,
            conditional: usize,
            namespaces: &'a mut BTreeMap<String, String>,
        }
        impl NamespaceVisitor<'_> {
            fn receiver(&self, expr: &Expr) -> bool {
                match effects::unwrap(expr) {
                    Expr::Path(p) => self.variables.contains(&path_string(&p.path)),
                    Expr::MethodCall(c) if c.method == "views" || c.method == "namespace" => {
                        self.receiver(&c.receiver)
                    }
                    _ => false,
                }
            }
            fn application(&self, expr: &Expr) -> bool {
                match effects::unwrap(expr) {
                    Expr::MethodCall(c) => self.application(&c.receiver),
                    Expr::Call(c) => effects::base_path(&c.func)
                        .and_then(|p| self.source.resolve(self.module, &p))
                        .is_some_and(|p| {
                            p.starts_with("laravel::foundation::Application::")
                                || p.starts_with("laravel::Application::")
                        }),
                    _ => false,
                }
            }
            fn embedded_directory(&self, relative: &str) -> Option<String> {
                let mut dir = self.source.root.join(self.file).parent()?.to_owned();
                while dir.starts_with(&self.source.root) {
                    if dir.join("Cargo.toml").is_file() {
                        return dir
                            .join(relative)
                            .strip_prefix(&self.source.root)
                            .ok()
                            .map(|p| p.to_string_lossy().into_owned());
                    }
                    if !dir.pop() {
                        break;
                    }
                }
                None
            }
        }
        impl<'ast> Visit<'ast> for NamespaceVisitor<'_> {
            fn visit_item_mod(&mut self, _: &'ast syn::ItemMod) {}
            fn visit_item_fn(&mut self, f: &'ast ItemFn) {
                if has_cfg(&f.attrs) {
                    return;
                }
                let old = self.variables.clone();
                syn::visit::visit_item_fn(self, f);
                self.variables = old;
            }
            fn visit_impl_item_fn(&mut self, f: &'ast syn::ImplItemFn) {
                if has_cfg(&f.attrs) {
                    return;
                }
                let old = self.variables.clone();
                syn::visit::visit_impl_item_fn(self, f);
                self.variables = old;
            }
            fn visit_expr_if(&mut self, e: &'ast syn::ExprIf) {
                self.conditional += 1;
                syn::visit::visit_expr_if(self, e);
                self.conditional -= 1;
            }
            fn visit_expr_match(&mut self, e: &'ast syn::ExprMatch) {
                self.conditional += 1;
                syn::visit::visit_expr_match(self, e);
                self.conditional -= 1;
            }

            fn visit_signature(&mut self, signature: &'ast syn::Signature) {
                for input in &signature.inputs {
                    if let FnArg::Typed(t) = input
                        && let Pat::Ident(p) = t.pat.as_ref()
                        && let Some(ty) =
                            type_path(&t.ty).and_then(|p| self.source.resolve(self.module, &p))
                        && ["laravel::view::ViewConfig", "laravel::container::Registrar"]
                            .contains(&ty.as_str())
                    {
                        self.variables.insert(p.ident.to_string());
                    }
                }
            }
            fn visit_expr_method_call(&mut self, call: &'ast ExprMethodCall) {
                if call.method == "with_views" && self.application(&call.receiver) {
                    self.visit_expr(&call.receiver);
                    for arg in &call.args {
                        if let Expr::Closure(c) = effects::unwrap(arg) {
                            let old = self.variables.clone();
                            if let Some(Pat::Ident(p)) = c.inputs.first() {
                                self.variables.insert(p.ident.to_string());
                            }
                            self.visit_expr(&c.body);
                            self.variables = old;
                        }
                    }
                    return;
                }
                let receiver = self.receiver(&call.receiver);
                if call.method == "namespace"
                    && receiver
                    && call.args.len() == 2
                    && let Some(name) = call.args.first().and_then(literal)
                {
                    self.visit_expr(&call.receiver);
                    let directory = literal(&call.args[1]).or_else(|| {
                        if let Expr::Macro(m) = &call.args[1]
                            && self
                                .source
                                .resolve(self.module, &path_string(&m.mac.path))
                                .as_deref()
                                == Some("laravel::embed")
                        {
                            syn::parse2::<LitStr>(m.mac.tokens.clone())
                                .ok()
                                .and_then(|s| self.embedded_directory(&s.value()))
                        } else {
                            None
                        }
                    });
                    if let Some(directory) = directory {
                        self.namespaces.insert(
                            name,
                            if self.conditional > 0 {
                                "<conditional>".into()
                            } else {
                                directory
                            },
                        );
                    }
                    return;
                }
                syn::visit::visit_expr_method_call(self, call);
            }
        }
        for (item, module, file) in &source.items {
            let mut visitor = NamespaceVisitor {
                source,
                module,
                file,
                variables: BTreeSet::new(),
                conditional: 0,
                namespaces: &mut paths.namespaces,
            };
            visitor.visit_item(item);
        }
        paths
    }
    fn resolve(&self, source: &Source, name: &str) -> Option<String> {
        if name.contains("..") || name.starts_with('/') || name.contains('\\') {
            return None;
        }
        let (namespace, view) = name
            .split_once("::")
            .map(|(ns, v)| (Some(ns), v))
            .unwrap_or((None, name));
        let relative = if view.ends_with(".html") {
            view.to_string()
        } else {
            format!("{}.html", view.replace('.', "/"))
        };
        let roots = if let Some(namespace) = namespace {
            let registered = self.namespaces.get(namespace)?;
            let override_file = format!("resources/views/vendor/{namespace}/{relative}");
            if confined_template(&source.root, &override_file).is_some() {
                return Some(override_file);
            }
            vec![registered.clone()]
        } else {
            self.roots.clone()
        };
        let found: BTreeSet<_> = roots
            .iter()
            .map(|root| format!("{}/{relative}", root.trim_end_matches('/')))
            .filter(|file| confined_template(&source.root, file).is_some())
            .collect();
        if found.len() == 1 {
            found.into_iter().next()
        } else {
            None
        }
    }
}
fn confined_template(root: &Path, file: &str) -> Option<PathBuf> {
    let path = root.join(file).canonicalize().ok()?;
    let root = root.canonicalize().ok()?;
    (path.starts_with(root) && path.is_file() && path.extension().is_some_and(|e| e == "html"))
        .then_some(path)
}
pub(super) fn analyze(source: &Source, graph: &mut Graph, diagnostics: &mut Vec<Value>) {
    let paths = ViewPaths::read(source);
    let mut queue: Vec<_> = graph
        .nodes
        .iter()
        .filter(|n| n.kind == "view" && n.data["engine"] == "template")
        .map(|n| {
            (
                n.id.clone(),
                n.data["view"].as_str().unwrap_or("").to_owned(),
            )
        })
        .collect();
    let mut visited = BTreeSet::new();
    while let Some((id, name)) = queue.pop() {
        if !visited.insert(id.clone()) {
            continue;
        }
        if visited.len() > 4096 {
            diagnostics.push(json!({"code":"template_dependency_limit","subject":id,"message":"Template traversal stopped at 4096 views."}));
            break;
        }
        let Some(file) = paths.resolve(source, &name) else {
            if let Some(node) = graph.nodes.iter_mut().find(|n| n.id == id) {
                node.data["file"] = json!("");
            }
            diagnostics.push(json!({"code":"unresolved_template","subject":name,"message":"Template is missing, ambiguous, outside the project, or its namespace is not registered in source."}));
            continue;
        };
        if let Some(node) = graph.nodes.iter_mut().find(|n| n.id == id) {
            node.data["file"] = json!(file);
        }
        let Some(path) = confined_template(&source.root, &file) else {
            continue;
        };
        let Ok(contents) = fs::read_to_string(path) else {
            continue;
        };
        for (kind, target) in references(&contents) {
            let Some(target) = target else {
                diagnostics.push(json!({"code":"dynamic_template_dependency","subject":id,"file":file,"message":format!("Computed Jinja {kind} target is unresolved.")}));
                continue;
            };
            let Some(target_file) = paths.resolve(source, &target) else {
                diagnostics.push(json!({"code":"unresolved_template","subject":target,"file":file,"message":"Referenced template is missing, ambiguous, external, or unregistered."}));
                continue;
            };
            let target_id = format!("view::template::{target}");
            graph.node(&target_id,"view",&target,json!({"view":target,"engine":"template","file":target_file,"members":[],"sourceLanguage":"html"}));
            graph.edge(&id, &target_id, "renders", "view-to-view");
            queue.push((target_id, target));
        }
    }
}
