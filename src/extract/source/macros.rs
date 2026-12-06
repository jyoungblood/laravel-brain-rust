//! Bounded, syntax-only interpretation. Never invokes rustc or target macro code.
use super::*;
use proc_macro2::{Delimiter, TokenStream, TokenTree};
use syn::parse::{Parse, ParseStream, Parser};

struct Values(Vec<Expr>);
impl Parse for Values {
    fn parse(input: ParseStream<'_>) -> syn::Result<Self> {
        let mut values = vec![];
        while !input.is_empty() {
            if input.peek(token::Brace) {
                let content;
                braced!(content in input);
                while !content.is_empty() {
                    let _: Expr = content.parse()?;
                    content.parse::<Token![:]>()?;
                    let value: Values = content.call(one_value)?;
                    values.extend(value.0);
                    if !content.is_empty() {
                        content.parse::<Token![,]>()?;
                    }
                }
            } else if input.peek(token::Bracket) {
                let content;
                bracketed!(content in input);
                values.extend(content.parse::<Values>()?.0);
            } else {
                values.push(input.parse()?);
            }
            if !input.is_empty() {
                input.parse::<Token![,]>()?;
            }
        }
        Ok(Self(values))
    }
}
fn one_value(input: ParseStream<'_>) -> syn::Result<Values> {
    if input.peek(token::Brace) || input.peek(token::Bracket) {
        let group: TokenTree = input.parse()?;
        syn::parse2(TokenStream::from(group))
    } else {
        Ok(Values(vec![input.parse()?]))
    }
}
fn list(tokens: TokenStream) -> syn::Result<Vec<Expr>> {
    Ok(
        syn::punctuated::Punctuated::<Expr, Token![,]>::parse_terminated
            .parse2(tokens)?
            .into_iter()
            .collect(),
    )
}
fn props(input: ParseStream<'_>) -> syn::Result<Vec<Expr>> {
    let mut result = vec![];
    while !input.is_empty() {
        let first: Expr = input.parse()?;
        if input.peek(Token![=>]) {
            input.parse::<Token![=>]>()?;
            result.push(input.parse()?);
        } else {
            result.push(first);
        }
        if !input.is_empty() {
            input.parse::<Token![,]>()?;
        }
    }
    Ok(result)
}
fn fields(input: ParseStream<'_>) -> syn::Result<Vec<Expr>> {
    let mut expressions = vec![];
    while !input.is_empty() {
        let _key: Ident = input.parse()?;
        input.parse::<Token![:]>()?;
        expressions.push(input.parse()?);
        if !input.is_empty() {
            input.parse::<Token![,]>()?;
        }
    }
    Ok(expressions)
}
fn matching(input: ParseStream<'_>) -> syn::Result<Vec<Expr>> {
    let value: Expr = input.parse()?;
    input.parse::<Token![,]>()?;
    let _: Pat = input.call(Pat::parse_multi_with_leading_vert)?;
    let mut out = vec![value];
    if input.peek(Token![if]) {
        input.parse::<Token![if]>()?;
        out.push(input.parse()?);
    }
    if input.peek(Token![,]) {
        input.parse::<Token![,]>()?;
    }
    Ok(out)
}
fn tracing_arguments(input: ParseStream<'_>) -> syn::Result<Vec<Expr>> {
    let mut out = vec![];
    while !input.is_empty() {
        if input.peek(Token![?]) {
            input.parse::<Token![?]>()?;
        } else if input.peek(Token![%]) {
            input.parse::<Token![%]>()?;
        }
        // named fields use `field = ?expr`, unlike regular Rust assignments.
        if input.peek(Ident) && input.peek2(Token![=]) {
            let _: Ident = input.parse()?;
            input.parse::<Token![=]>()?;
            if input.peek(Token![?]) {
                input.parse::<Token![?]>()?;
            } else if input.peek(Token![%]) {
                input.parse::<Token![%]>()?;
            }
        }
        out.push(input.parse()?);
        if !input.is_empty() {
            input.parse::<Token![,]>()?;
        }
    }
    Ok(out)
}
fn substitute(
    tokens: TokenStream,
    bindings: &BTreeMap<String, TokenStream>,
) -> Option<TokenStream> {
    let mut out = TokenStream::new();
    let mut iter = tokens.into_iter();
    while let Some(t) = iter.next() {
        match t {
            TokenTree::Punct(p) if p.as_char() == '$' => {
                let TokenTree::Ident(i) = iter.next()? else {
                    return None;
                };
                out.extend(bindings.get(&i.to_string())?.clone());
            }
            TokenTree::Group(g) => {
                let mut group =
                    proc_macro2::Group::new(g.delimiter(), substitute(g.stream(), bindings)?);
                group.set_span(g.span());
                out.extend([TokenTree::Group(group)]);
            }
            t => out.extend([t]),
        }
    }
    Some(out)
}
// One unambiguous rule, comma-separated expr/path/ident captures. Repetitions,
// token munchers, multi-arm matching and generated declarations remain opaque.
fn forwarding(def: &ItemMacro, invocation: &Macro) -> Option<Vec<Expr>> {
    let mut parts = def.mac.tokens.clone().into_iter();
    let TokenTree::Group(matcher) = parts.next()? else {
        return None;
    };
    if !matches!(parts.next()?,TokenTree::Punct(p) if p.as_char()=='=')
        || !matches!(parts.next()?,TokenTree::Punct(p) if p.as_char()=='>')
    {
        return None;
    }
    let TokenTree::Group(body) = parts.next()? else {
        return None;
    };
    if parts.any(|t| !matches!(t,TokenTree::Punct(p) if p.as_char()==';')) {
        return None;
    }
    let mut captures = vec![];
    let mut ts = matcher.stream().into_iter();
    while let Some(t) = ts.next() {
        if !matches!(t,TokenTree::Punct(p) if p.as_char()=='$') {
            return None;
        }
        let TokenTree::Ident(id) = ts.next()? else {
            return None;
        };
        if !matches!(ts.next()?,TokenTree::Punct(p) if p.as_char()==':') {
            return None;
        }
        let TokenTree::Ident(kind) = ts.next()? else {
            return None;
        };
        if !["expr", "path", "ident"].contains(&kind.to_string().as_str()) {
            return None;
        }
        captures.push((id.to_string(), kind.to_string()));
        if let Some(t) = ts.next()
            && !matches!(t,TokenTree::Punct(p) if p.as_char()==',')
        {
            return None;
        }
    }
    let args = list(invocation.tokens.clone()).ok()?;
    if captures.len() != args.len() {
        return None;
    }
    let mut bindings = BTreeMap::new();
    for ((id, kind), arg) in captures.into_iter().zip(args) {
        if kind == "path" && !matches!(arg, Expr::Path(_)) {
            return None;
        }
        if kind == "ident" && !matches!(&arg,Expr::Path(p) if p.path.get_ident().is_some()) {
            return None;
        }
        bindings.insert(id, arg.to_token_stream());
    }
    let expanded = substitute(body.stream(), &bindings)?;
    let expr = syn::parse2::<Expr>(expanded.clone())
        .or_else(|_| {
            let g = proc_macro2::Group::new(Delimiter::Brace, expanded);
            syn::parse2(TokenStream::from(TokenTree::Group(g)))
        })
        .ok()?;
    Some(vec![expr])
}
impl Source {
    pub(super) fn macro_expressions(
        &self,
        module: &str,
        m: &Macro,
    ) -> std::result::Result<Option<Vec<Expr>>, String> {
        let raw = path_string(&m.path);
        let resolved = self.resolve(module, &raw).unwrap_or_default();
        let name = raw.rsplit("::").next().unwrap_or("");
        // A user macro shadowing a standard name must not inherit its semantics.
        let local = self
            .items
            .iter()
            .filter_map(|(i, owner, _)| {
                let Item::Macro(def) = i else { return None };
                (def.ident
                    .as_ref()
                    .is_some_and(|id| format!("{owner}::{id}") == resolved))
                .then_some(def)
            })
            .collect::<Vec<_>>();
        if !local.is_empty() {
            return Ok(if local.len() == 1 {
                forwarding(local[0], m)
            } else {
                None
            });
        }
        let builtin = (!raw.contains("::") && resolved == format!("{module}::{raw}"))
            || resolved.starts_with("std::")
            || resolved.starts_with("core::")
            || resolved.starts_with("alloc::");
        let parsed = if resolved == "serde_json::json" {
            syn::parse2::<Values>(m.tokens.clone()).map(|v| v.0)
        } else if resolved == "laravel::routing::resource" {
            self.resource_expression(module, m).map(|e| vec![e])
        } else if resolved == "laravel::db::values" {
            fields.parse2(m.tokens.clone())
        } else if builtin && name == "matches" {
            matching.parse2(m.tokens.clone())
        } else if resolved.starts_with("tracing::")
            && ["error", "warn", "info", "debug", "trace"].contains(&name)
        {
            tracing_arguments.parse2(m.tokens.clone())
        } else if ["laravel::inertia::props", "laravel::view::data"].contains(&resolved.as_str()) {
            props.parse2(m.tokens.clone())
        } else if builtin && name == "vec" {
            let group = proc_macro2::Group::new(Delimiter::Bracket, m.tokens.clone());
            syn::parse2::<Expr>(TokenStream::from(TokenTree::Group(group))).map(|e| vec![e])
        } else if builtin
            && [
                "format",
                "format_args",
                "print",
                "println",
                "eprint",
                "eprintln",
                "assert",
                "assert_eq",
                "assert_ne",
                "debug_assert",
                "debug_assert_eq",
                "panic",
                "todo",
                "unreachable",
                "dbg",
            ]
            .contains(&name)
            || resolved.starts_with("laravel::db::")
                && ["query", "statement", "select", "scalar", "raw"].contains(&name)
        {
            list(m.tokens.clone())
        } else if builtin
            && [
                "include_str",
                "include_bytes",
                "stringify",
                "concat",
                "line",
                "column",
                "file",
                "module_path",
                "env",
                "option_env",
            ]
            .contains(&name)
        {
            return Ok(Some(vec![]));
        } else {
            return Ok(None);
        };
        parsed
            .map(Some)
            .map_err(|e| format!("Unsupported arguments for {raw}: {e}"))
    }

    fn resource_expression(&self, module: &str, mac: &Macro) -> syn::Result<Expr> {
        let tree: UseTree = syn::parse2(mac.tokens.clone())?;
        let mut current = &tree;
        let mut path = Vec::new();
        let explicit = loop {
            match current {
                UseTree::Path(p) => {
                    path.push(p.ident.to_string());
                    current = &p.tree;
                }
                UseTree::Name(n) => {
                    path.push(n.ident.to_string());
                    break None;
                }
                UseTree::Group(g) => {
                    let names = g
                        .items
                        .iter()
                        .map(|item| match item {
                            UseTree::Name(n) => Ok(n.ident.to_string()),
                            _ => Err(syn::Error::new_spanned(
                                item,
                                "Expected a resource action name",
                            )),
                        })
                        .collect::<syn::Result<Vec<_>>>()?;
                    break Some(names);
                }
                _ => {
                    return Err(syn::Error::new_spanned(
                        current,
                        "Expected a resource handler module",
                    ));
                }
            }
        };
        let actions = [
            "index", "create", "store", "show", "edit", "update", "destroy",
        ];
        let raw = path.join("::");
        let target = self.resolve(module, &raw).unwrap_or_default();
        let selected = explicit.unwrap_or_else(|| {
            actions
                .iter()
                .filter(|action| self.functions.contains_key(&format!("{target}::{action}")))
                .map(|a| (*a).to_owned())
                .collect()
        });
        let mut seen = BTreeSet::new();
        for action in &selected {
            if !actions.contains(&action.as_str()) || !seen.insert(action) {
                return Err(syn::Error::new_spanned(
                    mac,
                    "Invalid or duplicate resource action",
                ));
            }
        }
        let start = path
            .iter()
            .rposition(|p| p == "handlers")
            .map_or(0, |p| p + 1);
        let resource_name = path[start..]
            .iter()
            .skip_while(|s| ["crate", "self", "super"].contains(&s.as_str()))
            .map(|s| s.trim_start_matches("r#").replace('_', "-"))
            .collect::<Vec<_>>()
            .join(".");
        if resource_name.is_empty() {
            return Err(syn::Error::new_spanned(mac, "Missing resource name"));
        }
        let name = LitStr::new(&resource_name, mac.path.span());
        let mut builder: Expr =
            syn::parse_quote_spanned!(mac.path.span()=> laravel::routing::Resource::new());
        for action in selected {
            let ident = Ident::new(&action, mac.path.span());
            let handler: syn::Path = syn::parse_str(&format!("{raw}::{action}"))?;
            builder = syn::parse_quote_spanned!(mac.path.span()=> #builder.#ident(#handler));
        }
        Ok(syn::parse_quote_spanned!(mac.path.span()=> route.resource(#name, #builder)))
    }
}
