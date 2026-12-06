//! AST flow and effect facts. No target compilation, reflection, or application execution.
use super::*;
use serde_json::{Value, json};

pub(super) fn text<T: ToTokens>(value: &T) -> String {
    value.to_token_stream().to_string()
}
pub(super) fn literal(expr: &Expr) -> Option<String> {
    match expr {
        Expr::Lit(ExprLit {
            lit: Lit::Str(s), ..
        }) => Some(s.value()),
        _ => None,
    }
}
pub(super) fn unwrap(expr: &Expr) -> &Expr {
    match expr {
        Expr::Await(e) => unwrap(&e.base),
        Expr::Try(e) => unwrap(&e.expr),
        Expr::Reference(e) => unwrap(&e.expr),
        Expr::Paren(e) => unwrap(&e.expr),
        _ => expr,
    }
}
pub(super) fn base_path(expr: &Expr) -> Option<String> {
    match unwrap(expr) {
        Expr::Path(p) => Some(path_string(&p.path)),
        Expr::Call(c) => base_path(&c.func),
        Expr::MethodCall(c) => base_path(&c.receiver),
        Expr::Struct(s) => Some(path_string(&s.path)),
        _ => None,
    }
}
pub(super) fn call_name(expr: &Expr) -> Option<String> {
    match unwrap(expr) {
        Expr::Call(c) => base_path(&c.func),
        Expr::MethodCall(c) => Some(c.method.to_string()),
        Expr::Macro(m) => Some(path_string(&m.mac.path)),
        _ => None,
    }
}
pub(super) fn concatenated_key(expr: &Expr) -> Option<String> {
    fn part(expr: &Expr) -> String {
        match unwrap(expr) {
            Expr::Lit(ExprLit {
                lit: Lit::Str(s), ..
            }) => s.value(),
            Expr::Binary(b) if matches!(b.op, BinOp::Add(_)) => {
                format!("{}{}", part(&b.left), part(&b.right))
            }
            Expr::Call(c)
                if base_path(&c.func).as_deref() == Some("String::from") && c.args.len() == 1 =>
            {
                part(&c.args[0])
            }
            Expr::MethodCall(c)
                if c.args.is_empty()
                    && ["to_owned", "to_string", "clone"]
                        .contains(&c.method.to_string().as_str()) =>
            {
                part(&c.receiver)
            }
            e => format!("{{{}}}", text(e)),
        }
    }
    matches!(unwrap(expr),Expr::Binary(b) if matches!(b.op,BinOp::Add(_))).then(|| part(expr))
}
pub(super) fn flow(block: &Block) -> Vec<Value> {
    flow_at(block, 0)
}
fn flow_at(block: &Block, depth: usize) -> Vec<Value> {
    if depth >= 32 {
        return vec![json!({"type":"call","label":"Flow truncated after 32 levels"})];
    }
    block.stmts.iter().map(|s| match s {
        Stmt::Local(l) => {
            let mut v=json!({"type":"assign","label":text(&l.pat),"_span":span(l.span())});
            if let Some(init)=&l.init { v["label"]=json!(format!("{} = {}",text(&l.pat),flow_label(&init.expr))); let child=step(&init.expr,depth); if child["type"]=="if" || child["type"]=="loop" {return child;} }
            v
        }
        Stmt::Expr(e,_) => step(e,depth),
        Stmt::Macro(m) => json!({"type":if m.mac.path.is_ident("panic") {"throw"} else {"call"},"label":text(&m.mac),"_span":span(m.span())}),
        Stmt::Item(_) => json!({"type":"assign","label":"local declaration"}),
    }).collect()
}
fn flow_label(expr: &Expr) -> String {
    use syn::visit_mut::VisitMut;
    struct Signature;
    impl VisitMut for Signature {
        fn visit_expr_closure_mut(&mut self, closure: &mut ExprClosure) {
            *closure.body = Expr::Verbatim(quote::quote!({...}));
        }
    }
    let mut compact = expr.clone();
    Signature.visit_expr_mut(&mut compact);
    text(&compact)
}
fn body(expr: &Expr, depth: usize) -> Vec<Value> {
    if depth >= 32 {
        return vec![json!({"type":"call","label":"Flow truncated after 32 levels"})];
    }
    if let Expr::Block(b) = expr {
        flow_at(&b.block, depth)
    } else if let Expr::Async(b) = expr {
        flow_at(&b.block, depth)
    } else {
        vec![step(expr, depth)]
    }
}
fn step(expr: &Expr, depth: usize) -> Value {
    let mut value = match unwrap(expr) {
        Expr::If(e) => {
            json!({"type":"if","label":text(&e.cond),"then":flow_at(&e.then_branch,depth+1),"else":e.else_branch.as_ref().map(|(_,e)|body(e,depth+1)).unwrap_or_default()})
        }
        Expr::Match(e) => {
            json!({"type":"if","label":format!("match {}",text(&e.expr)),"then":e.arms.iter().map(|a| json!({"type":"if","label":text(&a.pat),"then":body(&a.body,depth+1)})).collect::<Vec<_>>()})
        }
        Expr::ForLoop(e) => {
            json!({"type":"loop","label":format!("for {} in {}",text(&e.pat),text(&e.expr)),"body":flow_at(&e.body,depth+1)})
        }
        Expr::While(e) => {
            json!({"type":"loop","label":text(&e.cond),"body":flow_at(&e.body,depth+1)})
        }
        Expr::Loop(e) => json!({"type":"loop","label":"loop","body":flow_at(&e.body,depth+1)}),
        Expr::Block(e) => json!({"type":"call","label":"block","body":flow_at(&e.block,depth+1)}),
        Expr::Async(e) => json!({"type":"call","label":"async","body":flow_at(&e.block,depth+1)}),
        Expr::Return(_) => json!({"type":"return","label":text(expr)}),
        _ => {
            let name = call_name(expr).unwrap_or_default();
            let kind = if name.contains("dispatch") {
                "dispatch"
            } else if name == "event" {
                "event"
            } else {
                "call"
            };
            let mut value = json!({"type":kind,"label":flow_label(expr)});
            let children = match unwrap(expr) {
                Expr::Call(c) => c.args.iter().collect::<Vec<_>>(),
                Expr::MethodCall(c) => c.args.iter().collect(),
                _ => vec![],
            };
            for arg in children {
                if let Expr::Closure(c) = arg {
                    value["type"] = json!("loop");
                    let mut children = body(&c.body, depth + 1);
                    if !matches!(c.body.as_ref(), Expr::Block(_) | Expr::Async(_)) {
                        for child in &mut children {
                            if child["type"] != "if" && child["type"] != "loop" {
                                child["type"] = json!("return");
                            }
                        }
                    }
                    value["body"] = json!(children);
                }
            }
            value
        }
    };
    value["_span"] = span(expr.span());
    value
}
fn span(span: proc_macro2::Span) -> Value {
    json!([
        span.start().line,
        span.start().column,
        span.end().line,
        span.end().column
    ])
}
#[derive(Default)]
pub(super) struct Metrics {
    pub branches: usize,
    pub statements: usize,
    pub loops: usize,
}
impl<'ast> Visit<'ast> for Metrics {
    fn visit_expr(&mut self, e: &'ast Expr) {
        match e {
            Expr::If(_) | Expr::While(_) | Expr::ForLoop(_) | Expr::Loop(_) | Expr::Try(_) => {
                self.branches += 1
            }
            Expr::Binary(b) if matches!(b.op, BinOp::And(_) | BinOp::Or(_)) => self.branches += 1,
            Expr::Match(m) => self.branches += m.arms.len().saturating_sub(1),
            _ => {}
        }
        syn::visit::visit_expr(self, e);
    }
    fn visit_stmt(&mut self, s: &'ast Stmt) {
        self.statements += 1;
        syn::visit::visit_stmt(self, s);
    }
    fn visit_expr_for_loop(&mut self, e: &'ast ExprForLoop) {
        self.loops += 1;
        syn::visit::visit_expr_for_loop(self, e);
    }
}

/// Expand only already-supported syntax macros for flow/metrics, under the same depth bound.
pub(super) fn expanded_block(source: &Source, module: &str, block: &Block) -> Block {
    use syn::visit_mut::VisitMut;
    struct Expand<'a> {
        source: &'a Source,
        module: &'a str,
        depth: usize,
        budget: usize,
    }
    impl Expand<'_> {
        fn expansion(&mut self, m: &Macro) -> Option<Expr> {
            if self.depth >= 16 || self.budget == 0 {
                return None;
            }
            let expressions = self.source.macro_expressions(self.module, m).ok()??;
            if expressions.len() > self.budget {
                return None;
            }
            self.budget -= expressions.len().max(1);
            let mut expression: Expr = syn::parse_quote_spanned!(m.span()=> { #(#expressions;)* });
            self.depth += 1;
            self.visit_expr_mut(&mut expression);
            self.depth -= 1;
            Some(expression)
        }
    }
    impl VisitMut for Expand<'_> {
        fn visit_stmt_mut(&mut self, stmt: &mut Stmt) {
            if let Stmt::Macro(m) = stmt
                && let Some(e) = self.expansion(&m.mac)
            {
                *stmt = Stmt::Expr(e, None);
                return;
            }
            syn::visit_mut::visit_stmt_mut(self, stmt);
        }
        fn visit_expr_mut(&mut self, expr: &mut Expr) {
            if let Expr::Macro(m) = expr
                && let Some(e) = self.expansion(&m.mac)
            {
                *expr = e;
                return;
            }
            syn::visit_mut::visit_expr_mut(self, expr);
        }
    }
    let mut result = block.clone();
    Expand {
        source,
        module,
        depth: 0,
        budget: 4096,
    }
    .visit_block_mut(&mut result);
    result
}

pub(super) fn call_chain<'a>(expr: &'a Expr, parts: &mut Vec<(String, Vec<&'a Expr>, Span)>) {
    match unwrap(expr) {
        Expr::MethodCall(c) => {
            call_chain(&c.receiver, parts);
            parts.push((c.method.to_string(), c.args.iter().collect(), c.span()));
        }
        Expr::Call(c) => {
            if let Some(path) = base_path(&c.func) {
                parts.push((
                    path.rsplit("::").next().unwrap_or("").into(),
                    c.args.iter().collect(),
                    c.span(),
                ));
            }
        }
        _ => {}
    }
}
