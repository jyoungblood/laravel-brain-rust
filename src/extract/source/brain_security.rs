//! Evidence-based source rules. Findings are review signals, never a runtime security guarantee.
use super::brain::{Callable, bound_identifier, fn_id, resolved, return_inner, type_path};
use super::effects::unwrap;
use super::*;
use crate::graph::Graph as BrainGraph;
use serde_json::{Value, json};

#[derive(Clone, Copy, Default)]
struct Taint {
    input: bool,
    html_safe: bool,
    bulk: bool,
    request: bool,
}
impl Taint {
    fn union(self, other: Self) -> Self {
        Self {
            input: self.input || other.input,
            html_safe: (!self.input || self.html_safe) && (!other.input || other.html_safe),
            bulk: self.bulk || other.bulk,
            request: self.request || other.request,
        }
    }
}
#[derive(Clone, Default)]
struct State {
    values: BTreeMap<String, Taint>,
    imports: Scope,
    objects: BTreeMap<String, String>,
    callables: BTreeMap<String, Expr>,
    returns: Taint,
}
struct Analyzer<'a> {
    source: &'a Source,
    functions: &'a BTreeMap<String, Callable>,
    issues: BTreeMap<String, Vec<Value>>,
    stack: Vec<String>,
    budget: usize,
    incomplete: BTreeSet<String>,
}
fn rank(s: &str) -> usize {
    ["none", "low", "medium", "high", "critical"]
        .iter()
        .position(|v| *v == s)
        .unwrap_or(0)
}
fn risk(issues: &[Value]) -> &str {
    issues
        .iter()
        .filter_map(|i| i["severity"].as_str())
        .max_by_key(|s| rank(s))
        .unwrap_or("none")
}
impl Analyzer<'_> {
    fn resolve(&self, c: &Callable, state: &State, path: &str) -> Option<String> {
        let (head, tail) = path.split_once("::").unwrap_or((path, ""));
        if let Some(values) = state.imports.imports.get(head) {
            if values.len() != 1 {
                return None;
            }
            return self.source.resolve(
                &c.function.module,
                &format!(
                    "{}{}{}",
                    values[0],
                    if tail.is_empty() { "" } else { "::" },
                    tail
                ),
            );
        }
        resolved(self.source, &c.function.module, path, &c.owner)
    }
    fn object(&self, c: &Callable, state: &State, e: &Expr) -> Option<String> {
        match unwrap(e) {
            Expr::Path(p) => state
                .objects
                .get(&path_string(&p.path))
                .cloned()
                .or_else(|| self.resolve(c, state, &path_string(&p.path))),
            Expr::Struct(s) => self.resolve(c, state, &path_string(&s.path)),
            Expr::Call(call) => {
                let Expr::Path(p) = call.func.as_ref() else {
                    return None;
                };
                let target = self.resolve(c, state, &path_string(&p.path))?;
                if let Some(f) = self.functions.get(&target)
                    && let ReturnType::Type(_, t) = &f.function.item.sig.output
                {
                    return type_path(return_inner(t))
                        .and_then(|p| self.source.resolve(&f.function.module, &p));
                }
                if self.source.models.contains_key(&target) {
                    return Some(target);
                }
                target.rsplit_once("::").map(|(owner, _)| owner.to_owned())
            }
            Expr::MethodCall(call) => self.object(c, state, &call.receiver),
            _ => None,
        }
    }
    fn bind_callable(&self, c: &Callable, state: &mut State, id: &str, e: &Expr) {
        state.callables.remove(id);
        if let Expr::Closure(closure) = unwrap(e) {
            state
                .callables
                .insert(id.into(), Expr::Closure(closure.clone()));
        } else if let Expr::Path(p) = unwrap(e)
            && let Some(target) = self.resolve(c, state, &path_string(&p.path))
            && self.functions.contains_key(&target)
            && let Ok(expr) = syn::parse_str::<Expr>(&target)
        {
            state.callables.insert(id.into(), expr);
        }
    }
    fn issue(
        &mut self,
        symbol: &str,
        c: &Callable,
        span: Span,
        rule: &str,
        severity: &str,
        message: &str,
    ) {
        let issue = json!({"type":rule,"severity":severity,"message":message,"file":c.function.file,"line":span.start().line,"column":span.start().column+1,"confidence":"source-dataflow","evidence":"request input reaches this operation"});
        let list = self.issues.entry(symbol.into()).or_default();
        if !list.contains(&issue) {
            list.push(issue);
        }
    }
    fn function(&mut self, symbol: &str, args: &[Taint]) -> Taint {
        let Some(c) = self.functions.get(symbol).cloned() else {
            return Taint::default();
        };
        if self.stack.len() >= 12 || self.stack.iter().any(|s| s == symbol) || self.budget == 0 {
            self.incomplete.insert(symbol.into());
            return args.iter().fold(Taint::default(), |a, b| a.union(*b));
        }
        self.stack.push(symbol.into());
        let mut state = State::default();
        for (index, input) in c.function.item.sig.inputs.iter().enumerate() {
            if let FnArg::Typed(t) = input
                && let Some(id) = bound_identifier(&t.pat)
            {
                let ty = type_path(&t.ty)
                    .and_then(|p| self.source.resolve(&c.function.module, &p))
                    .unwrap_or_default();
                let request = ["laravel::http::Request", "laravel::http::request::Request"]
                    .contains(&ty.as_str());
                let extractor = [
                    "axum::Json",
                    "axum::extract::Json",
                    "axum::extract::Query",
                    "axum::extract::Form",
                    "laravel::http::Json",
                    "laravel::http::Query",
                    "laravel::validation::Valid",
                    "laravel::validation::ValidRequest",
                ]
                .contains(&ty.as_str());
                if let Some(ty) = type_path(return_inner(&t.ty))
                    .and_then(|p| self.source.resolve(&c.function.module, &p))
                {
                    state.objects.insert(id.clone(), ty);
                }
                state.values.insert(
                    id,
                    args.get(index).copied().unwrap_or_default().union(Taint {
                        request,
                        input: extractor,
                        html_safe: false,
                        bulk: false,
                    }),
                );
            }
        }
        let result = self
            .block(symbol, &c, &mut state, &c.function.item.block)
            .union(state.returns);
        self.stack.pop();
        result
    }
    fn block(&mut self, symbol: &str, c: &Callable, state: &mut State, b: &Block) -> Taint {
        let old_imports = state.imports.clone();
        let old_objects = state.objects.clone();
        let old_callables = state.callables.clone();
        let mut shadows = BTreeMap::new();
        for stmt in &b.stmts {
            if let Stmt::Item(Item::Use(u)) = stmt {
                import_tree(&u.tree, "", &mut state.imports);
            }
        }
        let mut result = Taint::default();
        for stmt in &b.stmts {
            match stmt {
                Stmt::Local(l) => {
                    let t = l
                        .init
                        .as_ref()
                        .map(|i| self.expr(symbol, c, state, &i.expr))
                        .unwrap_or_default();
                    let pat = if let Pat::Type(t) = &l.pat {
                        t.pat.as_ref()
                    } else {
                        &l.pat
                    };
                    if let Some(id) = bound_identifier(pat) {
                        shadows
                            .entry(id.clone())
                            .or_insert_with(|| state.values.get(&id).copied());
                        if let Some(init) = &l.init {
                            if let Some(ty) = self.object(c, state, &init.expr) {
                                state.objects.insert(id.clone(), ty);
                            }
                            self.bind_callable(c, state, &id, &init.expr);
                        }
                        state.values.insert(id, t);
                    }
                    if let Some((_, e)) = l.init.as_ref().and_then(|i| i.diverge.as_ref()) {
                        self.expr(symbol, c, state, e);
                    }
                }
                Stmt::Expr(e, semi) => {
                    let t = self.expr(symbol, c, state, e);
                    if semi.is_none() {
                        result = t;
                    }
                }
                Stmt::Macro(m) => {
                    self.mac(symbol, c, state, &m.mac);
                }
                _ => {}
            }
        }
        for (id, old) in shadows {
            if let Some(v) = old_objects.get(&id) {
                state.objects.insert(id.clone(), v.clone());
            } else {
                state.objects.remove(&id);
            }
            if let Some(v) = old_callables.get(&id) {
                state.callables.insert(id.clone(), v.clone());
            } else {
                state.callables.remove(&id);
            }
            if let Some(old) = old {
                state.values.insert(id, old);
            } else {
                state.values.remove(&id);
            }
        }
        state.imports = old_imports;
        result
    }
    fn merge(state: &mut State, branches: &[State]) {
        state.callables.retain(|key, value| {
            branches.iter().all(|b| {
                b.callables.get(key).is_some_and(|v| {
                    v.to_token_stream().to_string() == value.to_token_stream().to_string()
                })
            })
        });
        state
            .objects
            .retain(|key, value| branches.iter().all(|b| b.objects.get(key) == Some(value)));
        for branch in branches {
            for (k, v) in &branch.values {
                state
                    .values
                    .entry(k.clone())
                    .and_modify(|t| *t = t.union(*v))
                    .or_insert(*v);
            }
            state.returns = state.returns.union(branch.returns);
        }
    }
    fn mac(&mut self, symbol: &str, c: &Callable, state: &mut State, m: &Macro) -> Taint {
        if self.stack.len() >= 28 {
            self.incomplete.insert(symbol.into());
            return Taint::default();
        }
        self.stack.push("<macro>".into());
        let mut adapted = m.clone();
        let raw = path_string(&m.path);
        if let Some(path) = self.resolve(c, state, &raw)
            && self.source.resolve(&c.function.module, &raw).as_deref() != Some(&path)
            && let Ok(p) = syn::parse_str::<syn::Path>(&path)
        {
            adapted.path = p;
        }
        let mut t = Taint::default();
        if let Ok(Some(expressions)) = self.source.macro_expressions(&c.function.module, &adapted) {
            for e in &expressions {
                t = t.union(self.expr(symbol, c, state, e));
            }
            let raw = path_string(&m.path);
            // Rust format captures such as format!("{name}") are implicit arguments.
            if ["format", "format_args"].contains(&raw.as_str())
                && let Some(Expr::Lit(ExprLit {
                    lit: Lit::Str(l), ..
                })) = expressions.first()
            {
                let literal = l.value();
                for (key, value) in &state.values {
                    if literal.contains(&format!("{{{key}}}"))
                        || literal.contains(&format!("{{{key}:"))
                    {
                        t = t.union(*value);
                    }
                }
            }
        } else if let Ok(structure) = syn::parse2::<ExprStruct>(m.tokens.clone()) {
            for field in &structure.fields {
                t = t.union(self.expr(symbol, c, state, &field.expr));
            }
        }
        self.stack.pop();
        t
    }
    fn expr(&mut self, symbol: &str, c: &Callable, state: &mut State, e: &Expr) -> Taint {
        if self.budget == 0 {
            self.incomplete.insert(symbol.into());
            return Taint::default();
        }
        self.budget -= 1;
        let clear = Taint::default();
        match unwrap(e) {
            Expr::Path(p) => state
                .values
                .get(&path_string(&p.path))
                .copied()
                .unwrap_or_default(),
            Expr::Macro(m) => self.mac(symbol, c, state, &m.mac),
            Expr::Call(call) => {
                let args: Vec<_> = call
                    .args
                    .iter()
                    .map(|e| self.expr(symbol, c, state, e))
                    .collect();
                let taint = args.iter().fold(clear, |a, b| a.union(*b));
                let path = if let Expr::Path(p) = call.func.as_ref() {
                    let local = state.callables.get(&path_string(&p.path)).cloned();
                    match local {
                        Some(Expr::Closure(closure)) => {
                            let mut branch = state.clone();
                            for (pattern, taint) in closure.inputs.iter().zip(&args) {
                                if let Some(id) = bound_identifier(pattern) {
                                    branch.values.insert(id, *taint);
                                }
                            }
                            return self.expr(symbol, c, &mut branch, &closure.body);
                        }
                        Some(Expr::Path(target)) => path_string(&target.path),
                        _ if state.values.contains_key(&path_string(&p.path)) => String::new(),
                        _ => self
                            .resolve(c, state, &path_string(&p.path))
                            .unwrap_or_default(),
                    }
                } else {
                    String::new()
                };
                if let Some((owner, method)) = path.rsplit_once("::")
                    && self.source.models.contains_key(owner)
                    && [
                        "create",
                        "fill",
                        "update",
                        "insert",
                        "force_create",
                        "force_fill",
                    ]
                    .contains(&method)
                    && args.first().is_some_and(|a| a.bulk)
                {
                    self.issue(symbol,c,e.span(),"MASS_ASSIGNMENT","critical","Unvalidated bulk request data reaches a model write; use validated or explicitly selected fields.");
                }
                if [
                    "axum::response::Html",
                    "laravel::http::Response::html",
                    "laravel::http::response::Response::html",
                ]
                .contains(&path.as_str())
                    && taint.input
                    && !taint.html_safe
                {
                    self.issue(symbol,c,e.span(),"XSS_DIRECT_OUTPUT","critical","Request-derived content reaches an HTML response without a recognized HTML escaping step.");
                }
                if [
                    "laravel::db::select",
                    "laravel::db::statement",
                    "laravel::db::query",
                    "sqlx::query",
                    "sqlx::query_as",
                    "sqlx::query_scalar",
                ]
                .contains(&path.as_str())
                    && args.first().is_some_and(|t| t.input)
                {
                    self.issue(symbol,c,e.span(),"SQL_INJECTION","high","Request-derived SQL text reaches a query; bind values separately from SQL syntax.");
                }
                if path == "html_escape::decode_html_entities" && taint.input {
                    self.issue(symbol,c,e.span(),"XSS_HTML_DECODE","high","HTML entity decoding reverses escaping on request-derived content; review its output context.");
                    return Taint {
                        html_safe: false,
                        ..taint
                    };
                }
                if [
                    "html_escape::encode_text",
                    "html_escape::encode_safe",
                    "html_escape::encode_double_quoted_attribute",
                    "ammonia::clean",
                ]
                .contains(&path.as_str())
                {
                    return Taint {
                        html_safe: true,
                        ..taint
                    };
                }
                if [
                    "axum::response::Redirect::to",
                    "axum::response::Redirect::temporary",
                    "axum::response::Redirect::permanent",
                    "laravel::http::redirect",
                ]
                .contains(&path.as_str())
                    && args.first().is_some_and(|t| t.input)
                {
                    self.issue(symbol,c,e.span(),"OPEN_REDIRECT","high","Request-derived redirect target needs an explicit local-path or destination allowlist.");
                }
                if [
                    "reqwest::get",
                    "laravel::http::client::get",
                    "laravel::http::client::post",
                ]
                .contains(&path.as_str())
                    && args.first().is_some_and(|t| t.input)
                {
                    self.issue(symbol,c,e.span(),"SSRF","high","Request-derived outbound URL needs destination validation; redirects and DNS resolution also require review.");
                }
                if self.functions.contains_key(&path) {
                    return self.function(&path, &args);
                }
                taint
            }
            Expr::MethodCall(call) => {
                let receiver = self.expr(symbol, c, state, &call.receiver);
                let args: Vec<_> = call
                    .args
                    .iter()
                    .map(|e| self.expr(symbol, c, state, e))
                    .collect();
                let method = call.method.to_string();
                if let Some(owner) = self.object(c, state, &call.receiver) {
                    if self.source.models.contains_key(&owner)
                        && [
                            "create",
                            "fill",
                            "update",
                            "insert",
                            "force_fill",
                            "force_create",
                        ]
                        .contains(&method.as_str())
                        && args.first().is_some_and(|t| t.bulk)
                    {
                        self.issue(symbol,c,e.span(),"MASS_ASSIGNMENT","critical","Unvalidated bulk request data reaches a model write; use validated or explicitly selected fields.");
                    }
                    let target = format!("{owner}::{method}");
                    if self.functions.contains_key(&target) {
                        let mut values = vec![receiver];
                        values.extend(args);
                        return self.function(&target, &values);
                    }
                }
                if ["get", "post", "put", "patch", "delete", "head", "request"]
                    .contains(&method.as_str())
                    && self.object(c, state, &call.receiver).is_some_and(|t| {
                        t == "reqwest::Client"
                            || t == "reqwest::blocking::Client"
                            || t == "laravel::http::client"
                            || t == "laravel::http::client::PendingRequest"
                    })
                    && args
                        .get(if method == "request" { 1 } else { 0 })
                        .is_some_and(|t| t.input)
                {
                    self.issue(symbol,c,e.span(),"SSRF","high","Request-derived outbound URL reaches an HTTP client; validate destinations and redirect behavior.");
                }
                if receiver.request {
                    if ["all", "body", "body_bytes", "content"].contains(&method.as_str()) {
                        self.issue(symbol,c,e.span(),"UNVALIDATED_INPUT","high","Bulk request data is read without a validation or field-selection operation on this value.");
                        return Taint {
                            input: true,
                            bulk: true,
                            html_safe: false,
                            request: false,
                        };
                    }
                    if [
                        "input",
                        "query",
                        "json",
                        "form",
                        "header",
                        "cookie",
                        "validate",
                        "validated",
                        "only",
                        "parse",
                    ]
                    .contains(&method.as_str())
                    {
                        return Taint {
                            input: true,
                            ..clear
                        };
                    }
                }
                args.iter().fold(
                    Taint {
                        request: false,
                        ..receiver
                    },
                    |a, b| a.union(*b),
                )
            }
            Expr::Assign(a) => {
                let t = self.expr(symbol, c, state, &a.right);
                if let Expr::Path(p) = a.left.as_ref() {
                    let id = path_string(&p.path);
                    self.bind_callable(c, state, &id, &a.right);
                    state.values.insert(id, t);
                }
                clear
            }
            Expr::Block(b) => self.block(symbol, c, state, &b.block),
            Expr::If(i) => {
                self.expr(symbol, c, state, &i.cond);
                let mut left = state.clone();
                let mut right = state.clone();
                let a = self.block(symbol, c, &mut left, &i.then_branch);
                let b = i
                    .else_branch
                    .as_ref()
                    .map(|(_, e)| self.expr(symbol, c, &mut right, e))
                    .unwrap_or_default();
                // Replace existing bindings with the union of all possible branches.
                state.values.clear();
                Self::merge(state, &[left, right]);
                a.union(b)
            }
            Expr::Match(m) => {
                let scrutinee = self.expr(symbol, c, state, &m.expr);
                let mut result = clear;
                let mut branches = vec![];
                for arm in &m.arms {
                    let mut branch = state.clone();
                    if let Some(id) = bound_identifier(&arm.pat) {
                        branch.values.insert(id, scrutinee);
                    }
                    if let Some((_, guard)) = &arm.guard {
                        self.expr(symbol, c, &mut branch, guard);
                    }
                    result = result.union(self.expr(symbol, c, &mut branch, &arm.body));
                    branches.push(branch);
                }
                state.values.clear();
                Self::merge(state, &branches);
                result
            }
            Expr::ForLoop(l) => {
                let value = self.expr(symbol, c, state, &l.expr);
                let mut branch = state.clone();
                if let Some(id) = bound_identifier(&l.pat) {
                    branch.values.insert(id, value);
                }
                self.block(symbol, c, &mut branch, &l.body);
                Self::merge(state, &[branch]);
                clear
            }
            Expr::While(l) => {
                self.expr(symbol, c, state, &l.cond);
                let mut branch = state.clone();
                self.block(symbol, c, &mut branch, &l.body);
                Self::merge(state, &[branch]);
                clear
            }
            Expr::Loop(l) => {
                let mut branch = state.clone();
                self.block(symbol, c, &mut branch, &l.body);
                Self::merge(state, &[branch]);
                clear
            }
            Expr::Closure(cl) => {
                let mut branch = state.clone();
                self.expr(symbol, c, &mut branch, &cl.body)
            }
            Expr::Return(r) => {
                let t = r
                    .expr
                    .as_ref()
                    .map(|e| self.expr(symbol, c, state, e))
                    .unwrap_or_default();
                state.returns = state.returns.union(t);
                t
            }
            Expr::Field(f) => {
                let t = self.expr(symbol, c, state, &f.base);
                Taint { bulk: false, ..t }
            }
            Expr::Index(i) => {
                self.expr(symbol, c, state, &i.index);
                let t = self.expr(symbol, c, state, &i.expr);
                Taint { bulk: false, ..t }
            }
            Expr::Reference(r) => self.expr(symbol, c, state, &r.expr),
            Expr::Unary(u) => self.expr(symbol, c, state, &u.expr),
            Expr::Binary(b) => {
                let a = self.expr(symbol, c, state, &b.left);
                a.union(self.expr(symbol, c, state, &b.right))
            }
            Expr::Array(a) => a
                .elems
                .iter()
                .fold(clear, |t, e| t.union(self.expr(symbol, c, state, e))),
            Expr::Tuple(a) => a
                .elems
                .iter()
                .fold(clear, |t, e| t.union(self.expr(symbol, c, state, e))),
            Expr::Struct(s) => {
                let mut t = clear;
                for f in &s.fields {
                    t = t.union(self.expr(symbol, c, state, &f.expr));
                }
                Taint { bulk: false, ..t }
            }
            Expr::Repeat(r) => {
                let t = self.expr(symbol, c, state, &r.expr);
                t.union(self.expr(symbol, c, state, &r.len))
            }
            Expr::Async(a) => self.block(symbol, c, state, &a.block),
            Expr::Unsafe(a) => self.block(symbol, c, state, &a.block),
            Expr::Cast(a) => self.expr(symbol, c, state, &a.expr),
            _ => clear,
        }
    }
}
fn matches_pattern(value: &str, pattern: &str) -> bool {
    // Small glob: '*' matches any sequence. No regex or shell execution.
    let pieces: Vec<_> = pattern.split('*').collect();
    let mut rest = value;
    for (index, piece) in pieces.iter().enumerate() {
        if piece.is_empty() {
            continue;
        }
        let Some(pos) = rest.find(piece) else {
            return false;
        };
        if index == 0 && pos != 0 {
            return false;
        }
        rest = &rest[pos + piece.len()..];
    }
    pattern.ends_with('*') || rest.is_empty()
}
fn middleware_is(value: &str, names: &[&str]) -> bool {
    names.iter().any(|n| {
        value == *n
            || value
                .strip_prefix(n)
                .is_some_and(|s| s.starts_with(':') && !s.starts_with("::"))
    })
}
fn checked_rate_limit(source: &Source, c: &Callable) -> bool {
    for statement in &c.function.item.block.stmts {
        let expression = match statement {
            Stmt::Local(local) => local.init.as_ref().map(|i| i.expr.as_ref()),
            Stmt::Expr(expr, _) => Some(expr),
            Stmt::Item(_) => continue,
            _ => None,
        };
        let Some(expression) = expression else {
            continue;
        };
        // check() returns Result<Result<Quota, TooManyAttempts>>. One `?`
        // only propagates backend errors; it does not enforce the quota.
        let mut inner = expression;
        let mut propagated = 0;
        loop {
            match inner {
                Expr::Try(t) => {
                    propagated += 1;
                    inner = &t.expr;
                }
                Expr::Await(a) => inner = &a.base,
                Expr::Paren(p) => inner = &p.expr,
                _ => break,
            }
        }
        if propagated >= 2
            && let Expr::Call(call) = unwrap(expression)
            && let Expr::Path(path) = call.func.as_ref()
            && source
                .resolve(&c.function.module, &path_string(&path.path))
                .as_deref()
                == Some("laravel::rate_limit::check")
        {
            return true;
        }
        // A guard hidden behind a branch or following an effect isn't a route-wide guard.
        struct Effects<'a> {
            found: bool,
            source: &'a Source,
            module: &'a str,
        }
        impl<'ast> Visit<'ast> for Effects<'_> {
            fn visit_macro(&mut self, m: &'ast Macro) {
                if ["format", "format_args"].contains(&path_string(&m.path).as_str()) {
                    if let Ok(Some(expressions)) = self.source.macro_expressions(self.module, m) {
                        for expression in &expressions {
                            self.visit_expr(expression);
                        }
                    } else {
                        self.found = true;
                    }
                } else {
                    self.found = true;
                }
            }
            fn visit_expr_await(&mut self, _: &'ast ExprAwait) {
                self.found = true;
            }
            fn visit_expr_call(&mut self, _: &'ast ExprCall) {
                self.found = true;
            }
            fn visit_expr_method_call(&mut self, c: &'ast ExprMethodCall) {
                if ![
                    "to_lowercase",
                    "to_uppercase",
                    "to_string",
                    "as_str",
                    "request",
                    "ip",
                    "trim",
                ]
                .contains(&c.method.to_string().as_str())
                {
                    self.found = true;
                }
                syn::visit::visit_expr_method_call(self, c);
            }
        }
        let mut effects = Effects {
            found: false,
            source,
            module: &c.function.module,
        };
        effects.visit_expr(expression);
        if effects.found || matches!(statement, Stmt::Expr(_, _)) {
            return false;
        }
    }
    false
}
fn template_issues(source: &Source, node: &crate::graph::Node) -> Vec<Value> {
    let Some(file) = node.data["file"].as_str().filter(|s| s.ends_with(".html")) else {
        return vec![];
    };
    let Ok(path) = crate::intelligence::source_path(&source.root, file) else {
        return vec![];
    };
    let Ok(content) = fs::read_to_string(path) else {
        return vec![];
    };
    // Preserve line offsets while masking Jinja and HTML comments.
    let mut masked = content.as_bytes().to_vec();
    for (open, close) in [("{#", "#}"), ("<!--", "-->")] {
        let mut offset = 0;
        while let Some(start) = content[offset..].find(open) {
            let start = offset + start;
            let end = content[start + open.len()..]
                .find(close)
                .map(|n| start + open.len() + n + close.len())
                .unwrap_or(content.len());
            for byte in &mut masked[start..end] {
                if *byte != b'\n' {
                    *byte = b' ';
                }
            }
            offset = end;
            if offset == content.len() {
                break;
            }
        }
    }
    let text = String::from_utf8_lossy(&masked);
    let mut offset = 0;
    let mut issues = vec![];
    while let Some(start) = text[offset..].find("{{") {
        let start = offset + start;
        let Some(end) = text[start + 2..].find("}}") else {
            break;
        };
        let end = start + 2 + end;
        let expr = &text[start + 2..end];
        if expr.split('|').skip(1).any(|filter| {
            filter
                .trim()
                .split(|c: char| !c.is_alphanumeric() && c != '_')
                .next()
                == Some("safe")
        }) {
            issues.push(json!({"type":"XSS_TEMPLATE_UNESCAPED","severity":"medium","file":file,"line":content[..start].bytes().filter(|b|*b==b'\n').count()+1,"confidence":"syntax-review","evidence":expr.trim(),"message":"Template explicitly disables HTML escaping. Confirm this value is sanitized or trusted; this syntax finding does not prove exploitable XSS."}));
        }
        offset = end + 2;
    }
    issues
}
pub(super) fn analyze(
    source: &Source,
    functions: &BTreeMap<String, Callable>,
    graph: &mut BrainGraph,
    diagnostics: &mut Vec<Value>,
) {
    let mut analyzer = Analyzer {
        source,
        functions,
        issues: BTreeMap::new(),
        stack: vec![],
        budget: 0,
        incomplete: BTreeSet::new(),
    };
    for symbol in functions.keys() {
        analyzer.budget = 10000;
        analyzer.function(symbol, &[]);
    }
    for (symbol, issues) in analyzer.issues {
        if let Some(n) = graph.nodes.iter_mut().find(|n| n.id == fn_id(&symbol)) {
            n.data["security"] =
                json!({"issues":issues,"riskLevel":risk(&issues),"scope":"source dataflow"});
        }
    }
    for symbol in analyzer.incomplete {
        diagnostics.push(json!({"code":"security_analysis_limit","subject":symbol,"message":"Recursive or oversized dataflow was bounded; unresolved paths are not security clearance."}));
    }
    for node in graph.nodes.iter_mut().filter(|n| n.kind == "view") {
        let issues = template_issues(source, node);
        if !issues.is_empty() {
            node.data["security"] =
                json!({"issues":issues,"riskLevel":risk(&issues),"scope":"template output syntax"});
        }
    }
    let manifest: toml::Value = fs::read_to_string(source.root.join("Cargo.toml"))
        .ok()
        .and_then(|s| toml::from_str(&s).ok())
        .unwrap_or_else(|| toml::Value::Table(Default::default()));
    let config = &manifest
        .get("package")
        .and_then(|p| p.get("metadata"))
        .and_then(|p| p.get("laravel-brain"))
        .and_then(|p| p.get("security"));
    let setting = |key: &str| -> Vec<String> {
        config
            .and_then(|p| p.get(key))
            .and_then(|v| v.as_array())
            .map(|a| {
                a.iter()
                    .filter_map(|v| v.as_str().map(str::to_owned))
                    .collect()
            })
            .unwrap_or_default()
    };
    let auth = setting("auth-middleware");
    let admin_patterns = setting("admin-middleware");
    let throttle = setting("throttle-middleware");
    let trusted = setting("trusted-write-uris");
    for node in graph.nodes.iter_mut().filter(|n| n.kind == "route") {
        let middleware: Vec<_> = node.data["middleware"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .collect();
        let admin = middleware.iter().any(|m| {
            middleware_is(
                m,
                &[
                    "can",
                    "role",
                    "permission",
                    "ability",
                    "admin",
                    "laravel::auth::Authorize",
                ],
            ) || admin_patterns.iter().any(|p| matches_pattern(m, p))
        });
        let handler = node.data["handler"].as_str().and_then(|s| functions.get(s));
        let extracted_auth = handler.is_some_and(|c| {
            c.function.item.sig.inputs.iter().any(|arg| {
                if let FnArg::Typed(t) = arg {
                    type_path(&t.ty)
                        .and_then(|p| source.resolve(&c.function.module, &p))
                        .as_deref()
                        == Some("laravel::auth::Authenticated")
                } else {
                    false
                }
            })
        });
        let authed = extracted_auth
            || admin
            || middleware.iter().any(|m| {
                middleware_is(
                    m,
                    &[
                        "auth",
                        "auth.basic",
                        "sanctum",
                        "verified",
                        "signed",
                        "laravel::auth::Authenticate",
                        "laravel::auth::Authenticate::via",
                        "laravel::auth::RequireVerifiedEmail",
                        "laravel::auth::middleware::Authenticate",
                        "laravel::routing::ValidateSignature",
                        "laravel::routing::ValidateSignature::ignoring",
                        "laravel::http::middleware::ValidateSignature",
                    ],
                ) || auth.iter().any(|p| matches_pattern(m, p))
            });
        let guest = middleware
            .iter()
            .any(|m| middleware_is(m, &["guest", "laravel::auth::RedirectIfAuthenticated"]));
        let request_limited = handler.is_some_and(|c| {
            c.function.item.sig.inputs.iter().any(|arg| {
                let FnArg::Typed(arg) = arg else {
                    return false;
                };
                let Type::Path(path) = arg.ty.as_ref() else {
                    return false;
                };
                if !matches!(
                    source
                        .resolve(&c.function.module, &path_string(&path.path))
                        .as_deref(),
                    Some("laravel::validation::Valid" | "laravel::validation::ValidRequest")
                ) {
                    return false;
                }
                let Some(Type::Path(input)) = first_type(&path.path) else {
                    return false;
                };
                let Some(owner) = source.resolve(&c.function.module, &path_string(&input.path))
                else {
                    return false;
                };
                functions
                    .get(&format!("{owner}::authorize"))
                    .is_some_and(|guard| checked_rate_limit(source, guard))
            })
        });
        let limited = request_limited
            || handler.is_some_and(|c| checked_rate_limit(source, c))
            || middleware.iter().any(|m| {
                middleware_is(
                    m,
                    &[
                        "throttle",
                        "laravel::http::middleware::ThrottleRequests",
                        "laravel::http::middleware::Throttle",
                    ],
                ) || throttle.iter().any(|p| matches_pattern(m, p))
            });
        let uri = node.data["uri"].as_str().unwrap_or("");
        let method = node.data["method"].as_str().unwrap_or("");
        let mut issues = vec![];
        let mut add = |rule: &str, severity: &str, message: &str| {
            issues.push(json!({"type":rule,"severity":severity,"message":message,"file":node.data["file"],"line":node.data["line"],"confidence":"declared-route","evidence":"registered middleware and URI"}))
        };
        if !authed
            && !guest
            && method
                .split('|')
                .any(|m| ["POST", "PUT", "PATCH", "DELETE"].contains(&m))
            && !trusted.iter().any(|p| matches_pattern(uri, p))
        {
            add(
                "PUBLIC_WRITE",
                if method.contains("DELETE") {
                    "high"
                } else {
                    "medium"
                },
                "Write route has no recognized authentication middleware. Review handler guards or explicitly configure a trusted public endpoint.",
            );
        }
        if !limited
            && method
                .split('|')
                .any(|m| ["POST", "PUT", "PATCH", "ANY"].contains(&m))
            && uri.split(['/', '-', '_']).any(|s| {
                [
                    "login",
                    "logout",
                    "register",
                    "password",
                    "reset",
                    "forgot",
                    "verify",
                    "2fa",
                    "otp",
                    "token",
                    "auth",
                    "signup",
                    "signin",
                    "forgot-password",
                    "reset-password",
                ]
                .contains(&s)
            })
        {
            add(
                "MISSING_THROTTLE",
                "high",
                "Sensitive write route has no recognized throttling middleware; review in-handler rate limits.",
            );
        }
        node.data["security"] = json!({"exposure":if admin{"admin"}else if authed{"authed"}else if guest{"guest"}else{"public"},"issues":issues,"riskLevel":risk(&issues),"scope":"declared middleware; in-handler guards and deployment controls may also apply"});
    }
    graph.aggregate_security();
}
