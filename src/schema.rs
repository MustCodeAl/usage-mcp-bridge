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

pub(crate) fn normalize_negate_flag(raw: Option<&str>) -> Option<String> {
    let raw = raw?;
    if raw.starts_with('-') {
        Some(raw.to_owned())
    } else {
        Some(format!("--{raw}"))
    }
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
    } else if out.as_bytes().first().is_some_and(u8::is_ascii_digit) {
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
        suffix = suffix.saturating_add(1);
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

pub(crate) fn build_json_schema(parameters: &[ParameterDescriptor]) -> Map<String, Value> {
    let mut properties = Map::new();
    let mut required = Vec::new();

    for param in parameters {
        properties.insert(
            param.name.clone(),
            Value::Object(build_property_schema(param)),
        );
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

fn build_property_schema(param: &ParameterDescriptor) -> Map<String, Value> {
    let mut prop = Map::new();
    insert_type_schema(&mut prop, param);

    if let Some(description) = &param.description {
        prop.insert("description".to_owned(), Value::String(description.clone()));
    }
    if let Some(default_value) = build_default_value(param) {
        prop.insert("default".to_owned(), default_value);
    }
    prop
}

fn insert_type_schema(prop: &mut Map<String, Value>, param: &ParameterDescriptor) {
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
            insert_array_type_schema(prop, "string", &param.choices);
        }
        ParameterType::IntegerArray => {
            insert_array_type_schema(prop, "integer", &[]);
        }
        ParameterType::NumberArray => {
            insert_array_type_schema(prop, "number", &[]);
        }
    }
}

fn insert_array_type_schema(prop: &mut Map<String, Value>, item_type: &str, choices: &[String]) {
    prop.insert("type".to_owned(), Value::String("array".to_owned()));
    let mut items = Map::new();
    items.insert("type".to_owned(), Value::String(item_type.to_owned()));
    if !choices.is_empty() {
        items.insert(
            "enum".to_owned(),
            Value::Array(choices.iter().cloned().map(Value::String).collect()),
        );
    }
    prop.insert("items".to_owned(), Value::Object(items));
}

fn build_default_value(param: &ParameterDescriptor) -> Option<Value> {
    if param.defaults.is_empty() {
        return None;
    }
    match param.param_type {
        ParameterType::StringArray => Some(Value::Array(
            param.defaults.iter().cloned().map(Value::String).collect(),
        )),
        ParameterType::IntegerArray => Some(Value::Array(
            param
                .defaults
                .iter()
                .map(|raw| parse_default_value(raw, ParameterType::Integer))
                .collect(),
        )),
        ParameterType::NumberArray => Some(Value::Array(
            param
                .defaults
                .iter()
                .map(|raw| parse_default_value(raw, ParameterType::Number))
                .collect(),
        )),
        scalar => param
            .defaults
            .first()
            .map(|first| parse_default_value(first, scalar)),
    }
}

fn parse_default_value(raw: &str, param_type: ParameterType) -> Value {
    match param_type {
        ParameterType::Boolean => match raw {
            "true" => Value::Bool(true),
            "false" => Value::Bool(false),
            _ => Value::String(raw.to_owned()),
        },
        ParameterType::Integer => {
            if let Ok(num) = raw.parse::<i64>() {
                Value::from(num)
            } else {
                // Preserve symbolic CLI defaults (for example env vars) as raw strings.
                Value::String(raw.to_owned())
            }
        }
        ParameterType::Number => {
            if let Ok(num) = raw.parse::<f64>()
                && let Some(json_num) = serde_json::Number::from_f64(num)
            {
                Value::Number(json_num)
            } else {
                // Preserve non-JSON-number defaults (for example `inf`) as raw strings.
                Value::String(raw.to_owned())
            }
        }
        ParameterType::String
        | ParameterType::StringArray
        | ParameterType::IntegerArray
        | ParameterType::NumberArray => Value::String(raw.to_owned()),
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn param_with_defaults(param_type: ParameterType, defaults: &[&str]) -> ParameterDescriptor {
        ParameterDescriptor {
            name: "sample".to_owned(),
            description: None,
            param_type,
            required: false,
            choices: Vec::new(),
            accepted_choices: Vec::new(),
            strict_choices: false,
            ignore_case: false,
            defaults: defaults.iter().map(|value| (*value).to_owned()).collect(),
            binding: ParameterBinding::ValueFlag {
                flag: "--sample".to_owned(),
                multiple: matches!(
                    param_type,
                    ParameterType::StringArray
                        | ParameterType::IntegerArray
                        | ParameterType::NumberArray
                ),
                variadic: false,
                require_equals: false,
                delimiter: None,
            },
        }
    }

    #[test]
    fn typed_array_defaults_emit_json_numbers_and_preserve_symbolic_strings() {
        let int_schema = build_json_schema(&[param_with_defaults(
            ParameterType::IntegerArray,
            &["1", "2", "auto"],
        )]);
        assert_eq!(
            int_schema["properties"]["sample"]["default"],
            json!([1, 2, "auto"]),
            "IntegerArray defaults must parse integers and preserve symbolic strings"
        );

        let num_schema = build_json_schema(&[param_with_defaults(
            ParameterType::NumberArray,
            &["0.5", "inf"],
        )]);
        assert_eq!(
            num_schema["properties"]["sample"]["default"],
            json!([0.5, "inf"]),
            "NumberArray defaults must parse finite floats and preserve non-JSON values"
        );
    }
}
