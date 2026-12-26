//! Optional `.usage.kdl` specification loader backed by `usage-lib`.

use std::collections::BTreeSet;
use std::path::Path;

use usage::spec::arg::{SpecArg, SpecDoubleDashChoices};
use usage::spec::cmd::SpecCommand;
use usage::spec::effect::SpecCommandEffect;
use usage::spec::flag::SpecFlag;

use crate::error::BridgeError;
use crate::model::{
    CommandEffect, GlobalFlagPolicy, McpOptions, ParameterBinding, ParameterDescriptor,
    ParameterType, ParentCommandPolicy, ServerCatalog, ToolAnnotationsSpec, ToolDescriptor,
};
use crate::schema::{
    build_json_schema, build_skip_set, ensure_unique_tool_names, format_tool_name,
    max_option_effect, unique_snake_key,
};

#[derive(Clone, Copy)]
enum ChoiceVisibility {
    Visible,
    Hidden,
}

impl From<SpecCommandEffect> for CommandEffect {
    fn from(value: SpecCommandEffect) -> Self {
        match value {
            SpecCommandEffect::Read => Self::Read,
            SpecCommandEffect::Write => Self::Write,
            SpecCommandEffect::Destructive => Self::Destructive,
        }
    }
}

impl ServerCatalog {
    /// Parses a `.usage.kdl` specification string and extracts a [`ServerCatalog`].
    ///
    /// # Errors
    /// Returns [`BridgeError::KdlParse`] if `kdl` is invalid, or [`BridgeError::DuplicateToolName`]
    /// if two visible commands collide on the same MCP tool name.
    pub fn from_kdl_str(kdl: &str, options: &McpOptions) -> Result<Self, BridgeError> {
        let spec: usage::Spec = kdl
            .parse()
            .map_err(|err| BridgeError::KdlParse(Box::new(err)))?;
        Self::from_kdl_spec(&spec, options)
    }

    /// Reads and parses a `.usage.kdl` file from disk and extracts a [`ServerCatalog`].
    ///
    /// # Errors
    /// Returns [`BridgeError::KdlParse`] if reading or parsing fails, or
    /// [`BridgeError::DuplicateToolName`] if two visible commands collide.
    pub fn from_kdl_file(
        path: impl AsRef<Path>,
        options: &McpOptions,
    ) -> Result<Self, BridgeError> {
        let spec = usage::Spec::parse_file(path.as_ref())
            .map_err(|err| BridgeError::KdlParse(Box::new(err)))?;
        Self::from_kdl_spec(&spec, options)
    }

    /// Extracts a [`ServerCatalog`] from an already-parsed [`usage::Spec`].
    ///
    /// # Errors
    /// Returns [`BridgeError::DuplicateToolName`] if two visible commands collide on the same MCP
    /// tool name.
    pub fn from_kdl_spec(spec: &usage::Spec, options: &McpOptions) -> Result<Self, BridgeError> {
        let bin = if !spec.bin.is_empty() {
            spec.bin.as_str()
        } else if !spec.name.is_empty() {
            spec.name.as_str()
        } else {
            "usage-cli"
        };
        let name = if spec.name.is_empty() {
            bin
        } else {
            spec.name.as_str()
        };
        let version = spec.version.as_deref().unwrap_or("0.1.0").to_owned();
        let instructions = spec
            .about
            .as_deref()
            .or(spec.cmd.help.as_deref())
            .or(spec.about_long.as_deref())
            .map_or_else(
                || format!("MCP server generated from `{name}` Usage CLI specification."),
                str::to_owned,
            );

        let skip = build_skip_set(&options.skip_commands);
        let mut path = Vec::new();
        let mut inherited_globals: Vec<&SpecFlag> = Vec::new();
        let mut tools = Vec::new();

        collect_kdl_root(
            spec,
            bin,
            options,
            &skip,
            &mut path,
            &mut inherited_globals,
            &mut tools,
        );

        ensure_unique_tool_names(&tools)?;

        Ok(Self {
            name: name.to_owned(),
            bin: bin.to_owned(),
            version,
            instructions,
            tools,
        })
    }
}

/// Extracts all visible MCP [`ToolDescriptor`] entries from a `.usage.kdl` specification string.
///
/// # Errors
/// Returns [`BridgeError::KdlParse`] if `kdl` cannot be parsed, or
/// [`BridgeError::DuplicateToolName`] if two visible commands collide.
pub fn tool_descriptors_from_kdl(
    kdl: &str,
    options: &McpOptions,
) -> Result<Vec<ToolDescriptor>, BridgeError> {
    Ok(ServerCatalog::from_kdl_str(kdl, options)?.tools)
}

fn collect_kdl_root<'a>(
    spec: &'a usage::Spec,
    bin: &str,
    options: &McpOptions,
    skip: &BTreeSet<String>,
    path: &mut Vec<&'a str>,
    inherited_globals: &mut Vec<&'a SpecFlag>,
    out: &mut Vec<ToolDescriptor>,
) {
    let root = &spec.cmd;
    let visible_subs: Vec<(&'a str, &'a SpecCommand)> = root
        .subcommands
        .iter()
        .filter(|(sub_name, sub)| is_visible_kdl_subcommand(sub_name, sub))
        .map(|(sub_name, sub)| (sub_name.as_str(), sub))
        .collect();

    let prev_len = inherited_globals.len();
    if options.global_flags == GlobalFlagPolicy::Include {
        for flag in &root.flags {
            if !flag.hide && flag.global {
                inherited_globals.push(flag);
            }
        }
    }

    if visible_subs.is_empty() {
        out.push(build_kdl_tool(spec, bin, root, &[], &[], options));
    } else {
        for (sub_name, sub) in visible_subs {
            collect_kdl_subcommand(
                spec,
                bin,
                sub_name,
                sub,
                options,
                skip,
                path,
                inherited_globals,
                out,
            );
        }
        if options.parent_commands == ParentCommandPolicy::IncludeWhenCallable
            && !root.subcommand_required
            && has_exportable_kdl_inputs(root)
        {
            out.push(build_kdl_tool(spec, bin, root, &[], &[], options));
        }
    }

    inherited_globals.truncate(prev_len);
}

#[expect(
    clippy::too_many_arguments,
    reason = "internal recursive tree walk threading borrowed traversal accumulators"
)]
fn collect_kdl_subcommand<'a>(
    spec: &'a usage::Spec,
    bin: &str,
    sub_name: &'a str,
    cmd: &'a SpecCommand,
    options: &McpOptions,
    skip: &BTreeSet<String>,
    path: &mut Vec<&'a str>,
    inherited_globals: &mut Vec<&'a SpecFlag>,
    out: &mut Vec<ToolDescriptor>,
) {
    if skip.contains(sub_name) {
        return;
    }
    path.push(sub_name);
    let full_path = path.join(" ");
    if !skip.contains(&full_path) {
        let visible_subs: Vec<(&'a str, &'a SpecCommand)> = cmd
            .subcommands
            .iter()
            .filter(|(child_name, child)| is_visible_kdl_subcommand(child_name, child))
            .map(|(child_name, child)| (child_name.as_str(), child))
            .collect();

        if visible_subs.is_empty() {
            out.push(build_kdl_tool(
                spec,
                bin,
                cmd,
                path,
                inherited_globals,
                options,
            ));
        } else {
            let prev_len = inherited_globals.len();
            if options.global_flags == GlobalFlagPolicy::Include {
                for flag in &cmd.flags {
                    if !flag.hide && flag.global {
                        inherited_globals.push(flag);
                    }
                }
            }
            for (child_name, child) in visible_subs {
                collect_kdl_subcommand(
                    spec,
                    bin,
                    child_name,
                    child,
                    options,
                    skip,
                    path,
                    inherited_globals,
                    out,
                );
            }
            inherited_globals.truncate(prev_len);

            if options.parent_commands == ParentCommandPolicy::IncludeWhenCallable
                && !cmd.subcommand_required
                && has_exportable_kdl_inputs(cmd)
            {
                out.push(build_kdl_tool(
                    spec,
                    bin,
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

fn is_visible_kdl_subcommand(name: &str, cmd: &SpecCommand) -> bool {
    !cmd.hide && !name.is_empty() && name != "help"
}

fn has_exportable_kdl_inputs(cmd: &SpecCommand) -> bool {
    cmd.flags.iter().any(|flag| !flag.hide) || cmd.args.iter().any(|arg| !arg.hide)
}

fn build_kdl_tool(
    spec: &usage::Spec,
    bin: &str,
    cmd: &SpecCommand,
    path: &[&str],
    inherited_globals: &[&SpecFlag],
    options: &McpOptions,
) -> ToolDescriptor {
    let tool_name = format_tool_name(bin, path, &options.naming);
    let root_about = if path.is_empty() {
        spec.about.as_deref()
    } else {
        None
    };
    let description = cmd
        .help
        .as_deref()
        .or(cmd.help_long.as_deref())
        .or(root_about)
        .map_or_else(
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
    let mut max_effect = cmd.max_effect().map(CommandEffect::from);

    let mut all_flags: Vec<&SpecFlag> = cmd.flags.iter().filter(|flag| !flag.hide).collect();
    if options.global_flags == GlobalFlagPolicy::Include {
        for global in inherited_globals {
            if !all_flags
                .iter()
                .any(|existing| kdl_flags_share_identity(existing, global))
            {
                all_flags.push(global);
            }
        }
    }

    for flag in all_flags {
        max_effect = max_option_effect(max_effect, flag.effect.map(CommandEffect::from));
        if let Some(arg) = &flag.arg {
            max_effect = max_option_effect(max_effect, arg.effect.map(CommandEffect::from));
        }
        if let Some(param) = kdl_flag_to_parameter(flag, &mut used_keys) {
            parameters.push(param);
        }
    }

    for (index, arg) in cmd.args.iter().enumerate() {
        if arg.hide {
            continue;
        }
        max_effect = max_option_effect(max_effect, arg.effect.map(CommandEffect::from));
        parameters.push(kdl_arg_to_parameter(arg, index, &mut used_keys));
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

fn kdl_flags_share_identity(lhs: &SpecFlag, rhs: &SpecFlag) -> bool {
    if !lhs.long.is_empty() && lhs.long.iter().any(|l| rhs.long.contains(l)) {
        return true;
    }
    if !lhs.short.is_empty() && lhs.short.iter().any(|s| rhs.short.contains(s)) {
        return true;
    }
    !lhs.name.is_empty() && lhs.name == rhs.name
}

fn kdl_flag_to_parameter(
    flag: &SpecFlag,
    used_keys: &mut BTreeSet<String>,
) -> Option<ParameterDescriptor> {
    let canonical_flag = if let Some(long) = flag.long.first() {
        format!("--{long}")
    } else if let Some(&short) = flag.short.first() {
        format!("-{short}")
    } else {
        return None;
    };

    let raw_name = flag
        .long
        .first()
        .map(String::as_str)
        .filter(|name| !name.is_empty())
        .or_else(|| (!flag.name.is_empty()).then_some(flag.name.as_str()))
        .unwrap_or(canonical_flag.trim_start_matches('-'));

    let key = unique_snake_key(raw_name, used_keys);
    let description = flag
        .help
        .as_deref()
        .or(flag.help_long.as_deref())
        .map(str::to_owned);
    let defaults = if flag.hide_default_value {
        Vec::new()
    } else {
        flag.default.clone()
    };

    if flag.count {
        return Some(ParameterDescriptor {
            name: key,
            description,
            param_type: ParameterType::Integer,
            required: flag.required,
            choices: Vec::new(),
            accepted_choices: Vec::new(),
            strict_choices: false,
            ignore_case: false,
            defaults,
            binding: ParameterBinding::CountFlag {
                flag: canonical_flag,
            },
        });
    }

    let Some(arg) = &flag.arg else {
        let negate = flag.negate.as_ref().map(|neg| {
            if neg.starts_with("--") {
                neg.clone()
            } else {
                format!("--{neg}")
            }
        });
        return Some(ParameterDescriptor {
            name: key,
            description,
            param_type: ParameterType::Boolean,
            required: flag.required,
            choices: Vec::new(),
            accepted_choices: Vec::new(),
            strict_choices: false,
            ignore_case: false,
            defaults,
            binding: ParameterBinding::BoolFlag {
                flag: canonical_flag,
                negate,
                bool_value: flag.bool_value,
            },
        });
    };

    let multiple = flag.var || arg.var;
    let param_type = if multiple {
        ParameterType::StringArray
    } else {
        ParameterType::String
    };
    let visibility = if flag.hide_possible_values || arg.hide_possible_values {
        ChoiceVisibility::Hidden
    } else {
        ChoiceVisibility::Visible
    };
    let (choices, accepted_choices, strict_choices, ignore_case) =
        extract_kdl_choices(arg, visibility);

    Some(ParameterDescriptor {
        name: key,
        description,
        param_type,
        required: flag.required,
        choices,
        accepted_choices,
        strict_choices,
        ignore_case,
        defaults,
        binding: ParameterBinding::ValueFlag {
            flag: canonical_flag,
            multiple,
            variadic: arg.var,
            require_equals: flag.require_equals,
            delimiter: arg.delimiter,
        },
    })
}

fn kdl_arg_to_parameter(
    arg: &SpecArg,
    index: usize,
    used_keys: &mut BTreeSet<String>,
) -> ParameterDescriptor {
    let raw_name = if !arg.name.is_empty() {
        arg.name.as_str()
    } else {
        arg.value_names.first().map_or("arg", String::as_str)
    };
    let key = unique_snake_key(raw_name, used_keys);
    let description = arg
        .help
        .as_deref()
        .or(arg.help_long.as_deref())
        .map(str::to_owned);
    let param_type = if arg.var {
        ParameterType::StringArray
    } else {
        ParameterType::String
    };
    let visibility = if arg.hide_possible_values {
        ChoiceVisibility::Hidden
    } else {
        ChoiceVisibility::Visible
    };
    let (choices, accepted_choices, strict_choices, ignore_case) =
        extract_kdl_choices(arg, visibility);
    let defaults = if arg.hide_default_value {
        Vec::new()
    } else {
        arg.default.clone()
    };

    ParameterDescriptor {
        name: key,
        description,
        param_type,
        required: arg.required,
        choices,
        accepted_choices,
        strict_choices,
        ignore_case,
        defaults,
        binding: ParameterBinding::Positional {
            index,
            variadic: arg.var,
            requires_double_dash: arg.double_dash == SpecDoubleDashChoices::Required,
        },
    }
}

fn extract_kdl_choices(
    arg: &SpecArg,
    visibility: ChoiceVisibility,
) -> (Vec<String>, Vec<String>, bool, bool) {
    let Some(spec_choices) = &arg.choices else {
        return (Vec::new(), Vec::new(), false, false);
    };
    let choices = match visibility {
        ChoiceVisibility::Hidden => Vec::new(),
        ChoiceVisibility::Visible => spec_choices.choices.clone(),
    };
    let mut accepted = spec_choices.choices.clone();
    for detail in &spec_choices.details {
        for alias in &detail.aliases {
            if !accepted.contains(&alias.value) {
                accepted.push(alias.value.clone());
            }
        }
    }
    let strict = spec_choices.strict && !accepted.is_empty();
    (choices, accepted, strict, spec_choices.ignore_case)
}
