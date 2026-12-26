//! Extractor turning a compiled `usage-rs` [`Spec`] into a [`ServerCatalog`].

use std::collections::BTreeSet;

use usage_rs::spec::{ArgMeta, CommandMeta, FlagMeta, Spec};
use usage_rs::{ArgAction, DoubleDash};

use crate::error::BridgeError;
use crate::model::{
    CommandEffect, GlobalFlagPolicy, McpOptions, ParameterBinding, ParameterDescriptor,
    ParameterType, ParentCommandPolicy, ServerCatalog, ToolAnnotationsSpec, ToolDescriptor,
};
use crate::schema::{
    build_json_schema, build_skip_set, ensure_unique_tool_names, format_tool_name,
    infer_scalar_type_from_binding, max_option_effect, scalar_to_array_type, unique_snake_key,
};

impl ServerCatalog {
    /// Extracts a [`ServerCatalog`] directly from a compiled `usage-rs` [`Spec`].
    ///
    /// # Errors
    /// Returns [`BridgeError::DuplicateToolName`] if two visible commands resolve to the same MCP
    /// tool name.
    pub fn from_usage_spec(spec: &Spec<'_>, options: &McpOptions) -> Result<Self, BridgeError> {
        extract_catalog_from_usage_spec(spec, options)
    }
}

/// Extracts all visible MCP [`ToolDescriptor`] entries from a `usage-rs` [`Spec`].
///
/// # Errors
/// Returns [`BridgeError::DuplicateToolName`] if two visible commands resolve to the same MCP
/// tool name.
pub fn tool_descriptors_from_spec(
    spec: &Spec<'_>,
    options: &McpOptions,
) -> Result<Vec<ToolDescriptor>, BridgeError> {
    Ok(ServerCatalog::from_usage_spec(spec, options)?.tools)
}

fn extract_catalog_from_usage_spec(
    spec: &Spec<'_>,
    options: &McpOptions,
) -> Result<ServerCatalog, BridgeError> {
    let bin = spec.bin.unwrap_or(spec.name);
    let name = if spec.name.is_empty() { bin } else { spec.name };
    let version = spec.version.unwrap_or("0.1.0").to_owned();
    let instructions = spec
        .about
        .or(spec.root.about())
        .or(spec.long_about)
        .or(spec.root.long_about())
        .map_or_else(
            || format!("MCP server generated from `{name}` CLI specification."),
            str::to_owned,
        );

    let skip = build_skip_set(&options.skip_commands);
    let mut path = Vec::new();
    let mut inherited_globals: Vec<&FlagMeta<'_>> = Vec::new();
    let mut tools = Vec::new();

    collect_usage_root(
        spec,
        options,
        &skip,
        &mut path,
        &mut inherited_globals,
        &mut tools,
    );

    ensure_unique_tool_names(&tools)?;

    Ok(ServerCatalog {
        name: if name.is_empty() {
            "usage-cli".to_owned()
        } else {
            name.to_owned()
        },
        bin: if bin.is_empty() {
            "usage-cli".to_owned()
        } else {
            bin.to_owned()
        },
        version,
        instructions,
        tools,
    })
}

fn collect_usage_root<'a>(
    spec: &'a Spec<'a>,
    options: &McpOptions,
    skip: &BTreeSet<String>,
    path: &mut Vec<&'a str>,
    inherited_globals: &mut Vec<&'a FlagMeta<'a>>,
    out: &mut Vec<ToolDescriptor>,
) {
    let root = spec.root;
    let visible_subs: Vec<&'a CommandMeta<'a>> = root
        .subcommands()
        .iter()
        .copied()
        .filter(|sub| is_visible_usage_subcommand(sub))
        .collect();

    let prev_len = inherited_globals.len();
    if options.global_flags == GlobalFlagPolicy::Include {
        for flag in root.flags() {
            if is_exportable_usage_flag(flag) && flag.flag().global {
                inherited_globals.push(flag);
            }
        }
    }

    if visible_subs.is_empty() {
        out.push(build_usage_tool(spec, root, &[], &[], options));
    } else {
        for sub in visible_subs {
            collect_usage_subcommand(spec, sub, options, skip, path, inherited_globals, out);
        }
        if options.parent_commands == ParentCommandPolicy::IncludeWhenCallable
            && !root.subcommand_required()
            && has_exportable_usage_inputs(root)
        {
            out.push(build_usage_tool(spec, root, &[], &[], options));
        }
    }

    inherited_globals.truncate(prev_len);
}

fn collect_usage_subcommand<'a>(
    spec: &'a Spec<'a>,
    cmd: &'a CommandMeta<'a>,
    options: &McpOptions,
    skip: &BTreeSet<String>,
    path: &mut Vec<&'a str>,
    inherited_globals: &mut Vec<&'a FlagMeta<'a>>,
    out: &mut Vec<ToolDescriptor>,
) {
    let name = cmd.cmd().name;
    if skip.contains(name) {
        return;
    }

    path.push(name);
    let full_path = path.join(" ");
    if !skip.contains(&full_path) {
        let visible_subs: Vec<&'a CommandMeta<'a>> = cmd
            .subcommands()
            .iter()
            .copied()
            .filter(|sub| is_visible_usage_subcommand(sub))
            .collect();

        if visible_subs.is_empty() {
            out.push(build_usage_tool(
                spec,
                cmd,
                path,
                inherited_globals,
                options,
            ));
        } else {
            let prev_len = inherited_globals.len();
            if options.global_flags == GlobalFlagPolicy::Include {
                for flag in cmd.flags() {
                    if is_exportable_usage_flag(flag) && flag.flag().global {
                        inherited_globals.push(flag);
                    }
                }
            }
            for sub in visible_subs {
                collect_usage_subcommand(spec, sub, options, skip, path, inherited_globals, out);
            }
            inherited_globals.truncate(prev_len);

            if options.parent_commands == ParentCommandPolicy::IncludeWhenCallable
                && !cmd.subcommand_required()
                && has_exportable_usage_inputs(cmd)
            {
                out.push(build_usage_tool(
                    spec,
                    cmd,
                    path,
                    inherited_globals,
                    options,
                ));
            }
        }
    }
    path.pop();
}

fn is_visible_usage_subcommand(cmd: &CommandMeta<'_>) -> bool {
    !cmd.hide() && !cmd.cmd().name.is_empty() && cmd.cmd().name != "help"
}

fn is_exportable_usage_flag(flag: &FlagMeta<'_>) -> bool {
    !flag.hide() && !flag.builtin() && flag.flag().action == ArgAction::Set
}

fn has_exportable_usage_inputs(cmd: &CommandMeta<'_>) -> bool {
    cmd.flags().iter().any(is_exportable_usage_flag) || cmd.args().iter().any(|arg| !arg.hide())
}

fn build_usage_tool(
    spec: &Spec<'_>,
    cmd: &CommandMeta<'_>,
    path: &[&str],
    inherited_globals: &[&FlagMeta<'_>],
    options: &McpOptions,
) -> ToolDescriptor {
    let bin = spec.bin.unwrap_or(spec.name);
    let tool_name = format_tool_name(bin, path, &options.naming);
    let root_about = if path.is_empty() { spec.about } else { None };
    let description = cmd.about().or(cmd.long_about()).or(root_about).map_or_else(
        || {
            if path.is_empty() {
                format!("Run `{bin}`.")
            } else {
                format!("Run `{bin} {}`.", path.join(" "))
            }
        },
        str::to_owned,
    );

    let mut parameters = Vec::new();
    let mut used_keys = BTreeSet::new();
    let mut max_effect = cmd.effect().map(CommandEffect::from);

    let mut all_flags: Vec<&FlagMeta<'_>> = cmd
        .flags()
        .iter()
        .filter(|flag| is_exportable_usage_flag(flag))
        .collect();

    if options.global_flags == GlobalFlagPolicy::Include {
        for global in inherited_globals {
            if !all_flags
                .iter()
                .any(|existing| flags_share_identity(existing, global))
            {
                all_flags.push(global);
            }
        }
    }

    for flag in all_flags {
        max_effect = max_option_effect(max_effect, flag.effect().map(CommandEffect::from));
        if let Some(param) = usage_flag_to_parameter(flag, &mut used_keys) {
            parameters.push(param);
        }
    }

    for (index, arg) in cmd.args().iter().enumerate() {
        if arg.hide() {
            continue;
        }
        parameters.push(usage_arg_to_parameter(arg, index, &mut used_keys));
    }

    let annotations = ToolAnnotationsSpec::from_effect(max_effect, options.open_world_hint);
    let input_schema = build_json_schema(&parameters);

    ToolDescriptor {
        name: tool_name,
        description,
        command_path: path.iter().map(|segment| (*segment).to_owned()).collect(),
        effect: max_effect,
        annotations,
        parameters,
        input_schema,
    }
}

fn flags_share_identity(lhs: &FlagMeta<'_>, rhs: &FlagMeta<'_>) -> bool {
    let lf = lhs.flag();
    let rf = rhs.flag();
    if lf.key != 0 && lf.key == rf.key {
        return true;
    }
    if !lf.longs.is_empty() && lf.longs.iter().any(|l| rf.longs.contains(l)) {
        return true;
    }
    if !lf.shorts.is_empty() && lf.shorts.iter().any(|s| rf.shorts.contains(s)) {
        return true;
    }
    !lf.name.is_empty() && lf.name == rf.name
}

fn usage_flag_to_parameter(
    flag_meta: &FlagMeta<'_>,
    used_keys: &mut BTreeSet<String>,
) -> Option<ParameterDescriptor> {
    let flag = flag_meta.flag();
    let canonical_flag = if let Some(long) = flag.longs.first() {
        format!("--{long}")
    } else if let Some(&short) = flag.shorts.first() {
        format!("-{}", char::from(short))
    } else {
        return None;
    };

    let raw_name = flag
        .longs
        .first()
        .copied()
        .filter(|name| !name.is_empty())
        .or_else(|| (!flag.name.is_empty()).then_some(flag.name))
        .unwrap_or(canonical_flag.trim_start_matches('-'));

    let key = unique_snake_key(raw_name, used_keys);
    let description = flag_meta
        .help()
        .or(flag_meta.long_help())
        .map(str::to_owned);
    let multiple = flag_meta.repeatable() || flag.variadic;
    let defaults = if flag_meta.hide_default_value() {
        Vec::new()
    } else {
        flag_meta
            .default()
            .iter()
            .map(|value| (*value).to_owned())
            .collect()
    };

    let (param_type, binding, choices, accepted_choices, strict_choices) = if flag_meta.count() {
        (
            ParameterType::Integer,
            ParameterBinding::CountFlag {
                flag: canonical_flag,
            },
            Vec::new(),
            Vec::new(),
            false,
        )
    } else if !flag.takes_value {
        let negate = flag.negate.map(|neg| format!("--{neg}"));
        (
            ParameterType::Boolean,
            ParameterBinding::BoolFlag {
                flag: canonical_flag,
                negate,
                bool_value: flag.bool_value,
            },
            Vec::new(),
            Vec::new(),
            false,
        )
    } else {
        let scalar_type = infer_scalar_type_from_binding(flag.binding_type.map(|ty| ty.name()));
        let param_type = if multiple {
            scalar_to_array_type(scalar_type)
        } else {
            scalar_type
        };
        let choices: Vec<String> = if flag_meta.hide_possible_values() {
            Vec::new()
        } else {
            flag_meta
                .choices()
                .iter()
                .map(|choice| (*choice).to_owned())
                .collect()
        };
        let accepted_choices: Vec<String> = if flag_meta.accepted_choices().is_empty() {
            choices.clone()
        } else {
            flag_meta
                .accepted_choices()
                .iter()
                .map(|choice| (*choice).to_owned())
                .collect()
        };
        let strict_choices = !accepted_choices.is_empty() && !flag_meta.allow_unknown_choices();
        let binding = ParameterBinding::ValueFlag {
            flag: canonical_flag,
            multiple,
            variadic: flag.variadic,
            require_equals: flag.require_equals,
            delimiter: flag_meta
                .delimiter()
                .or_else(|| flag.delimiter.map(char::from)),
        };
        (
            param_type,
            binding,
            choices,
            accepted_choices,
            strict_choices,
        )
    };

    Some(ParameterDescriptor {
        name: key,
        description,
        param_type,
        required: flag_meta.required(),
        choices,
        accepted_choices,
        strict_choices,
        ignore_case: flag_meta.ignore_case(),
        defaults,
        binding,
    })
}

fn usage_arg_to_parameter(
    arg_meta: &ArgMeta<'_>,
    index: usize,
    used_keys: &mut BTreeSet<String>,
) -> ParameterDescriptor {
    let arg = arg_meta.arg();
    let raw_name = if !arg.name.is_empty() {
        arg.name
    } else {
        arg_meta.value_names().first().copied().unwrap_or("arg")
    };
    let key = unique_snake_key(raw_name, used_keys);
    let description = arg_meta.help().or(arg_meta.long_help()).map(str::to_owned);
    let param_type = if arg.var {
        ParameterType::StringArray
    } else {
        ParameterType::String
    };
    let choices: Vec<String> = if arg_meta.hide_possible_values() {
        Vec::new()
    } else {
        arg_meta
            .choices()
            .iter()
            .map(|choice| (*choice).to_owned())
            .collect()
    };
    let accepted_choices: Vec<String> = if arg_meta.accepted_choices().is_empty() {
        choices.clone()
    } else {
        arg_meta
            .accepted_choices()
            .iter()
            .map(|choice| (*choice).to_owned())
            .collect()
    };
    let strict_choices = !accepted_choices.is_empty() && !arg_meta.allow_unknown_choices();
    let defaults = if arg_meta.hide_default_value() {
        Vec::new()
    } else {
        arg_meta
            .default()
            .iter()
            .map(|value| (*value).to_owned())
            .collect()
    };

    ParameterDescriptor {
        name: key,
        description,
        param_type,
        required: arg_meta.required() || arg.required,
        choices,
        accepted_choices,
        strict_choices,
        ignore_case: arg_meta.ignore_case(),
        defaults,
        binding: ParameterBinding::Positional {
            index,
            variadic: arg.var,
            requires_double_dash: arg.double_dash == DoubleDash::Required,
        },
    }
}
