//! Shared Rust `to_argv()` body renderer for generated parameter structs.

use std::fmt::Write as _;

use crate::codegen::{escape_rust_ident, quote_rust_str};
use crate::model::{ParameterBinding, ParameterDescriptor, ToolDescriptor};

#[derive(Clone, Copy)]
enum FieldRequirement {
    Required,
    Optional,
}

#[derive(Clone, Copy)]
enum ValueAttachStyle {
    Detached,
    Equals,
}

pub(crate) fn render_to_argv_impl(out: &mut String, struct_name: &str, tool: &ToolDescriptor) {
    let _ = writeln!(out, "impl {struct_name} {{");
    let _ = writeln!(
        out,
        "    /// Converts these strongly typed parameters into CLI `argv` tokens (excluding `argv[0]`)."
    );
    let _ = writeln!(out, "    #[must_use]");
    let _ = writeln!(out, "    pub fn to_argv(&self) -> Vec<String> {{");
    if tool.command_path.is_empty() {
        let _ = writeln!(out, "        let mut argv: Vec<String> = Vec::new();");
    } else {
        let parts: Vec<String> = tool
            .command_path
            .iter()
            .map(|seg| format!("{}.to_owned()", quote_rust_str(seg)))
            .collect();
        let _ = writeln!(out, "        let mut argv = vec![{}];", parts.join(", "));
    }

    for param in &tool.parameters {
        if !matches!(param.binding, ParameterBinding::Positional { .. }) {
            render_flag_push(out, param);
        }
    }

    let mut positionals: Vec<(usize, &ParameterDescriptor)> = tool
        .parameters
        .iter()
        .filter_map(|param| match param.binding {
            ParameterBinding::Positional { index, .. } => Some((index, param)),
            ParameterBinding::BoolFlag { .. }
            | ParameterBinding::CountFlag { .. }
            | ParameterBinding::ValueFlag { .. } => None,
        })
        .collect();
    positionals.sort_by_key(|(index, _)| *index);

    if !positionals.is_empty() {
        let _ = writeln!(
            out,
            "        let mut positionals: Vec<String> = Vec::new();"
        );
        let _ = writeln!(out, "        let mut need_double_dash = false;");
        for (_, param) in positionals {
            render_positional_push(out, param);
        }
        let _ = writeln!(out, "        if !positionals.is_empty() {{");
        let _ = writeln!(out, "            if need_double_dash {{");
        let _ = writeln!(out, "                argv.push(\"--\".to_owned());");
        let _ = writeln!(out, "            }}");
        let _ = writeln!(out, "            argv.extend(positionals);");
        let _ = writeln!(out, "        }}");
    }

    let _ = writeln!(out, "        argv");
    let _ = writeln!(out, "    }}");
    let _ = writeln!(out, "}}");
    let _ = writeln!(out);
}

fn render_flag_push(out: &mut String, param: &ParameterDescriptor) {
    let ident = escape_rust_ident(&param.name);
    let req = if param.required {
        FieldRequirement::Required
    } else {
        FieldRequirement::Optional
    };
    match &param.binding {
        ParameterBinding::BoolFlag {
            flag,
            negate,
            bool_value,
        } => {
            let false_token = negate.clone().or_else(|| {
                if *bool_value && flag.starts_with("--") {
                    Some(format!("{flag}=false"))
                } else {
                    None
                }
            });
            render_bool_flag(out, &ident, req, flag, false_token.as_deref());
        }
        ParameterBinding::CountFlag { flag } => {
            let flag_lit = quote_rust_str(flag);
            let expr = match req {
                FieldRequirement::Required => format!("self.{ident}"),
                FieldRequirement::Optional => format!("self.{ident}.unwrap_or(0)"),
            };
            let _ = writeln!(out, "        for _ in 0..({expr}).clamp(0, 32) {{");
            let _ = writeln!(out, "            argv.push({flag_lit}.to_owned());");
            let _ = writeln!(out, "        }}");
        }
        ParameterBinding::ValueFlag { .. } => render_value_flag(out, &ident, req, &param.binding),
        ParameterBinding::Positional { .. } => {}
    }
}

fn render_bool_flag(
    out: &mut String,
    ident: &str,
    req: FieldRequirement,
    flag: &str,
    false_token: Option<&str>,
) {
    let flag_lit = quote_rust_str(flag);

    match (req, false_token) {
        (FieldRequirement::Required, Some(false_tok)) => {
            let false_lit = quote_rust_str(false_tok);
            let _ = writeln!(out, "        if self.{ident} {{");
            let _ = writeln!(out, "            argv.push({flag_lit}.to_owned());");
            let _ = writeln!(out, "        }} else {{");
            let _ = writeln!(out, "            argv.push({false_lit}.to_owned());");
            let _ = writeln!(out, "        }}");
        }
        (FieldRequirement::Optional, Some(false_tok)) => {
            let false_lit = quote_rust_str(false_tok);
            let _ = writeln!(out, "        if let Some(enabled) = self.{ident} {{");
            let _ = writeln!(out, "            if enabled {{");
            let _ = writeln!(out, "                argv.push({flag_lit}.to_owned());");
            let _ = writeln!(out, "            }} else {{");
            let _ = writeln!(out, "                argv.push({false_lit}.to_owned());");
            let _ = writeln!(out, "            }}");
            let _ = writeln!(out, "        }}");
        }
        (FieldRequirement::Required, None) => {
            let _ = writeln!(out, "        if self.{ident} {{");
            let _ = writeln!(out, "            argv.push({flag_lit}.to_owned());");
            let _ = writeln!(out, "        }}");
        }
        (FieldRequirement::Optional, None) => {
            let _ = writeln!(out, "        if self.{ident}.unwrap_or(false) {{");
            let _ = writeln!(out, "            argv.push({flag_lit}.to_owned());");
            let _ = writeln!(out, "        }}");
        }
    }
}

#[derive(Clone, Copy)]
enum DoubleDashPolicy {
    Required,
    AutoOnLeadingDash,
}

fn render_value_flag(
    out: &mut String,
    ident: &str,
    req: FieldRequirement,
    binding: &ParameterBinding,
) {
    let ParameterBinding::ValueFlag {
        flag,
        multiple,
        require_equals,
        ..
    } = binding
    else {
        return;
    };

    let attach = if *require_equals {
        ValueAttachStyle::Equals
    } else {
        ValueAttachStyle::Detached
    };
    let flag_lit = quote_rust_str(flag);
    if *multiple {
        match req {
            FieldRequirement::Required => {
                let _ = writeln!(out, "        for value in &self.{ident} {{");
                write_flag_value_push(out, "            ", &flag_lit, "value", attach);
                let _ = writeln!(out, "        }}");
            }
            FieldRequirement::Optional => {
                let _ = writeln!(out, "        if let Some(values) = &self.{ident} {{");
                let _ = writeln!(out, "            for value in values {{");
                write_flag_value_push(out, "                ", &flag_lit, "value", attach);
                let _ = writeln!(out, "            }}");
                let _ = writeln!(out, "        }}");
            }
        }
    } else {
        match req {
            FieldRequirement::Required => {
                let expr = format!("self.{ident}");
                write_flag_value_push(out, "        ", &flag_lit, &expr, attach);
            }
            FieldRequirement::Optional => {
                let _ = writeln!(out, "        if let Some(value) = &self.{ident} {{");
                write_flag_value_push(out, "            ", &flag_lit, "value", attach);
                let _ = writeln!(out, "        }}");
            }
        }
    }
}

fn write_flag_value_push(
    out: &mut String,
    indent: &str,
    flag_lit: &str,
    value_expr: &str,
    attach: ValueAttachStyle,
) {
    match attach {
        ValueAttachStyle::Equals => {
            let _ = writeln!(
                out,
                "{indent}argv.push(format!(\"{{}}={{}}\", {flag_lit}, {value_expr}));"
            );
        }
        ValueAttachStyle::Detached => {
            let _ = writeln!(out, "{indent}argv.push({flag_lit}.to_owned());");
            let _ = writeln!(out, "{indent}argv.push({value_expr}.to_string());");
        }
    }
}

fn render_positional_push(out: &mut String, param: &ParameterDescriptor) {
    let ident = escape_rust_ident(&param.name);
    let ParameterBinding::Positional {
        variadic,
        requires_double_dash,
        ..
    } = param.binding
    else {
        return;
    };
    let policy = if requires_double_dash {
        DoubleDashPolicy::Required
    } else {
        DoubleDashPolicy::AutoOnLeadingDash
    };

    if variadic {
        if param.required {
            let _ = writeln!(out, "        for value in &self.{ident} {{");
            write_positional_guard(out, "            ", "value", policy);
            let _ = writeln!(out, "            positionals.push(value.clone());");
            let _ = writeln!(out, "        }}");
        } else {
            let _ = writeln!(out, "        if let Some(values) = &self.{ident} {{");
            let _ = writeln!(out, "            for value in values {{");
            write_positional_guard(out, "                ", "value", policy);
            let _ = writeln!(out, "                positionals.push(value.clone());");
            let _ = writeln!(out, "            }}");
            let _ = writeln!(out, "        }}");
        }
    } else if param.required {
        write_positional_guard(out, "        ", &format!("self.{ident}"), policy);
        let _ = writeln!(out, "        positionals.push(self.{ident}.clone());");
    } else {
        let _ = writeln!(out, "        if let Some(value) = &self.{ident} {{");
        write_positional_guard(out, "            ", "value", policy);
        let _ = writeln!(out, "            positionals.push(value.clone());");
        let _ = writeln!(out, "        }}");
    }
}

fn write_positional_guard(out: &mut String, indent: &str, expr: &str, policy: DoubleDashPolicy) {
    match policy {
        DoubleDashPolicy::Required => {
            let _ = writeln!(out, "{indent}need_double_dash = true;");
        }
        DoubleDashPolicy::AutoOnLeadingDash => {
            let _ = writeln!(out, "{indent}if {expr}.starts_with('-') {{");
            let _ = writeln!(out, "{indent}    need_double_dash = true;");
            let _ = writeln!(out, "{indent}}}");
        }
    }
}
