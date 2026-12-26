//! Schema construction and parameter inference helpers shared across `usage-rs` and KDL loaders.

use std::collections::BTreeSet;

use serde_json::{Map, Value};

use crate::error::BridgeError;
use crate::model::{
    CommandEffect, MAX_COUNT_FLAG_REPEAT, ParameterBinding, ParameterDescriptor, ParameterType,
    ToolDescriptor, ToolNaming,
};

pub(crate) fn build_skip_set(skip_commands: &[String]) -> BTreeSet<String> {
    skip_commands
        .iter()
        .map(|entry| entry.trim().to_owned())
        .filter(|entry| !entry.is_empty())
        .collect()
}

pub(crate) fn ensure_unique_tool_names(tools: &[ToolDescriptor]) -> Result<(), BridgeError> {
    let mut seen = BTreeSet::new();
    for tool in tools {
        if !seen.insert(tool.name.as_str()) {
            return Err(BridgeError::DuplicateToolName {
                tool: tool.name.clone(),
            });
        }
    }
    Ok(())
}

pub(crate) fn format_tool_name(bin: &str, path: &[&str], naming: &ToolNaming) -> String {
    let sanitized_bin = sanitize_identifier(bin, "cli");
    let joined_path = path
        .iter()
        .map(|segment| sanitize_identifier(segment, "cmd"))
        .collect::<Vec<_>>()
        .join("_");

    match naming {
        ToolNaming::Bare => {
            if joined_path.is_empty() {
                sanitized_bin
            } else {
                joined_path
            }
        }
        ToolNaming::BinPrefixed => {
            if joined_path.is_empty() {
                sanitized_bin
            } else {
                format!("{sanitized_bin}_{joined_path}")
            }
        }
        ToolNaming::Prefixed(prefix) => {
            let clean_prefix = sanitize_identifier(prefix, "tool");
            if joined_path.is_empty() {
                clean_prefix
            } else {
                format!("{clean_prefix}_{joined_path}")
            }
        }
    }
}

pub(crate) fn sanitize_identifier(raw: &str, fallback: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut last_was_sep = false;
    for ch in raw.chars() {
        if ch.is_ascii_alphanumeric() {
            out.push(ch.to_ascii_lowercase());
            last_was_sep = false;
        } else if !last_was_sep && !out.is_empty() {
            out.push('_');
            last_was_sep = true;
        }
    }
    while out.ends_with('_') {
        out.pop();
    }
    if out.is_empty() {
        fallback.to_owned()
    } else if out.as_bytes()[0].is_ascii_digit() {
        format!("_{out}")
    } else {
        out
    }
}

pub(crate) fn unique_snake_key(raw: &str, used: &mut BTreeSet<String>) -> String {
    let base = sanitize_identifier(raw, "arg");
    if used.insert(base.clone()) {
        return base;
    }
    let mut suffix = 2_usize;
    loop {
        let candidate = format!("{base}_{suffix}");
        if used.insert(candidate.clone()) {
            return candidate;
        }
        suffix += 1;
    }
}

pub(crate) fn max_option_effect(
    lhs: Option<CommandEffect>,
    rhs: Option<CommandEffect>,
) -> Option<CommandEffect> {
    match (lhs, rhs) {
        (Some(a), Some(b)) => Some(a.max(b)),
        (Some(a), None) => Some(a),
        (None, Some(b)) => Some(b),
        (None, None) => None,
    }
}

pub(crate) fn infer_scalar_type_from_binding(binding_type: Option<&str>) -> ParameterType {
    let Some(raw) = binding_type else {
        return ParameterType::String;
    };
    let unwrapped = unwrap_container_type(raw);
    match unwrapped {
        "bool" => ParameterType::Boolean,
        "u8" | "u16" | "u32" | "u64" | "u128" | "usize" | "i8" | "i16" | "i32" | "i64" | "i128"
        | "isize" => ParameterType::Integer,
        "f32" | "f64" => ParameterType::Number,
        _ => ParameterType::String,
    }
}

fn unwrap_container_type(raw: &str) -> &str {
    let mut current = raw.trim();
    while let Some(inner) = strip_generic(current, "Option")
        .or_else(|| strip_generic(current, "Vec"))
        .or_else(|| strip_generic(current, "Box"))
    {
        current = inner.trim();
    }
    current.rsplit("::").next().unwrap_or(current)
}

fn strip_generic<'a>(raw: &'a str, wrapper: &str) -> Option<&'a str> {
    let end = raw.strip_suffix('>')?;
    let open_idx = end.find('<')?;
    let head = end[..open_idx].trim();
    let short_head = head.rsplit("::").next().unwrap_or(head);
    if short_head == wrapper {
        Some(&end[open_idx + 1..])
    } else {
        None
    }
}

pub(crate) fn scalar_to_array_type(scalar: ParameterType) -> ParameterType {
    match scalar {
        ParameterType::Integer | ParameterType::IntegerArray => ParameterType::IntegerArray,
        ParameterType::Number | ParameterType::NumberArray => ParameterType::NumberArray,
        ParameterType::String | ParameterType::Boolean | ParameterType::StringArray => {
            ParameterType::StringArray
        }
    }
}

pub(crate) fn build_json_schema(parameters: &[ParameterDescriptor]) -> Map<String, Value> {
    let mut properties = Map::new();
    let mut required = Vec::new();

    for param in parameters {
        let mut prop = Map::new();
        match param.param_type {
            ParameterType::String => {
                prop.insert("type".to_owned(), Value::String("string".to_owned()));
                if !param.choices.is_empty() {
                    prop.insert(
                        "enum".to_owned(),
                        Value::Array(param.choices.iter().cloned().map(Value::String).collect()),
                    );
                }
            }
            ParameterType::Boolean => {
                prop.insert("type".to_owned(), Value::String("boolean".to_owned()));
            }
            ParameterType::Integer => {
                prop.insert("type".to_owned(), Value::String("integer".to_owned()));
                if matches!(param.binding, ParameterBinding::CountFlag { .. }) {
                    prop.insert("minimum".to_owned(), Value::from(0));
                    prop.insert("maximum".to_owned(), Value::from(MAX_COUNT_FLAG_REPEAT));
                }
            }
            ParameterType::Number => {
                prop.insert("type".to_owned(), Value::String("number".to_owned()));
            }
            ParameterType::StringArray => {
                prop.insert("type".to_owned(), Value::String("array".to_owned()));
                let mut items = Map::new();
                items.insert("type".to_owned(), Value::String("string".to_owned()));
                if !param.choices.is_empty() {
                    items.insert(
                        "enum".to_owned(),
                        Value::Array(param.choices.iter().cloned().map(Value::String).collect()),
                    );
                }
                prop.insert("items".to_owned(), Value::Object(items));
            }
            ParameterType::IntegerArray => {
                prop.insert("type".to_owned(), Value::String("array".to_owned()));
                let mut items = Map::new();
                items.insert("type".to_owned(), Value::String("integer".to_owned()));
                prop.insert("items".to_owned(), Value::Object(items));
            }
            ParameterType::NumberArray => {
                prop.insert("type".to_owned(), Value::String("array".to_owned()));
                let mut items = Map::new();
                items.insert("type".to_owned(), Value::String("number".to_owned()));
                prop.insert("items".to_owned(), Value::Object(items));
            }
        }

        if let Some(description) = &param.description {
            prop.insert("description".to_owned(), Value::String(description.clone()));
        }

        if !param.defaults.is_empty() {
            if matches!(
                param.param_type,
                ParameterType::StringArray
                    | ParameterType::IntegerArray
                    | ParameterType::NumberArray
            ) {
                prop.insert(
                    "default".to_owned(),
                    Value::Array(param.defaults.iter().cloned().map(Value::String).collect()),
                );
            } else if let Some(first) = param.defaults.first() {
                let default_value = parse_default_value(first, param.param_type);
                prop.insert("default".to_owned(), default_value);
            }
        }

        properties.insert(param.name.clone(), Value::Object(prop));
        if param.required {
            required.push(Value::String(param.name.clone()));
        }
    }

    let mut schema = Map::new();
    schema.insert("type".to_owned(), Value::String("object".to_owned()));
    schema.insert("properties".to_owned(), Value::Object(properties));
    schema.insert("additionalProperties".to_owned(), Value::Bool(false));
    if !required.is_empty() {
        schema.insert("required".to_owned(), Value::Array(required));
    }
    schema
}

fn parse_default_value(raw: &str, param_type: ParameterType) -> Value {
    match param_type {
        ParameterType::Boolean => match raw {
            "true" => Value::Bool(true),
            "false" => Value::Bool(false),
            _ => Value::String(raw.to_owned()),
        },
        ParameterType::Integer => match raw.parse::<i64>() {
            Ok(parsed) => Value::from(parsed),
            Err(_) => Value::String(raw.to_owned()),
        },
        ParameterType::Number => match raw.parse::<f64>() {
            Ok(parsed) => match serde_json::Number::from_f64(parsed) {
                Some(number) => Value::Number(number),
                None => Value::String(raw.to_owned()),
            },
            Err(_) => Value::String(raw.to_owned()),
        },
        ParameterType::String
        | ParameterType::StringArray
        | ParameterType::IntegerArray
        | ParameterType::NumberArray => Value::String(raw.to_owned()),
    }
}
