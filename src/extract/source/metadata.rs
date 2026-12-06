//! Literal macro options. Unknown expressions stay unknown instead of becoming false facts.
use super::*;
use serde_json::{Value, json};
pub(super) fn flag(attrs: &[Attribute], name: &str, flag: &str) -> bool {
    attrs
        .iter()
        .filter(|a| a.path().segments.last().is_some_and(|s| s.ident == name))
        .filter_map(|a| {
            a.parse_args_with(syn::punctuated::Punctuated::<Meta, Token![,]>::parse_terminated)
                .ok()
        })
        .flatten()
        .any(|m| matches!(m,Meta::Path(p) if p.is_ident(flag)))
}
pub(super) fn constant(expr: &Expr) -> Value {
    match effects::unwrap(expr) {
        Expr::Lit(l) => match &l.lit {
            Lit::Int(i) => json!(i.base10_parse::<u64>().ok()),
            Lit::Bool(b) => json!(b.value),
            Lit::Str(s) => json!(s.value()),
            _ => Value::Null,
        },
        Expr::Array(a) => {
            let values: Vec<_> = a.elems.iter().map(constant).collect();
            if values.iter().any(Value::is_null) {
                Value::Null
            } else {
                json!(values)
            }
        }
        Expr::Call(c) => {
            let Some(path) = effects::base_path(&c.func) else {
                return Value::Null;
            };
            let Some(unit) = path
                .strip_prefix("std::time::Duration::")
                .or_else(|| path.strip_prefix("Duration::"))
            else {
                return Value::Null;
            };
            let value = c.args.first().map(constant).and_then(|v| v.as_u64());
            duration(unit, value)
        }
        Expr::MethodCall(c) if c.args.is_empty() => {
            duration(&c.method.to_string(), constant(&c.receiver).as_u64())
        }
        _ => Value::Null,
    }
}
fn duration(unit: &str, value: Option<u64>) -> Value {
    let Some(value) = value else {
        return Value::Null;
    };
    match unit {
        "from_secs" | "seconds" => json!(value),
        "minutes" => json!(value.checked_mul(60)),
        "hours" => json!(value.checked_mul(3600)),
        "days" => json!(value.checked_mul(86400)),
        "from_millis" | "milliseconds" => json!(value as f64 / 1000.0),
        "from_micros" | "microseconds" => json!(value as f64 / 1_000_000.0),
        "from_nanos" | "nanoseconds" => json!(value as f64 / 1_000_000_000.0),
        _ => Value::Null,
    }
}
