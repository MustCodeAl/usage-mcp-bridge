//! Extractor turning a compiled `usage-rs` [`Spec`] into a [`ServerCatalog`].

use std::collections::BTreeSet;

use usage_rs::spec::{ArgMetaRef, CommandMeta, FlagMetaRef, Spec};
use usage_rs::{ArgAction, DoubleDash};

use crate::error::BridgeError;
use crate::model::{
    CommandEffect, GlobalFlagPolicy, McpOptions, ParameterBinding, ParameterDescriptor,
    ParameterType, ParentCommandPolicy, ServerCatalog, ToolAnnotationsSpec, ToolDescriptor,
};
use crate::schema::{
    build_json_schema, build_skip_set, ensure_unique_tool_names, format_tool_name,
    max_option_effect, normalize_negate_flag, unique_snake_key,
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

struct UsageWalk<'a, 'opt> {
    spec: &'a Spec<'a>,
    bin: &'a str,
    options: &'opt McpOptions,
    skip: BTreeSet<String>,
    path: Vec<&'a str>,
    inherited_globals: Vec<FlagMetaRef<'a>>,
    tools: Vec<ToolDescriptor>,
}

impl<'a> UsageWalk<'a, '_> {
    fn collect_usage_root(&mut self) {
        let root = self.spec.root;
        let visible_subs = visible_usage_subcommands(root);
        let prev_len = self.push_usage_globals(root);

        if visible_subs.is_empty() {
            let tool = build_usage_tool(self.spec, self.bin, root, &[], &[], self.options);
            self.tools.push(tool);
        } else {
            for sub in visible_subs {
                self.collect_usage_subcommand(sub);
            }
            if self.options.parent_commands == ParentCommandPolicy::IncludeWhenCallable
                && !root.subcommand_required()
                && has_exportable_usage_inputs(root)
            {
                let tool = build_usage_tool(self.spec, self.bin, root, &[], &[], self.options);
                self.tools.push(tool);
            }
        }

        self.inherited_globals.truncate(prev_len);
    }

    fn collect_usage_subcommand(&mut self, cmd: &'a CommandMeta<'a>) {
        let name = cmd.cmd().name;
        if self.skip.contains(name) {
            return;
        }

        self.path.push(name);
        let full_path = self.path.join(" ");
        if !self.skip.contains(&full_path) {
            let visible_subs = visible_usage_subcommands(cmd);
            if visible_subs.is_empty() {
                let tool = build_usage_tool(
                    self.spec,
                    self.bin,
                    cmd,
                    &self.path,
                    &self.inherited_globals,
                    self.options,
                );
                self.tools.push(tool);
            } else {
                let prev_len = self.push_usage_globals(cmd);
                for sub in visible_subs {
                    self.collect_usage_subcommand(sub);
                }
                self.inherited_globals.truncate(prev_len);

                if self.options.parent_commands == ParentCommandPolicy::IncludeWhenCallable
                    && !cmd.subcommand_required()
                    && has_exportable_usage_inputs(cmd)
                {
                    let tool = build_usage_tool(
                        self.spec,
                        self.bin,
                        cmd,
                        &self.path,
                        &self.inherited_globals,
                        self.options,
                    );
                    self.tools.push(tool);
                }
            }
        }
        self.path.pop();
    }

    fn push_usage_globals(&mut self, cmd: &'a CommandMeta<'a>) -> usize {
        let prev_len = self.inherited_globals.len();
        if self.options.global_flags == GlobalFlagPolicy::Include {
            for flag in cmd.flags() {
                if is_exportable_usage_flag(flag) && flag.flag().global() {
                    self.inherited_globals.push(flag);
                }
            }
        }
        prev_len
    }
}

fn extract_catalog_from_usage_spec(
    spec: &Spec<'_>,
    options: &McpOptions,
) -> Result<ServerCatalog, BridgeError> {
    let bin = spec
        .bin
        .filter(|s| !s.trim().is_empty())
        .or_else(|| (!spec.name.trim().is_empty()).then_some(spec.name))
        .unwrap_or("usage-cli");
    let name = if spec.name.trim().is_empty() {
        bin
    } else {
        spec.name
    };
    let version = spec.version.unwrap_or("0.1.0").to_owned();
    let instructions = spec
        .about
        .or(spec.root.about())
        .or(spec.long_about)
        .or(spec.root.long_about())
        .filter(|s| !s.trim().is_empty())
        .map_or_else(
            || format!("MCP server generated from `{name}` CLI specification."),
            str::to_owned,
        );

    let mut walk = UsageWalk {
        spec,
        bin,
        options,
        skip: build_skip_set(&options.skip_commands),
        path: Vec::new(),
        inherited_globals: Vec::new(),
        tools: Vec::new(),
    };
    walk.collect_usage_root();
    ensure_unique_tool_names(&walk.tools)?;

    Ok(ServerCatalog {
        name: name.to_owned(),
        bin: bin.to_owned(),
        version,
        instructions,
        tools: walk.tools,
    })
}

fn visible_usage_subcommands<'a>(cmd: &'a CommandMeta<'a>) -> Vec<&'a CommandMeta<'a>> {
    cmd.subcommands()
        .iter()
        .copied()
        .filter(|sub| is_visible_usage_subcommand(sub))
        .collect()
}

fn is_visible_usage_subcommand(cmd: &CommandMeta<'_>) -> bool {
    !cmd.hide() && !cmd.cmd().name.is_empty() && cmd.cmd().name != "help"
}

fn is_exportable_usage_flag(flag: FlagMetaRef<'_>) -> bool {
    !flag.hide() && !flag.builtin() && flag.flag().action() == ArgAction::Set
}

fn has_exportable_usage_inputs(cmd: &CommandMeta<'_>) -> bool {
    cmd.flags().any(is_exportable_usage_flag) || cmd.args().any(|arg| !arg.hide())
}

fn build_usage_tool(
    spec: &Spec<'_>,
    bin: &str,
    cmd: &CommandMeta<'_>,
    path: &[&str],
    inherited_globals: &[FlagMetaRef<'_>],
    options: &McpOptions,
) -> ToolDescriptor {
    let tool_name = format_tool_name(bin, path, &options.naming);
    let root_about = if path.is_empty() { spec.about } else { None };
    let description = cmd
        .about()
        .or(cmd.long_about())
        .or(root_about)
        .filter(|s| !s.trim().is_empty())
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

    let all_flags = collect_effective_flags(cmd, inherited_globals, options.global_flags);
    let mut parameters = Vec::with_capacity(all_flags.len() + cmd.arg_count());
    let mut used_keys = BTreeSet::new();
    let mut max_effect = cmd.effect().map(CommandEffect::from);

    for flag in all_flags {
        max_effect = max_option_effect(max_effect, flag.effect().map(CommandEffect::from));
        if let Some(param) = usage_flag_to_parameter(flag, &mut used_keys) {
            parameters.push(param);
        }
    }

    for (index, arg) in cmd.args().enumerate() {
        if !arg.hide() {
            parameters.push(usage_arg_to_parameter(arg, index, &mut used_keys));
        }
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

fn collect_effective_flags<'a>(
    cmd: &'a CommandMeta<'a>,
    inherited_globals: &[FlagMetaRef<'a>],
    policy: GlobalFlagPolicy,
) -> Vec<FlagMetaRef<'a>> {
    let mut all_flags: Vec<FlagMetaRef<'a>> = cmd
        .flags()
        .filter(|&flag| is_exportable_usage_flag(flag))
        .collect();

    if policy == GlobalFlagPolicy::Include {
        for &global in inherited_globals {
            if !all_flags
                .iter()
                .any(|&existing| flags_share_identity(existing, global))
            {
                all_flags.push(global);
            }
        }
    }
    all_flags
}

fn flags_share_identity(lhs: FlagMetaRef<'_>, rhs: FlagMetaRef<'_>) -> bool {
    let lf = lhs.flag();
    let rf = rhs.flag();
    if lf.key() != 0 && lf.key() == rf.key() {
        return true;
    }
    if !lf.longs().is_empty() && lf.longs().any(|long| rf.longs().contains(long)) {
        return true;
    }
    if !lf.shorts().is_empty() && lf.shorts().iter().any(|short| rf.shorts().contains(short)) {
        return true;
    }
    !lf.name().is_empty() && lf.name() == rf.name()
}

#[derive(Clone, Copy)]
enum ChoiceVisibility {
    Visible,
    Hidden,
}

#[derive(Clone, Copy)]
enum ChoiceStrictness {
    Strict,
    AllowUnknown,
}

struct FlagParamShape {
    param_type: ParameterType,
    binding: ParameterBinding,
    choices: Vec<String>,
    accepted_choices: Vec<String>,
    strict_choices: bool,
}

fn usage_flag_to_parameter(
    flag_meta: FlagMetaRef<'_>,
    used_keys: &mut BTreeSet<String>,
) -> Option<ParameterDescriptor> {
    let flag = flag_meta.flag();
    let canonical_flag = if let Some(long) = flag.longs().first() {
        format!("--{long}")
    } else if let Some(&short) = flag.shorts().first() {
        format!("-{}", char::from(short))
    } else {
        return None;
    };

    let raw_name = flag
        .longs()
        .first()
        .filter(|name| !name.is_empty())
        .or_else(|| (!flag.name().is_empty()).then_some(flag.name()))
        .unwrap_or_else(|| canonical_flag.trim_start_matches('-'));

    let key = unique_snake_key(raw_name, used_keys);
    let description = flag_meta
        .help()
        .or_else(|| flag_meta.long_help())
        .map(str::to_owned);
    let defaults = if flag_meta.hide_default_value() {
        Vec::new()
    } else {
        flag_meta.default().map(str::to_owned).collect()
    };
    let shape = build_usage_flag_shape(flag_meta, canonical_flag);

    Some(ParameterDescriptor {
        name: key,
        description,
        param_type: shape.param_type,
        required: flag_meta.required(),
        choices: shape.choices,
        accepted_choices: shape.accepted_choices,
        strict_choices: shape.strict_choices,
        ignore_case: flag_meta.ignore_case(),
        defaults,
        binding: shape.binding,
    })
}

fn build_usage_flag_shape(flag_meta: FlagMetaRef<'_>, canonical_flag: String) -> FlagParamShape {
    let flag = flag_meta.flag();
    if flag_meta.count() {
        return FlagParamShape {
            param_type: ParameterType::Integer,
            binding: ParameterBinding::CountFlag {
                flag: canonical_flag,
            },
            choices: Vec::new(),
            accepted_choices: Vec::new(),
            strict_choices: false,
        };
    }
    if !flag.takes_value() {
        return FlagParamShape {
            param_type: ParameterType::Boolean,
            binding: ParameterBinding::BoolFlag {
                flag: canonical_flag,
                negate: normalize_negate_flag(flag.negate()),
                bool_value: flag.bool_value(),
            },
            choices: Vec::new(),
            accepted_choices: Vec::new(),
            strict_choices: false,
        };
    }

    let multiple = flag_meta.repeatable() || flag.variadic();
    // `usage-rs` 8.0 dropped `Flag::binding_type`, so value flags default to string schemas.
    let param_type = if multiple {
        ParameterType::StringArray
    } else {
        ParameterType::String
    };
    let visibility = if flag_meta.hide_possible_values() {
        ChoiceVisibility::Hidden
    } else {
        ChoiceVisibility::Visible
    };
    let strictness = if flag_meta.allow_unknown_choices() {
        ChoiceStrictness::AllowUnknown
    } else {
        ChoiceStrictness::Strict
    };
    let (choices, accepted_choices, strict_choices) = collect_usage_choices(
        flag_meta.choices(),
        flag_meta.accepted_choices(),
        visibility,
        strictness,
    );
    let binding = ParameterBinding::ValueFlag {
        flag: canonical_flag,
        multiple,
        variadic: flag.variadic(),
        require_equals: flag.require_equals(),
        delimiter: flag_meta
            .delimiter()
            .or_else(|| flag.delimiter().map(char::from)),
    };
    FlagParamShape {
        param_type,
        binding,
        choices,
        accepted_choices,
        strict_choices,
    }
}

fn collect_usage_choices(
    raw_choices: &[&str],
    raw_accepted: &[&str],
    visibility: ChoiceVisibility,
    strictness: ChoiceStrictness,
) -> (Vec<String>, Vec<String>, bool) {
    let choices: Vec<String> = match visibility {
        ChoiceVisibility::Hidden => Vec::new(),
        ChoiceVisibility::Visible => raw_choices.iter().map(|c| (*c).to_owned()).collect(),
    };
    let accepted_choices: Vec<String> = if raw_accepted.is_empty() {
        choices.clone()
    } else {
        raw_accepted.iter().map(|c| (*c).to_owned()).collect()
    };
    let strict_choices =
        !accepted_choices.is_empty() && matches!(strictness, ChoiceStrictness::Strict);
    (choices, accepted_choices, strict_choices)
}

fn usage_arg_to_parameter(
    arg_meta: ArgMetaRef<'_>,
    index: usize,
    used_keys: &mut BTreeSet<String>,
) -> ParameterDescriptor {
    let arg = arg_meta.arg();
    let raw_name = if arg.name().is_empty() {
        arg_meta.value_names().first().copied().unwrap_or("arg")
    } else {
        arg.name()
    };
    let key = unique_snake_key(raw_name, used_keys);
    let description = arg_meta
        .help()
        .or_else(|| arg_meta.long_help())
        .map(str::to_owned);
    let param_type = if arg.var() {
        ParameterType::StringArray
    } else {
        ParameterType::String
    };
    let visibility = if arg_meta.hide_possible_values() {
        ChoiceVisibility::Hidden
    } else {
        ChoiceVisibility::Visible
    };
    let strictness = if arg_meta.allow_unknown_choices() {
        ChoiceStrictness::AllowUnknown
    } else {
        ChoiceStrictness::Strict
    };
    let (choices, accepted_choices, strict_choices) = collect_usage_choices(
        arg_meta.choices(),
        arg_meta.accepted_choices(),
        visibility,
        strictness,
    );
    let defaults = if arg_meta.hide_default_value() {
        Vec::new()
    } else {
        arg_meta.default().map(str::to_owned).collect()
    };

    ParameterDescriptor {
        name: key,
        description,
        param_type,
        required: arg_meta.required() || arg.required(),
        choices,
        accepted_choices,
        strict_choices,
        ignore_case: arg_meta.ignore_case(),
        defaults,
        binding: ParameterBinding::Positional {
            index,
            variadic: arg.var(),
            requires_double_dash: arg.double_dash() == DoubleDash::Required,
        },
    }
}
