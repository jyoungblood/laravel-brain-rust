//! Statically declared Laravel Rust container registrations. Never executes factories.
use super::{
    brain::{Callable, fn_id, return_inner, type_path},
    *,
};
use crate::graph::Graph;
use serde_json::{Value, json};

fn node_id(source: &Source, symbol: &str) -> String {
    format!(
        "{}::{symbol}",
        if source.models.contains_key(symbol) {
            "model"
        } else {
            "type"
        }
    )
}
impl Source {
    pub(super) fn provider_trait(&self, module: &str, item: &ItemImpl) -> bool {
        item.trait_
            .as_ref()
            .and_then(|(_, p, _)| self.resolve(module, &path_string(p)))
            .is_some_and(|p| p == "laravel::foundation::ServiceProvider")
    }
    pub(super) fn add_container(
        &self,
        functions: &BTreeMap<String, Callable>,
        graph: &mut Graph,
        diagnostics: &mut Vec<Value>,
    ) {
        for (symbol, callable) in functions {
            let mut visitor = ContainerFacts {
                source: self,
                functions,
                module: &callable.function.module,
                file: &callable.function.file,
                origin: fn_id(symbol),
                owner: node_id(self, &callable.owner),
                graph,
                diagnostics,
                scopes: vec![BTreeMap::new()],
                conditional: 0,
            };
            for argument in &callable.function.item.sig.inputs {
                if let FnArg::Typed(p) = argument {
                    let ty = type_path(&p.ty).and_then(|p| self.resolve(visitor.module, &p));
                    if let Pat::Ident(id) = p.pat.as_ref()
                        && let Some(ty) = &ty
                    {
                        visitor.scopes[0].insert(id.ident.to_string(), ty.clone());
                    }
                    if ty.as_deref() == Some("laravel::container::Inject")
                        && let Some(inner) = visitor.resolve_type(return_inner(&p.ty))
                    {
                        visitor.link(&inner, "injects", "container-injection");
                    }
                }
            }
            visitor.visit_block(&callable.function.item.block);
        }
    }
}
struct ContainerFacts<'a> {
    source: &'a Source,
    functions: &'a BTreeMap<String, Callable>,
    module: &'a str,
    file: &'a str,
    origin: String,
    owner: String,
    graph: &'a mut Graph,
    diagnostics: &'a mut Vec<Value>,
    scopes: Vec<BTreeMap<String, String>>,
    conditional: usize,
}
impl ContainerFacts<'_> {
    fn resolve_type(&self, ty: &Type) -> Option<String> {
        type_path(ty).and_then(|p| self.source.resolve(self.module, &p))
    }
    fn receiver(&self, expr: &Expr) -> Option<String> {
        match effects::unwrap(expr) {
            Expr::Path(p) => self
                .scopes
                .iter()
                .rev()
                .find_map(|s| s.get(&path_string(&p.path)).cloned()),
            Expr::MethodCall(c) => self.receiver(&c.receiver),
            _ => None,
        }
    }
    // Only an unambiguous factory return is inferred; conditional factories remain unknown.
    fn returned(&self, expr: &Expr, concrete: bool) -> Option<String> {
        match effects::unwrap(expr) {
            Expr::Struct(s) => self.source.resolve(self.module, &path_string(&s.path)),
            Expr::Path(p) => self.source.resolve(self.module, &path_string(&p.path)),
            Expr::Closure(c) => self.returned(&c.body, concrete),
            Expr::Async(a) => self.tail(&a.block, concrete),
            Expr::Block(b) => self.tail(&b.block, concrete),
            Expr::Return(r) => self.returned(r.expr.as_ref()?, concrete),
            Expr::Cast(c) => {
                if concrete {
                    self.returned(&c.expr, true)
                } else {
                    self.resolve_type(return_inner(&c.ty))
                }
            }
            Expr::Call(c) => {
                let path = effects::base_path(&c.func)?;
                if ["Ok", "Some", "Arc::new", "std::sync::Arc::new", "Box::new"]
                    .contains(&path.as_str())
                {
                    return self.returned(c.args.first()?, concrete);
                }
                let symbol = self.source.resolve(self.module, &path)?;
                if self.source.other_types.contains(&symbol) {
                    return Some(symbol);
                }
                let owner = symbol.strip_suffix("::new")?;
                self.source
                    .other_types
                    .contains(owner)
                    .then(|| owner.to_owned())
            }
            _ => None,
        }
    }
    fn tail(&self, block: &Block, concrete: bool) -> Option<String> {
        match block.stmts.last()? {
            Stmt::Expr(e, _) => self.returned(e, concrete),
            _ => None,
        }
    }
    fn link(&mut self, symbol: &str, label: &str, kind: &str) {
        let target = node_id(self.source, symbol);
        if self.graph.nodes.iter().any(|n| n.id == target) {
            self.graph.edge(&self.origin, &target, label, kind);
        } else {
            self.diagnostics.push(json!({"code":"external_container_type","subject":symbol,"file":self.file,"message":"Container type is outside the scanned source; implementation is unresolved."}));
        }
    }
    fn closure(&mut self, closure: &ExprClosure, parameter_type: &str) {
        self.scopes.push(BTreeMap::new());
        if let Some(Pat::Ident(p)) = closure.inputs.first() {
            self.scopes
                .last_mut()
                .unwrap()
                .insert(p.ident.to_string(), parameter_type.into());
        }
        self.visit_expr(&closure.body);
        self.scopes.pop();
    }
}
impl<'ast> Visit<'ast> for ContainerFacts<'_> {
    fn visit_expr_call(&mut self, c: &'ast ExprCall) {
        if let Expr::Path(p) = c.func.as_ref()
            && self
                .source
                .resolve(self.module, &path_string(&p.path))
                .as_deref()
                == Some("laravel::container::resolve")
            && let Some(ty) = first_type(&p.path).and_then(|t| self.resolve_type(t))
        {
            self.link(&ty, "resolves", "container-resolves");
        }
        syn::visit::visit_expr_call(self, c);
    }

    fn visit_block(&mut self, b: &'ast Block) {
        self.scopes.push(BTreeMap::new());
        syn::visit::visit_block(self, b);
        self.scopes.pop();
    }
    fn visit_expr_if(&mut self, i: &'ast ExprIf) {
        self.visit_expr(&i.cond);
        self.conditional += 1;
        self.visit_block(&i.then_branch);
        if let Some((_, e)) = &i.else_branch {
            self.visit_expr(e);
        }
        self.conditional -= 1;
    }
    fn visit_expr_match(&mut self, m: &'ast ExprMatch) {
        self.visit_expr(&m.expr);
        self.conditional += 1;
        for arm in &m.arms {
            self.visit_expr(&arm.body);
        }
        self.conditional -= 1;
    }
    fn visit_local(&mut self, l: &'ast Local) {
        if let Pat::Ident(p) = &l.pat {
            // Shadowing must not accidentally retain a Registrar receiver.
            let ty = l
                .init
                .as_ref()
                .and_then(|i| self.receiver(&i.expr))
                .unwrap_or_default();
            self.scopes
                .last_mut()
                .unwrap()
                .insert(p.ident.to_string(), ty);
        }
        syn::visit::visit_local(self, l);
    }
    fn visit_expr_method_call(&mut self, c: &'ast ExprMethodCall) {
        let method = c.method.to_string();
        if ["with_services", "with_providers", "with_events"].contains(&method.as_str())
            && effects::base_path(&c.receiver)
                .and_then(|p| self.source.resolve(self.module, &p))
                .is_some_and(|p| {
                    p == "laravel::Application::configure"
                        || p == "laravel::foundation::Application::configure"
                })
        {
            self.visit_expr(&c.receiver);
            for arg in &c.args {
                if let Expr::Closure(closure) = arg {
                    self.closure(
                        closure,
                        if method == "with_services" {
                            "laravel::container::Registrar"
                        } else if method == "with_providers" {
                            "laravel::foundation::Providers"
                        } else {
                            "laravel::event::Dispatcher"
                        },
                    );
                } else {
                    self.visit_expr(arg);
                }
            }
            return;
        }
        let receiver = self.receiver(&c.receiver);
        if receiver.as_deref() == Some("laravel::event::Dispatcher")
            && ["listen", "listen_at_dispatch"].contains(&method.as_str())
            && let Some(Expr::Path(path)) = c.args.first()
            && let Some(symbol) = {
                let raw = path_string(&path.path);
                let owner = self
                    .owner
                    .split_once("::")
                    .map(|(_, s)| s)
                    .unwrap_or_default();
                self.source.resolve(
                    self.module,
                    &raw.strip_prefix("Self::")
                        .map(|tail| format!("{owner}::{tail}"))
                        .unwrap_or(raw),
                )
            }
            && let Some(function) = self.functions.get(&symbol)
        {
            let listener = fn_id(&symbol);
            if let Some(node) = self.graph.nodes.iter_mut().find(|n| n.id == listener) {
                node.kind = "listener".into();
                node.data["listener"] = json!({"queued":super::metadata::flag(&function.function.item.attrs,"listener","queued"),"deferred":method!="listen_at_dispatch","registration":"explicit source"});
            }
            for argument in &function.function.item.sig.inputs {
                if let FnArg::Typed(t) = argument
                    && let Some(event) = type_path(return_inner(&t.ty))
                        .and_then(|p| self.source.resolve(&function.function.module, &p))
                {
                    let event = node_id(self.source, &event);
                    if self
                        .graph
                        .nodes
                        .iter()
                        .any(|n| n.id == event && n.kind == "event")
                    {
                        self.graph
                            .edge(&event, &listener, "handled by", "event-to-listener");
                    }
                }
            }
            if self.conditional > 0 {
                self.diagnostics.push(json!({"code":"conditional_listener_registration","subject":symbol,"message":"Listener registration depends on a source condition; runtime membership is not proven."}));
            }
        }

        if receiver.as_deref() == Some("laravel::foundation::Providers")
            && method == "add"
            && let Some(provider) = c.args.first().and_then(|e| self.returned(e, true))
        {
            self.link(&provider, "registers", "registers-provider");
        }
        if receiver.as_deref() == Some("laravel::container::Container")
            && method == "resolve"
            && let Some(ty) = c
                .turbofish
                .as_ref()
                .and_then(|a| a.args.first())
                .and_then(|a| {
                    if let GenericArgument::Type(t) = a {
                        self.resolve_type(t)
                    } else {
                        None
                    }
                })
        {
            self.link(&ty, "resolves", "container-resolves");
        }
        if receiver.as_deref() == Some("laravel::container::Registrar")
            && [
                "bind",
                "bind_as",
                "singleton",
                "singleton_as",
                "instance",
                "instance_as",
            ]
            .contains(&method.as_str())
        {
            let value = c.args.first();
            let concrete = value.and_then(|v| self.returned(v, true));
            let abstract_type = c
                .turbofish
                .as_ref()
                .and_then(|a| a.args.first())
                .and_then(|a| {
                    if let GenericArgument::Type(t) = a {
                        self.resolve_type(t)
                    } else {
                        None
                    }
                })
                .or_else(|| value.and_then(|v| self.returned(v, false)));
            let provider = self
                .graph
                .nodes
                .iter()
                .find(|n| n.id == self.owner && n.kind == "service_provider")
                .and_then(|n| n.data["fqcn"].as_str());
            let fact = json!({"provider":provider,"abstract":abstract_type,"concrete":concrete,"lifetime":if method.starts_with("singleton") {"singleton"} else if method.starts_with("instance") {"instance"} else {"transient"},"method":method,"conditional":self.conditional>0,"file":self.file,"line":c.span().start().line,"evidence":"source declaration"});
            for id in [&self.origin, &self.owner] {
                if let Some(node) = self.graph.nodes.iter_mut().find(|n| &n.id == id) {
                    if !node.data["bindings"].is_array() {
                        node.data["bindings"] = json!([]);
                    }
                    node.data["bindings"]
                        .as_array_mut()
                        .unwrap()
                        .push(fact.clone());
                }
            }
            if let Some(key) = &abstract_type {
                self.link(key, "binds", "provider-binding");
            }
            if let (Some(key), Some(implementation)) = (&abstract_type, &concrete) {
                let (a, b) = (
                    node_id(self.source, key),
                    node_id(self.source, implementation),
                );
                if a != b
                    && self.graph.nodes.iter().any(|n| n.id == a)
                    && self.graph.nodes.iter().any(|n| n.id == b)
                {
                    self.graph
                        .edge(&a, &b, "source binding", "container-binding");
                }
            }
            if abstract_type.is_none() || concrete.is_none() || self.conditional > 0 {
                self.diagnostics.push(json!({"code":"dynamic_container_binding","subject":self.origin,"file":self.file,"line":c.span().start().line,"message":"Container registration is conditional or its factory type is unresolved; source candidates are not a proven runtime binding."}));
            }
            self.visit_expr(&c.receiver);
            for arg in &c.args {
                if let Expr::Closure(closure) = arg {
                    self.closure(closure, "laravel::container::Container");
                } else {
                    self.visit_expr(arg);
                }
            }
            return;
        }
        syn::visit::visit_expr_method_call(self, c);
    }
}
