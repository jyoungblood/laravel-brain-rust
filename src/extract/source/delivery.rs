//! Source declarations for mail and notification channels. No address, file, or template is evaluated.
use super::*;
use serde_json::{Value, json};
pub(super) fn derives(attrs: &[Attribute], name: &str) -> bool {
    attrs
        .iter()
        .filter(|a| a.path().is_ident("derive"))
        .filter_map(|a| {
            a.parse_args_with(syn::punctuated::Punctuated::<syn::Path, Token![,]>::parse_terminated)
                .ok()
        })
        .flatten()
        .any(|p| p.segments.last().is_some_and(|s| s.ident == name))
}
pub(super) fn mailable(item: &Item) -> Value {
    let Item::Struct(item) = item else {
        return json!({});
    };
    let mut data = json!({"attachments":[],"recipients":[],"dynamic":[]});
    for attr in item.attrs.iter().filter(|a| a.path().is_ident("mail")) {
        let _ = attr.parse_nested_meta(|meta| {
            let key = path_string(&meta.path);
            let expression: Expr = meta.value()?.parse()?;
            let value = super::metadata::constant(&expression);
            if value.is_null() || value.as_str().is_some_and(|s| s.contains('{')) {
                data["dynamic"].as_array_mut().unwrap().push(json!(key));
            }
            data[&key] = value;
            Ok(())
        });
    }
    for field in &item.fields {
        for attr in field.attrs.iter().filter(|a| a.path().is_ident("mail")) {
            let _ = attr.parse_nested_meta(|meta| {
                let role = path_string(&meta.path);
                let entry =
                    json!({"field":field.ident.as_ref().map(ToString::to_string),"role":role});
                data[if role == "attach" {
                    "attachments"
                } else {
                    "recipients"
                }]
                .as_array_mut()
                .unwrap()
                .push(entry);
                Ok(())
            });
        }
    }
    // Laravel Rust's derived default view/subject split acronym boundaries as well as words.
    let name = item.ident.to_string();
    let chars: Vec<_> = name.chars().collect();
    let mut words = Vec::<String>::new();
    for (i, &c) in chars.iter().enumerate() {
        if c == '_' {
            words.push(String::new());
            continue;
        }
        let split = c.is_uppercase()
            && i > 0
            && (chars[i - 1].is_lowercase()
                || chars[i - 1].is_ascii_digit()
                || (chars[i - 1].is_uppercase()
                    && chars.get(i + 1).is_some_and(|c| c.is_lowercase())));
        if let Some(word) = words.last_mut()
            && !split
        {
            word.push(c);
        } else {
            words.push(c.to_string());
        }
    }
    words.retain(|w| !w.is_empty());
    if data["view"].is_null() && data["text"].is_null() {
        data["view"] = json!(format!("mail.{}", words.join("-").to_lowercase()));
    }
    if data["subject"].is_null() {
        data["subject"] = json!(words.join(" "));
    }
    data
}
