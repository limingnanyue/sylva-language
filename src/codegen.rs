use crate::ast::{Expr, ExprKind, FStringPart, Function, Stmt, Type};
use crate::semantic::CheckedProgram;

pub fn generate_c(checked: &CheckedProgram) -> Result<String, String> {
    let mut out = String::from(
        "#include <stdbool.h>\n#include <stdint.h>\n#include <stdio.h>\n#include <string.h>\n\n",
    );
    for function in &checked.program.functions {
        out.push_str(&function_signature(function, checked, true));
        out.push_str(";\n");
    }
    if !checked.program.functions.is_empty() {
        out.push('\n');
    }
    for function in &checked.program.functions {
        emit_function(&mut out, function, checked)?;
        out.push('\n');
    }
    out.push_str("int main(void) {\n");
    emit_statements(&mut out, &checked.program.statements, 1, checked)?;
    out.push_str("    return 0;\n}\n");
    Ok(out)
}

fn function_signature(function: &Function, checked: &CheckedProgram, prototype: bool) -> String {
    let ret = checked
        .function_types
        .get(&function.name)
        .map(|(_, ret)| ret.clone())
        .unwrap_or(Type::I64);
    let params = function
        .params
        .iter()
        .enumerate()
        .map(|(i, p)| {
            let ty = checked
                .function_types
                .get(&function.name)
                .and_then(|(types, _)| types.get(i))
                .cloned()
                .unwrap_or(Type::I64);
            format!("{} {}", ty.c_name(), c_ident(&p.name))
        })
        .collect::<Vec<_>>();
    let args = if params.is_empty() {
        "void".to_string()
    } else {
        params.join(", ")
    };
    let _ = prototype;
    format!("{} {}({})", ret.c_name(), c_function(&function.name), args)
}

fn emit_function(
    out: &mut String,
    function: &Function,
    checked: &CheckedProgram,
) -> Result<(), String> {
    let signature = function_signature(function, checked, false);
    out.push_str(&signature);
    out.push_str(" {\n");
    emit_statements(out, &function.body, 1, checked)?;
    let return_type = checked.function_types[&function.name].1.clone();
    if return_type != Type::Void {
        line(out, 1, "return 0;");
    }
    out.push_str("}\n");
    Ok(())
}

fn emit_statements(
    out: &mut String,
    statements: &[Stmt],
    depth: usize,
    checked: &CheckedProgram,
) -> Result<(), String> {
    for statement in statements {
        emit_statement(out, statement, depth, checked)?;
    }
    Ok(())
}

fn emit_statement(
    out: &mut String,
    statement: &Stmt,
    depth: usize,
    checked: &CheckedProgram,
) -> Result<(), String> {
    match statement {
        Stmt::Let {
            name, ty, value, ..
        } => {
            let value_type = ty.clone().or_else(|| value.ty.clone()).unwrap_or(Type::I64);
            line(
                out,
                depth,
                &format!(
                    "{} {} = {};",
                    value_type.c_name(),
                    c_ident(name),
                    emit_expr(value, checked)?
                ),
            );
        }
        Stmt::Assign {
            name, op, value, ..
        } => {
            let c_op = match op.as_str() {
                "//=" => "/=",
                _ => op.as_str(),
            };
            line(
                out,
                depth,
                &format!("{} {} {};", c_ident(name), c_op, emit_expr(value, checked)?),
            );
        }
        Stmt::Expr(expr) => line(out, depth, &format!("{};", emit_expr(expr, checked)?)),
        Stmt::Return(value, _) => {
            if let Some(value) = value {
                line(
                    out,
                    depth,
                    &format!("return {};", emit_expr(value, checked)?),
                );
            } else {
                line(out, depth, "return;");
            }
        }
        Stmt::If {
            branches,
            otherwise,
        } => {
            for (index, (condition, body)) in branches.iter().enumerate() {
                let keyword = if index == 0 { "if" } else { "else if" };
                line(
                    out,
                    depth,
                    &format!("{keyword} ({}) {{", emit_expr(condition, checked)?),
                );
                emit_statements(out, body, depth + 1, checked)?;
                line(out, depth, "}");
            }
            if let Some(body) = otherwise {
                if branches.is_empty() {
                    line(out, depth, "{");
                } else {
                    line(out, depth, "else {");
                }
                emit_statements(out, body, depth + 1, checked)?;
                line(out, depth, "}");
            }
        }
        Stmt::While { condition, body } => {
            line(
                out,
                depth,
                &format!("while ({}) {{", emit_expr(condition, checked)?),
            );
            emit_statements(out, body, depth + 1, checked)?;
            line(out, depth, "}");
        }
        Stmt::ForRange {
            name,
            start,
            end,
            body,
            span,
            ..
        } => {
            let var = c_ident(name);
            let start_tmp = format!("sv_range_start_{}_{}", var, span.line);
            let end_tmp = format!("sv_range_end_{}_{}", var, span.line);
            line(
                out,
                depth,
                &format!("int64_t {start_tmp} = {};", emit_expr(start, checked)?),
            );
            line(
                out,
                depth,
                &format!("int64_t {end_tmp} = {};", emit_expr(end, checked)?),
            );
            line(
                out,
                depth,
                &format!("for (int64_t {var} = {start_tmp}; {var} < {end_tmp}; ++{var}) {{"),
            );
            emit_statements(out, body, depth + 1, checked)?;
            line(out, depth, "}");
        }
        Stmt::Break(_) => line(out, depth, "break;"),
        Stmt::Continue(_) => line(out, depth, "continue;"),
    }
    Ok(())
}

fn emit_expr(expr: &Expr, checked: &CheckedProgram) -> Result<String, String> {
    let out = match &expr.kind {
        ExprKind::Int(value) => normalize_integer(value)?,
        ExprKind::Float(value) => value.replace('_', ""),
        ExprKind::Bool(value) => if *value { "true" } else { "false" }.into(),
        ExprKind::String(value) => c_string(value),
        ExprKind::FString(_) => return Err("f-string 目前只能直接作为 print 的参数".into()),
        ExprKind::Name(name) => c_ident(name),
        ExprKind::Unary { op, value } => {
            let operator = if op == "not" { "!" } else { op.as_str() };
            format!("({operator}{})", emit_expr(value, checked)?)
        }
        ExprKind::Binary { left, op, right } => {
            if matches!(op.as_str(), "==" | "!=" | "<" | "<=" | ">" | ">=")
                && left.ty == Some(Type::String)
            {
                let compare_op = match op.as_str() {
                    "==" => "==",
                    "!=" => "!=",
                    "<" => "<",
                    "<=" => "<=",
                    ">" => ">",
                    ">=" => ">=",
                    _ => unreachable!(),
                };
                format!(
                    "(strcmp({}, {}) {compare_op} 0)",
                    emit_expr(left, checked)?,
                    emit_expr(right, checked)?
                )
            } else {
                let operator = match op.as_str() {
                    "and" => "&&",
                    "or" => "||",
                    "//" => "/",
                    "@" => return Err("不支持矩阵运算符 `@`".into()),
                    _ => op.as_str(),
                };
                if op == "/" {
                    format!(
                        "((double)({}) / (double)({}))",
                        emit_expr(left, checked)?,
                        emit_expr(right, checked)?
                    )
                } else {
                    format!(
                        "({} {operator} {})",
                        emit_expr(left, checked)?,
                        emit_expr(right, checked)?
                    )
                }
            }
        }
        ExprKind::Call { name, args } if name == "print" => emit_print(args, checked)?,
        ExprKind::Call { name, args } => {
            let name = checked
                .program
                .functions
                .iter()
                .find(|function| function.name == *name)
                .map(|function| c_function(&function.name))
                .ok_or_else(|| format!("内部错误：找不到函数 `{name}`"))?;
            let args = args
                .iter()
                .map(|arg| emit_expr(arg, checked))
                .collect::<Result<Vec<_>, _>>()?;
            format!("{name}({})", args.join(", "))
        }
    };
    Ok(out)
}

fn emit_print(args: &[Expr], checked: &CheckedProgram) -> Result<String, String> {
    if let [Expr {
        kind: ExprKind::FString(parts),
        ..
    }] = args
    {
        let (mut format_string, values) = build_format(parts, checked)?;
        format_string.push('\n');
        let suffix = if values.is_empty() {
            String::new()
        } else {
            format!(", {}", values.join(", "))
        };
        return Ok(format!("printf({}{suffix})", c_string(&format_string)));
    }
    let mut format_string = String::new();
    let mut values = Vec::new();
    for (index, arg) in args.iter().enumerate() {
        if index > 0 {
            format_string.push(' ');
        }
        let ty = arg.ty.clone().unwrap_or(Type::I64);
        match ty {
            Type::I64 => {
                format_string.push_str("%lld");
                values.push(format!("(long long)({})", emit_expr(arg, checked)?));
            }
            Type::F64 => {
                format_string.push_str("%g");
                values.push(emit_expr(arg, checked)?);
            }
            Type::Bool => {
                format_string.push_str("%s");
                values.push(format!(
                    "({} ? \"true\" : \"false\")",
                    emit_expr(arg, checked)?
                ));
            }
            Type::String => {
                format_string.push_str("%s");
                values.push(emit_expr(arg, checked)?);
            }
            Type::Void => return Err("print 不支持 void 参数".into()),
        }
    }
    format_string.push('\n');
    let suffix = if values.is_empty() {
        String::new()
    } else {
        format!(", {}", values.join(", "))
    };
    Ok(format!("printf({}{suffix})", c_string(&format_string)))
}

fn build_format(
    parts: &[FStringPart],
    checked: &CheckedProgram,
) -> Result<(String, Vec<String>), String> {
    let mut format_string = String::new();
    let mut values = Vec::new();
    for part in parts {
        match part {
            FStringPart::Text(text) => {
                for ch in text.chars() {
                    if ch == '%' {
                        format_string.push('%');
                    }
                    format_string.push(ch);
                }
            }
            FStringPart::Value(expr) => match expr.ty.clone().unwrap_or(Type::I64) {
                Type::I64 => {
                    format_string.push_str("%lld");
                    values.push(format!("(long long)({})", emit_expr(expr, checked)?));
                }
                Type::F64 => {
                    format_string.push_str("%g");
                    values.push(emit_expr(expr, checked)?);
                }
                Type::Bool => {
                    format_string.push_str("%s");
                    values.push(format!(
                        "({} ? \"true\" : \"false\")",
                        emit_expr(expr, checked)?
                    ));
                }
                Type::String => {
                    format_string.push_str("%s");
                    values.push(emit_expr(expr, checked)?);
                }
                Type::Void => return Err("f-string 不能插入 void 表达式".into()),
            },
        }
    }
    Ok((format_string, values))
}

fn normalize_integer(value: &str) -> Result<String, String> {
    let clean = value.replace('_', "");
    let parsed = if let Some(rest) = clean
        .strip_prefix("0x")
        .or_else(|| clean.strip_prefix("0X"))
    {
        i128::from_str_radix(rest, 16)
    } else if let Some(rest) = clean
        .strip_prefix("0o")
        .or_else(|| clean.strip_prefix("0O"))
    {
        i128::from_str_radix(rest, 8)
    } else if let Some(rest) = clean
        .strip_prefix("0b")
        .or_else(|| clean.strip_prefix("0B"))
    {
        i128::from_str_radix(rest, 2)
    } else {
        clean.parse::<i128>()
    };
    parsed
        .map(|number| number.to_string())
        .map_err(|_| format!("整数超出当前 i64 编译范围：{value}"))
}

fn c_ident(name: &str) -> String {
    let hex = name
        .as_bytes()
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect::<String>();
    format!("sv_{hex}")
}
fn c_function(name: &str) -> String {
    format!("sylva_fn_{}", c_ident(name))
}
fn c_string(value: &str) -> String {
    let mut out = String::from("\"");
    for byte in value.as_bytes() {
        match *byte {
            b'\\' => out.push_str("\\\\"),
            b'"' => out.push_str("\\\""),
            b'\n' => out.push_str("\\n"),
            b'\r' => out.push_str("\\r"),
            b'\t' => out.push_str("\\t"),
            0 => out.push_str("\\0"),
            0x20..=0x7e => out.push(*byte as char),
            byte => out.push_str(&format!("\\x{byte:02x}\"\"")),
        }
    }
    out.push('"');
    out
}
fn line(out: &mut String, depth: usize, text: &str) {
    out.push_str(&"    ".repeat(depth));
    out.push_str(text);
    out.push('\n');
}
