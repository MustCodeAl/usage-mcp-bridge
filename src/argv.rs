//! Deterministic translation from MCP JSON tool arguments into CLI `argv` tokens.

use std::collections::BTreeSet;

use serde_json::{Map, Value};
use usage_rs::spec::Spec;

use crate::error::BridgeError;
use crate::model::{
    MAX_COUNT_FLAG_REPEAT, McpOptions, ParameterBinding, ParameterDescriptor, ParameterType,
    ServerCatalog, ToolDescriptor,
};

#[derive(Clone, Copy)]
enum ValueArity {
    Single,
    Multiple,
}

#[derive(Clone, Copy)]
enum FlagAttachMode {
    DetachedOrAuto,
    RequireEquals,
}

#[derive(Clone, Copy)]
enum BoolValueSyntax {
    SwitchOnly,
    AcceptsEquals,
}

/// Translates an MCP tool call's JSON argument map into exact CLI `argv` tokens (excluding `argv[0]`)
/// ready to pass to `MyCli::parse_from(&argv)` or `tokio::process::Command::args(&argv)`.
///
/// # Errors
/// Returns [`BridgeError`] if `tool_name` is unknown, any unknown parameter key is supplied, a
/// required parameter is missing, a JSON value has an incompatible type, or a strict choice
/// constraint is violated.
pub fn arguments_to_argv(
    spec: &Spec<'_>,
    tool_name: &str,
    args: &Map<String, Value>,
    options: &McpOptions,
) -> Result<Vec<String>, BridgeError> {
    let catalog = ServerCatalog::from_usage_spec(spec, options)?;
    catalog.arguments_to_argv(tool_name, args)
}

impl ServerCatalog {
    /// Resolves `tool_name` in this catalog and translates `args` into CLI `argv` tokens
    /// (excluding `argv[0]`).
    ///
    /// # Errors
    /// Returns [`BridgeError`] if `tool_name` does not exist or any parameter fails validation.
    pub fn arguments_to_argv(
        &self,
        tool_name: &str,
        args: &Map<String, Value>,
    ) -> Result<Vec<String>, BridgeError> {
        let descriptor = self
            .tool(tool_name)
            .ok_or_else(|| BridgeError::UnknownTool {
                tool: tool_name.to_owned(),
            })?;
        descriptor.arguments_to_argv(args)
    }
}

impl ToolDescriptor {
    /// Translates `args` into exact CLI `argv` tokens (subcommand path, flags, optional `--`, and
    /// positionals) for this tool.
    ///
    /// # Errors
    /// Returns [`BridgeError`] if an unknown parameter is supplied, a required parameter is
    /// missing, a value has an incompatible JSON type, or a choice/count validation fails.
    pub fn arguments_to_argv(&self, args: &Map<String, Value>) -> Result<Vec<String>, BridgeError> {
        validate_known_parameters(&self.name, &self.parameters, args)?;

        let mut tokens = self.command_path.clone();
        append_flag_arguments(&self.name, &self.parameters, args, &mut tokens)?;
        append_positional_arguments(&self.name, &self.parameters, args, &mut tokens)?;
        Ok(tokens)
    }
}

fn validate_known_parameters(
    tool_name: &str,
    parameters: &[ParameterDescriptor],
    args: &Map<String, Value>,
) -> Result<(), BridgeError> {
    let known_keys: BTreeSet<&str> = parameters.iter().map(|param| param.name.as_str()).collect();

    for key in args.keys() {
        if !known_keys.contains(key.as_str()) {
            return Err(BridgeError::UnknownParameter {
                tool: tool_name.to_owned(),
                parameter: key.clone(),
            });
        }
    }
    Ok(())
}

fn append_flag_arguments(
    tool_name: &str,
    parameters: &[ParameterDescriptor],
    args: &Map<String, Value>,
    tokens: &mut Vec<String>,
) -> Result<(), BridgeError> {
    for param in parameters {
        if matches!(param.binding, ParameterBinding::Positional { .. }) {
            continue;
        }
        let value = args.get(&param.name).filter(|val| !val.is_null());
        match value {
            None if param.required => return Err(missing_required(tool_name, &param.name)),
            None => {}
            Some(val) => emit_flag_tokens(tool_name, param, val, tokens)?,
        }
    }
    Ok(())
}

fn append_positional_arguments(
    tool_name: &str,
    parameters: &[ParameterDescriptor],
    args: &Map<String, Value>,
    tokens: &mut Vec<String>,
) -> Result<(), BridgeError> {
    let mut positionals: Vec<(usize, &ParameterDescriptor)> = parameters
        .iter()
        .filter_map(|param| match param.binding {
            ParameterBinding::Positional { index, .. } => Some((index, param)),
            ParameterBinding::BoolFlag { .. }
            | ParameterBinding::CountFlag { .. }
            | ParameterBinding::ValueFlag { .. } => None,
        })
        .collect();
    positionals.sort_by_key(|(index, _)| *index);

    let mut pending_positionals: Vec<String> = Vec::new();
    let mut force_double_dash = false;

    for (_, param) in positionals {
        let ParameterBinding::Positional {
            variadic,
            requires_double_dash,
            ..
        } = param.binding
        else {
            continue;
        };
        let arity = if variadic {
            ValueArity::Multiple
        } else {
            ValueArity::Single
        };
        let value = args.get(&param.name).filter(|val| !val.is_null());
        match value {
            None if param.required => return Err(missing_required(tool_name, &param.name)),
            None => {}
            Some(val) => {
                let extracted = extract_value_tokens(tool_name, param, val, arity)?;
                if extracted.is_empty() && param.required {
                    return Err(missing_required(tool_name, &param.name));
                }
                if requires_double_dash && !extracted.is_empty() {
                    force_double_dash = true;
                }
                if extracted.iter().any(|tok| tok.starts_with('-')) {
                    force_double_dash = true;
                }
                pending_positionals.extend(extracted);
            }
        }
    }

    if !pending_positionals.is_empty() {
        if force_double_dash {
            tokens.push("--".to_owned());
        }
        tokens.extend(pending_positionals);
    }
    Ok(())
}

fn missing_required(tool: &str, parameter: &str) -> BridgeError {
    BridgeError::MissingRequired {
        tool: tool.to_owned(),
        parameter: parameter.to_owned(),
    }
}

fn invalid_type(tool: &str, parameter: &str, expected: &'static str) -> BridgeError {
    BridgeError::InvalidParameterType {
        tool: tool.to_owned(),
        parameter: parameter.to_owned(),
        expected,
    }
}

fn emit_flag_tokens(
    tool_name: &str,
    param: &ParameterDescriptor,
    value: &Value,
    argv: &mut Vec<String>,
) -> Result<(), BridgeError> {
    match &param.binding {
        ParameterBinding::BoolFlag {
            flag,
            negate,
            bool_value,
        } => {
            let syntax = if *bool_value {
                BoolValueSyntax::AcceptsEquals
            } else {
                BoolValueSyntax::SwitchOnly
            };
            emit_bool_flag(
                tool_name,
                &param.name,
                flag,
                negate.as_deref(),
                syntax,
                value,
                argv,
            )
        }
        ParameterBinding::CountFlag { flag } => {
            emit_count_flag(tool_name, &param.name, flag, value, argv)
        }
        ParameterBinding::ValueFlag { .. } => emit_value_flag(tool_name, param, value, argv),
        ParameterBinding::Positional { .. } => Ok(()),
    }
}

fn emit_bool_flag(
    tool_name: &str,
    param_name: &str,
    flag: &str,
    negate: Option<&str>,
    syntax: BoolValueSyntax,
    value: &Value,
    argv: &mut Vec<String>,
) -> Result<(), BridgeError> {
    let enabled = value
        .as_bool()
        .ok_or_else(|| invalid_type(tool_name, param_name, "boolean"))?;
    if enabled {
        argv.push(flag.to_owned());
    } else if let Some(neg_flag) = negate {
        argv.push(neg_flag.to_owned());
    } else if matches!(syntax, BoolValueSyntax::AcceptsEquals) && flag.starts_with("--") {
        argv.push(format!("{flag}=false"));
    }
    Ok(())
}

fn emit_count_flag(
    tool_name: &str,
    param_name: &str,
    flag: &str,
    value: &Value,
    argv: &mut Vec<String>,
) -> Result<(), BridgeError> {
    if let Some(count) = value.as_i64() {
        if count < 0 || count.cast_unsigned() > MAX_COUNT_FLAG_REPEAT {
            return Err(BridgeError::InvalidCount {
                tool: tool_name.to_owned(),
                parameter: param_name.to_owned(),
                count,
                max: MAX_COUNT_FLAG_REPEAT,
            });
        }
        for _ in 0..count {
            argv.push(flag.to_owned());
        }
        return Ok(());
    }
    if let Some(count) = value.as_u64() {
        return Err(BridgeError::InvalidValue {
            tool: tool_name.to_owned(),
            parameter: param_name.to_owned(),
            reason: format!("count `{count}` exceeds maximum supported {MAX_COUNT_FLAG_REPEAT}"),
        });
    }
    Err(invalid_type(tool_name, param_name, "non-negative integer"))
}

fn emit_value_flag(
    tool_name: &str,
    param: &ParameterDescriptor,
    value: &Value,
    argv: &mut Vec<String>,
) -> Result<(), BridgeError> {
    let ParameterBinding::ValueFlag {
        flag,
        multiple,
        variadic,
        require_equals,
        delimiter,
    } = &param.binding
    else {
        return Ok(());
    };

    let arity = if *multiple {
        ValueArity::Multiple
    } else {
        ValueArity::Single
    };
    let attach = if *require_equals {
        FlagAttachMode::RequireEquals
    } else {
        FlagAttachMode::DetachedOrAuto
    };
    let tokens = extract_value_tokens(tool_name, param, value, arity)?;
    if tokens.is_empty() {
        if param.required {
            return Err(missing_required(tool_name, &param.name));
        }
        return Ok(());
    }
    if *variadic && !*require_equals {
        if let Some(delim) = delimiter {
            let mut buf = [0u8; 4];
            let sep = delim.encode_utf8(&mut buf);
            let joined = tokens.join(sep);
            push_flag_value(argv, flag, &joined, FlagAttachMode::DetachedOrAuto);
        } else {
            argv.push(flag.clone());
            argv.extend(tokens);
        }
    } else {
        for token in tokens {
            push_flag_value(argv, flag, &token, attach);
        }
    }
    Ok(())
}

fn push_flag_value(argv: &mut Vec<String>, flag: &str, value: &str, mode: FlagAttachMode) {
    let use_equals = matches!(mode, FlagAttachMode::RequireEquals)
        || (flag.starts_with("--") && value.starts_with('-'));
    if use_equals {
        argv.push(format!("{flag}={value}"));
    } else {
        argv.push(flag.to_owned());
        argv.push(value.to_owned());
    }
}

fn extract_value_tokens(
    tool_name: &str,
    param: &ParameterDescriptor,
    value: &Value,
    arity: ValueArity,
) -> Result<Vec<String>, BridgeError> {
    match arity {
        ValueArity::Multiple => {
            let Value::Array(items) = value else {
                return Err(invalid_type(
                    tool_name,
                    &param.name,
                    expected_type_label(param.param_type),
                ));
            };
            let mut out = Vec::with_capacity(items.len());
            for item in items {
                let rendered = render_scalar(tool_name, param, item)?;
                validate_choice(tool_name, param, &rendered)?;
                out.push(rendered);
            }
            Ok(out)
        }
        ValueArity::Single => {
            let rendered = render_scalar(tool_name, param, value)?;
            validate_choice(tool_name, param, &rendered)?;
            Ok(vec![rendered])
        }
    }
}

fn render_scalar(
    tool_name: &str,
    param: &ParameterDescriptor,
    value: &Value,
) -> Result<String, BridgeError> {
    match param.param_type {
        ParameterType::Integer | ParameterType::IntegerArray => {
            if let Some(n) = value.as_i64() {
                Ok(n.to_string())
            } else if let Some(n) = value.as_u64() {
                Ok(n.to_string())
            } else {
                Err(invalid_type(tool_name, &param.name, "integer"))
            }
        }
        ParameterType::Number | ParameterType::NumberArray => value
            .as_number()
            .map(ToString::to_string)
            .ok_or_else(|| invalid_type(tool_name, &param.name, "number")),
        ParameterType::Boolean => value
            .as_bool()
            .map(|b| b.to_string())
            .ok_or_else(|| invalid_type(tool_name, &param.name, "boolean")),
        ParameterType::String | ParameterType::StringArray => value
            .as_str()
            .map(str::to_owned)
            .ok_or_else(|| invalid_type(tool_name, &param.name, "string")),
    }
}

fn validate_choice(
    tool_name: &str,
    param: &ParameterDescriptor,
    value: &str,
) -> Result<(), BridgeError> {
    if !param.strict_choices || param.accepted_choices.is_empty() {
        return Ok(());
    }
    let matched = param.accepted_choices.iter().any(|candidate| {
        if param.ignore_case {
            candidate.eq_ignore_ascii_case(value)
        } else {
            candidate == value
        }
    });
    if matched {
        Ok(())
    } else {
        let allowed = if param.choices.is_empty() {
            param.accepted_choices.clone()
        } else {
            param.choices.clone()
        };
        Err(BridgeError::InvalidChoice {
            tool: tool_name.to_owned(),
            parameter: param.name.clone(),
            value: value.to_owned(),
            allowed,
        })
    }
}

const fn expected_type_label(param_type: ParameterType) -> &'static str {
    match param_type {
        ParameterType::String => "string",
        ParameterType::Boolean => "boolean",
        ParameterType::Integer => "integer",
        ParameterType::Number => "number",
        ParameterType::StringArray => "array of strings",
        ParameterType::IntegerArray => "array of integers",
        ParameterType::NumberArray => "array of numbers",
    }
}
