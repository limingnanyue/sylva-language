use crate::ast::{Expr, ExprKind, FStringPart, Function, Stmt, Type};
use crate::semantic::CheckedProgram;
use std::collections::HashMap;

pub fn generate_rust(checked: &CheckedProgram) -> Result<String, String> {
    let mut out =
        String::from("#![allow(dead_code, unreachable_code, unused_mut, unused_parens)]\n\n");
    for function in &checked.program.functions {
        emit_function(&mut out, function, checked)?;
        out.push('\n');
    }
    out.push_str("fn main() {\n");
    let mut emitter = Emitter {
        checked,
        scopes: vec![HashMap::new()],
        return_type: None,
    };
    emitter.statements(&mut out, &checked.program.statements, 1)?;
    line(&mut out, 1, "()");
    out.push_str("}\n");
    Ok(out)
}

fn emit_function(
    out: &mut String,
    function: &Function,
    checked: &CheckedProgram,
) -> Result<(), String> {
    let (param_types, return_type) = &checked.function_types[&function.name];
    let params = function
        .params
        .iter()
        .enumerate()
        .map(|(i, param)| format!("mut {}: {}", ident(&param.name), rust_type(&param_types[i])))
        .collect::<Vec<_>>()
        .join(", ");
    let ret = if *return_type == Type::Void {
        String::new()
    } else {
        format!(" -> {}", rust_type(return_type))
    };
    line(
        out,
        0,
        &format!("fn {}({params}){ret} {{", function_name(&function.name)),
    );
    let mut emitter = Emitter {
        checked,
        scopes: vec![function
            .params
            .iter()
            .enumerate()
            .map(|(i, param)| (param.name.clone(), param_types[i].clone()))
            .collect()],
        return_type: Some(return_type.clone()),
    };
    emitter.statements(out, &function.body, 1)?;
    let fallback = match return_type {
        Type::I64 => Some("0i64"),
        Type::F64 => Some("0.0"),
        Type::Bool => Some("false"),
        Type::String => Some("String::new()"),
        Type::Void => None,
    };
    if let Some(value) = fallback {
        line(out, 1, value);
    }
    line(out, 0, "}");
    Ok(())
}

struct Emitter<'a> {
    checked: &'a CheckedProgram,
    scopes: Vec<HashMap<String, Type>>,
    return_type: Option<Type>,
}

impl Emitter<'_> {
    fn statements(
        &mut self,
        out: &mut String,
        statements: &[Stmt],
        depth: usize,
    ) -> Result<(), String> {
        for statement in statements {
            self.statement(out, statement, depth)?;
        }
        Ok(())
    }

    fn statement(
        &mut self,
        out: &mut String,
        statement: &Stmt,
        depth: usize,
    ) -> Result<(), String> {
        match statement {
            Stmt::Let {
                name, ty, value, ..
            } => {
                let value_type = ty.clone().or_else(|| value.ty.clone()).unwrap_or(Type::I64);
                let expression = self.expr(value)?;
                let expression = self.coerce(expression, value.ty.as_ref(), &value_type);
                line(
                    out,
                    depth,
                    &format!(
                        "let mut {}: {} = {expression};",
                        ident(name),
                        rust_type(&value_type)
                    ),
                );
                self.scopes
                    .last_mut()
                    .unwrap()
                    .insert(name.clone(), value_type);
            }
            Stmt::Assign {
                name, op, value, ..
            } => {
                let target = self
                    .lookup(name)
                    .ok_or_else(|| format!("????:????? `{name}`"))?;
                let expression = self.expr(value)?;
                let expression = self.coerce(expression, value.ty.as_ref(), &target);
                let op = match op.as_str() {
                    "//=" => "/=",
                    other => other,
                };
                line(out, depth, &format!("{} {op} {expression};", ident(name)));
            }
            Stmt::Expr(expr) => line(out, depth, &format!("{};", self.expr(expr)?)),
            Stmt::Return(value, _) => {
                if let Some(value) = value {
                    let expression = self.expr(value)?;
                    let expression = self
                        .return_type
                        .as_ref()
                        .map_or(expression.clone(), |target| {
                            self.coerce(expression, value.ty.as_ref(), target)
                        });
                    line(out, depth, &format!("return {expression};"));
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
                        &format!("{keyword} {} {{", self.expr(condition)?),
                    );
                    self.block(out, body, depth + 1)?;
                    line(out, depth, "}");
                }
                if let Some(body) = otherwise {
                    line(out, depth, "else {");
                    self.block(out, body, depth + 1)?;
                    line(out, depth, "}");
                }
            }
            Stmt::While { condition, body } => {
                line(out, depth, &format!("while {} {{", self.expr(condition)?));
                self.block(out, body, depth + 1)?;
                line(out, depth, "}");
            }
            Stmt::ForRange {
                name,
                start,
                end,
                body,
                ..
            } => {
                line(
                    out,
                    depth,
                    &format!(
                        "for {} in {}..{} {{",
                        ident(name),
                        self.expr(start)?,
                        self.expr(end)?
                    ),
                );
                self.scopes.push(HashMap::from([(name.clone(), Type::I64)]));
                self.statements(out, body, depth + 1)?;
                self.scopes.pop();
                line(out, depth, "}");
            }
            Stmt::Break(_) => line(out, depth, "break;"),
            Stmt::Continue(_) => line(out, depth, "continue;"),
        }
        Ok(())
    }

    fn block(&mut self, out: &mut String, statements: &[Stmt], depth: usize) -> Result<(), String> {
        self.scopes.push(HashMap::new());
        let result = self.statements(out, statements, depth);
        self.scopes.pop();
        result
    }

    fn expr(&self, expr: &Expr) -> Result<String, String> {
        match &expr.kind {
            ExprKind::Int(value) => Ok(format!("{}i64", normalize_integer(value)?)),
            ExprKind::Float(value) => Ok(value.replace('_', "")),
            ExprKind::Bool(value) => Ok(value.to_string()),
            ExprKind::String(value) => Ok(format!("{}.to_string()", rust_string(value))),
            ExprKind::FString(parts) => self.format_expr(parts),
            ExprKind::Name(name) => {
                let value = ident(name);
                if expr.ty == Some(Type::String) {
                    Ok(format!("{value}.clone()"))
                } else {
                    Ok(value)
                }
            }
            ExprKind::Unary { op, value } => {
                let op = if op == "not" { "!" } else { op.as_str() };
                Ok(format!("({op}{})", self.expr(value)?))
            }
            ExprKind::Binary { left, op, right } => {
                let left_expr = self.expr(left)?;
                let right_expr = self.expr(right)?;
                let operator = match op.as_str() {
                    "and" => "&&",
                    "or" => "||",
                    "//" => "/",
                    "@" => return Err("???????? `@`".into()),
                    other => other,
                };
                if matches!(op.as_str(), "+" | "-" | "*" | "/" | "//" | "%") {
                    let target = expr.ty.as_ref().unwrap_or(&Type::I64);
                    let left_expr = self.coerce(left_expr, left.ty.as_ref(), target);
                    let right_expr = self.coerce(right_expr, right.ty.as_ref(), target);
                    Ok(format!("({left_expr} {operator} {right_expr})"))
                } else if matches!(op.as_str(), "==" | "!=" | "<" | "<=" | ">" | ">=")
                    && left.ty != right.ty
                {
                    let target = if left.ty == Some(Type::F64) || right.ty == Some(Type::F64) {
                        &Type::F64
                    } else {
                        &Type::I64
                    };
                    let left_expr = self.coerce(left_expr, left.ty.as_ref(), target);
                    let right_expr = self.coerce(right_expr, right.ty.as_ref(), target);
                    Ok(format!("({left_expr} {operator} {right_expr})"))
                } else {
                    Ok(format!("({left_expr} {operator} {right_expr})"))
                }
            }
            ExprKind::Call { name, args } if name == "print" => self.print_expr(args),
            ExprKind::Call { name, args } => {
                let (param_types, _) = self
                    .checked
                    .function_types
                    .get(name)
                    .ok_or_else(|| format!("????:????? `{name}`"))?;
                let args = args
                    .iter()
                    .zip(param_types)
                    .map(|(arg, target)| {
                        let text = self.expr(arg)?;
                        Ok(self.coerce(text, arg.ty.as_ref(), target))
                    })
                    .collect::<Result<Vec<_>, String>>()?;
                Ok(format!("{}({})", function_name(name), args.join(", ")))
            }
        }
    }

    fn print_expr(&self, args: &[Expr]) -> Result<String, String> {
        if let [Expr {
            kind: ExprKind::FString(parts),
            ..
        }] = args
        {
            let (format, values) = self.format_parts(parts)?;
            return Ok(format!(
                "println!({}{})",
                rust_string(&format),
                if values.is_empty() {
                    String::new()
                } else {
                    format!(", {}", values.join(", "))
                }
            ));
        }
        let args = args
            .iter()
            .map(|arg| self.expr(arg))
            .collect::<Result<Vec<_>, _>>()?;
        if args.is_empty() {
            Ok("println!()".into())
        } else {
            let fmt = (0..args.len()).map(|_| "{}").collect::<Vec<_>>().join(" ");
            Ok(format!(
                "println!({}, {})",
                rust_string(&fmt),
                args.join(", ")
            ))
        }
    }

    fn format_expr(&self, parts: &[FStringPart]) -> Result<String, String> {
        let (format, values) = self.format_parts(parts)?;
        Ok(format!(
            "format!({}{})",
            rust_string(&format),
            if values.is_empty() {
                String::new()
            } else {
                format!(", {}", values.join(", "))
            }
        ))
    }

    fn format_parts(&self, parts: &[FStringPart]) -> Result<(String, Vec<String>), String> {
        let mut format = String::new();
        let mut values = Vec::new();
        for part in parts {
            match part {
                FStringPart::Text(text) => {
                    for ch in text.chars() {
                        if ch == '{' || ch == '}' {
                            format.push(ch);
                        }
                        format.push(ch);
                    }
                }
                FStringPart::Value(value) => {
                    format.push_str("{}");
                    values.push(self.expr(value)?);
                }
            }
        }
        Ok((format, values))
    }

    fn coerce(&self, expression: String, source: Option<&Type>, target: &Type) -> String {
        if source == Some(&Type::I64) && *target == Type::F64 {
            format!("({expression} as f64)")
        } else {
            expression
        }
    }

    fn lookup(&self, name: &str) -> Option<Type> {
        self.scopes
            .iter()
            .rev()
            .find_map(|scope| scope.get(name).cloned())
    }
}

fn rust_type(ty: &Type) -> &'static str {
    match ty {
        Type::I64 => "i64",
        Type::F64 => "f64",
        Type::Bool => "bool",
        Type::String => "String",
        Type::Void => "()",
    }
}
fn ident(name: &str) -> String {
    format!(
        "sv_{}",
        name.as_bytes()
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect::<String>()
    )
}
fn function_name(name: &str) -> String {
    format!("sylva_fn_{}", ident(name))
}
fn rust_string(value: &str) -> String {
    format!("{value:?}")
}
fn line(out: &mut String, depth: usize, text: &str) {
    out.push_str(&"    ".repeat(depth));
    out.push_str(text);
    out.push('\n');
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
        .map_err(|_| format!("?????? i64 ????:{value}"))
}
