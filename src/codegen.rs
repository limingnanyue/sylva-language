use crate::ast::{AssignTarget, Expr, ExprKind, FStringPart, Function, Stmt, Type};
use crate::literal::{
    float_literal_text, is_float_literal, is_integer_literal, signed_integer_literal,
};
use crate::semantic::{numeric_promotion, CheckedProgram};

const C_RUNTIME: &str = r#"#include <inttypes.h>
#include <stdarg.h>
#include <stdbool.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

#if defined(_MSC_VER)
#pragma warning(disable: 4100 4307)
#endif

#if defined(__GNUC__)
#define SV_MAYBE_UNUSED __attribute__((unused))
#else
#define SV_MAYBE_UNUSED
#endif

static SV_MAYBE_UNUSED char *sv_format(const char *format, ...) {
    va_list args;
    va_list copy;
    va_start(args, format);
    va_copy(copy, args);
    int needed = vsnprintf(NULL, 0, format, copy);
    va_end(copy);
    if (needed < 0) {
        fputs("Sylva runtime error: string formatting failed\n", stderr);
        exit(1);
    }
    char *buffer = (char *)malloc((size_t)needed + 1);
    if (buffer == NULL) {
        fputs("Sylva runtime error: out of memory\n", stderr);
        exit(1);
    }
    vsnprintf(buffer, (size_t)needed + 1, format, args);
    va_end(args);
    return buffer;
}

"#;

pub fn generate_c(checked: &CheckedProgram) -> Result<String, String> {
    if program_contains_tensor(checked) {
        return Err(
            "Tensor CPU 运算在 v0.2 测试版仅支持默认 Rust 后端；可选 C11 后端暂不支持 Tensor"
                .into(),
        );
    }
    let mut out = String::from(C_RUNTIME);
    for function in &checked.program.functions {
        out.push_str(&function_signature(function, checked));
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
    let emitter = CEmitter {
        checked,
        return_type: None,
    };
    emitter.statements(&mut out, &checked.program.statements, 1)?;
    out.push_str("    return 0;\n}\n");
    Ok(out)
}

fn function_signature(function: &Function, checked: &CheckedProgram) -> String {
    let (param_types, return_type) = &checked.function_types[&function.name];
    let params = function
        .params
        .iter()
        .enumerate()
        .map(|(index, param)| format!("{} {}", c_type(&param_types[index]), c_ident(param.binding)))
        .collect::<Vec<_>>();
    let args = if params.is_empty() {
        "void".to_string()
    } else {
        params.join(", ")
    };
    format!(
        "{} {}({})",
        c_type(return_type),
        c_function(&function.name),
        args
    )
}

fn emit_function(
    out: &mut String,
    function: &Function,
    checked: &CheckedProgram,
) -> Result<(), String> {
    out.push_str(&function_signature(function, checked));
    out.push_str(" {\n");
    let return_type = checked.function_types[&function.name].1.clone();
    let emitter = CEmitter {
        checked,
        return_type: Some(return_type.clone()),
    };
    emitter.statements(out, &function.body, 1)?;
    out.push_str("}\n");
    Ok(())
}

struct CEmitter<'a> {
    checked: &'a CheckedProgram,
    return_type: Option<Type>,
}

impl CEmitter<'_> {
    fn statements(
        &self,
        out: &mut String,
        statements: &[Stmt],
        depth: usize,
    ) -> Result<(), String> {
        for statement in statements {
            self.statement(out, statement, depth)?;
        }
        Ok(())
    }

    fn statement(&self, out: &mut String, statement: &Stmt, depth: usize) -> Result<(), String> {
        match statement {
            Stmt::Let {
                binding, ty, value, ..
            } => {
                let declared = ty
                    .clone()
                    .or_else(|| value.ty.clone())
                    .ok_or_else(|| "内部错误：let 缺少类型信息".to_string())?;
                let initializer = emit_coerced(value, &declared, self.checked)?;
                line(
                    out,
                    depth,
                    &format!(
                        "{} {} = {initializer};",
                        c_type(&declared),
                        c_ident(*binding)
                    ),
                );
            }
            Stmt::Assign {
                target, op, value, ..
            } => {
                let operator = if op == "//=" { "/=" } else { op.as_str() };
                match target {
                    AssignTarget::Name { binding, .. } => {
                        let target_type = self.binding(*binding)?.ty.clone();
                        let rhs = emit_coerced(value, &target_type, self.checked)?;
                        line(
                            out,
                            depth,
                            &format!("{} {operator} {rhs};", c_ident(*binding)),
                        );
                    }
                    AssignTarget::Deref(inner) => {
                        let Some(ref_id) = inner.binding else {
                            return Err("内部错误：解引用赋值缺少引用绑定".into());
                        };
                        let ref_info = self.binding(ref_id)?;
                        let Type::Ref {
                            inner: target_type, ..
                        } = &ref_info.ty
                        else {
                            return Err("内部错误：解引用目标不是引用类型".into());
                        };
                        let rhs = emit_coerced(value, target_type, self.checked)?;
                        line(
                            out,
                            depth,
                            &format!("(*{}) {operator} {rhs};", c_ident(ref_id)),
                        );
                    }
                }
            }
            Stmt::Expr(expression) => {
                line(
                    out,
                    depth,
                    &format!("{};", emit_expr(expression, self.checked)?),
                );
            }
            Stmt::Return(value, _) => {
                if let Some(value) = value {
                    let target = self
                        .return_type
                        .as_ref()
                        .ok_or_else(|| "内部错误：return 缺少函数返回类型".to_string())?;
                    let rendered = emit_coerced(value, target, self.checked)?;
                    line(out, depth, &format!("return {rendered};"));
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
                        &format!("{keyword} ({}) {{", emit_expr(condition, self.checked)?),
                    );
                    self.statements(out, body, depth + 1)?;
                    line(out, depth, "}");
                }
                if let Some(body) = otherwise {
                    line(out, depth, "else {");
                    self.statements(out, body, depth + 1)?;
                    line(out, depth, "}");
                }
            }
            Stmt::While { condition, body } => {
                line(
                    out,
                    depth,
                    &format!("while ({}) {{", emit_expr(condition, self.checked)?),
                );
                self.statements(out, body, depth + 1)?;
                line(out, depth, "}");
            }
            Stmt::ForRange {
                binding,
                start,
                end,
                step,
                body,
                ..
            } => {
                let prefix = format!("sv_range_{binding}");
                let start_text = emit_coerced(start, &Type::I64, self.checked)?;
                let end_text = emit_coerced(end, &Type::I64, self.checked)?;
                let step_text = if let Some(step) = step {
                    emit_coerced(step, &Type::I64, self.checked)?
                } else {
                    "((int64_t)1)".to_string()
                };
                line(
                    out,
                    depth,
                    &format!("int64_t {prefix}_start = {start_text};"),
                );
                line(out, depth, &format!("int64_t {prefix}_end = {end_text};"));
                line(out, depth, &format!("int64_t {prefix}_step = {step_text};"));
                line(
                    out,
                    depth,
                    &format!(
                        "if ({prefix}_step == 0) {{ fputs(\"Sylva runtime error: range step cannot be zero\\n\", stderr); exit(1); }}"
                    ),
                );
                line(
                    out,
                    depth,
                    &format!(
                        "for (int64_t {} = {prefix}_start; ({prefix}_step > 0 ? {} < {prefix}_end : {} > {prefix}_end); {} += {prefix}_step) {{",
                        c_ident(*binding),
                        c_ident(*binding),
                        c_ident(*binding),
                        c_ident(*binding)
                    ),
                );
                self.statements(out, body, depth + 1)?;
                line(out, depth, "}");
            }
            Stmt::Break(_) => line(out, depth, "break;"),
            Stmt::Continue(_) => line(out, depth, "continue;"),
        }
        Ok(())
    }

    fn binding(&self, id: usize) -> Result<&crate::semantic::BindingInfo, String> {
        self.checked
            .bindings
            .get(&id)
            .ok_or_else(|| format!("内部错误：找不到变量绑定 {id}"))
    }
}

fn emit_expr(expression: &Expr, checked: &CheckedProgram) -> Result<String, String> {
    if is_integer_literal(expression) {
        return integer_literal_c(expression);
    }
    if is_float_literal(expression) {
        return float_literal_c(expression);
    }
    match &expression.kind {
        ExprKind::Int(_) | ExprKind::Float(_) => unreachable!(),
        ExprKind::Bool(value) => Ok(if *value { "true" } else { "false" }.into()),
        ExprKind::String(value) => Ok(c_string(value)),
        ExprKind::FString(parts) => format_c_expr(parts, checked),
        ExprKind::Name(_) => {
            let binding = expression
                .binding
                .ok_or_else(|| "内部错误：变量引用缺少绑定".to_string())?;
            Ok(c_ident(binding))
        }
        ExprKind::Unary { op, value } => {
            let text = emit_expr(value, checked)?;
            let operator = if op == "not" { "!" } else { op.as_str() };
            Ok(format!("({operator}{text})"))
        }
        ExprKind::Binary { left, op, right } => {
            let left_text = emit_expr(left, checked)?;
            let right_text = emit_expr(right, checked)?;
            if matches!(op.as_str(), "and" | "or") {
                let operator = if op == "and" { "&&" } else { "||" };
                return Ok(format!("({left_text} {operator} {right_text})"));
            }
            if matches!(op.as_str(), "==" | "!=" | "<" | "<=" | ">" | ">=") {
                let left_ty = left
                    .ty
                    .as_ref()
                    .ok_or_else(|| "内部错误：比较左值缺少类型".to_string())?;
                let right_ty = right
                    .ty
                    .as_ref()
                    .ok_or_else(|| "内部错误：比较右值缺少类型".to_string())?;
                if *left_ty == Type::String {
                    return Ok(format!("(strcmp({left_text}, {right_text}) {op} 0)"));
                }
                if left_ty.is_numeric() && right_ty.is_numeric() {
                    let target = numeric_promotion(left_ty, right_ty)
                        .ok_or_else(|| "内部错误：比较数值没有公共类型".to_string())?;
                    let left_text = coerce_c_text(left_text, Some(left_ty), &target)?;
                    let right_text = coerce_c_text(right_text, Some(right_ty), &target)?;
                    return Ok(format!("({left_text} {op} {right_text})"));
                }
                return Ok(format!("({left_text} {op} {right_text})"));
            }
            if op == "@" {
                return Err("不支持矩阵运算符 `@`".into());
            }
            let target = expression
                .ty
                .as_ref()
                .ok_or_else(|| "内部错误：二元表达式缺少结果类型".to_string())?;
            let left_text = coerce_c_text(left_text, left.ty.as_ref(), target)?;
            let right_text = coerce_c_text(right_text, right.ty.as_ref(), target)?;
            let operator = if op == "//" { "/" } else { op.as_str() };
            Ok(format!("({left_text} {operator} {right_text})"))
        }
        ExprKind::Ref { value, .. } => {
            let ExprKind::Name(_) = &value.kind else {
                return Err("内部错误：借用目标不是变量".into());
            };
            let binding = value
                .binding
                .ok_or_else(|| "内部错误：借用目标缺少绑定".to_string())?;
            Ok(format!("(&{})", c_ident(binding)))
        }
        ExprKind::Deref { value } => {
            let binding = value
                .binding
                .ok_or_else(|| "内部错误：解引用缺少绑定".to_string())?;
            Ok(format!("(*{})", c_ident(binding)))
        }
        ExprKind::TensorLiteral(_) | ExprKind::Transpose { .. } => {
            Err("内部错误：C 后端不支持 Tensor".into())
        }
        ExprKind::Call { name, args } if name == "print" => emit_print(args, checked),
        ExprKind::Call { name, args } => {
            let params = checked
                .function_types
                .get(name)
                .map(|(params, _)| params.clone())
                .ok_or_else(|| format!("内部错误：找不到函数 `{name}`"))?;
            let mut rendered = Vec::new();
            for (arg, param) in args.iter().zip(params.iter()) {
                if param.is_reference() {
                    rendered.push(emit_ref_argument(arg)?);
                } else {
                    rendered.push(emit_coerced(arg, param, checked)?);
                }
            }
            Ok(format!("{}({})", c_function(name), rendered.join(", ")))
        }
    }
}

fn emit_ref_argument(argument: &Expr) -> Result<String, String> {
    match &argument.kind {
        ExprKind::Ref { value, .. } => {
            let binding = value
                .binding
                .ok_or_else(|| "内部错误：借用参数缺少绑定".to_string())?;
            Ok(format!("(&{})", c_ident(binding)))
        }
        ExprKind::Name(_) => {
            let binding = argument
                .binding
                .ok_or_else(|| "内部错误：引用参数缺少绑定".to_string())?;
            Ok(c_ident(binding))
        }
        _ => Err("内部错误：引用参数表达式形态无效".into()),
    }
}

fn emit_coerced(
    expression: &Expr,
    target: &Type,
    checked: &CheckedProgram,
) -> Result<String, String> {
    let text = emit_expr(expression, checked)?;
    coerce_c_text(text, expression.ty.as_ref(), target)
}

fn coerce_c_text(text: String, source: Option<&Type>, target: &Type) -> Result<String, String> {
    let Some(source) = source else {
        return Ok(text);
    };
    if source == target {
        return Ok(text);
    }
    if source.is_numeric() && target.is_numeric() {
        return Ok(format!("(({})({}))", c_type(target), text));
    }
    if source.is_reference() && target.is_reference() {
        return Ok(text);
    }
    Err(format!("内部错误：无法从 {source} 转换到 {target}"))
}

fn emit_print(args: &[Expr], checked: &CheckedProgram) -> Result<String, String> {
    if args.is_empty() {
        return Ok(format!("printf({})", c_string("\n")));
    }
    if let [Expr {
        kind: ExprKind::FString(parts),
        ..
    }] = args
    {
        let (mut format, values) = format_parts_c(parts, checked)?;
        format.push('\n');
        return Ok(format!(
            "printf({}{})",
            c_string(&format),
            c_arguments(values)
        ));
    }
    let mut format = String::new();
    let mut values = Vec::new();
    for (index, arg) in args.iter().enumerate() {
        if index > 0 {
            format.push(' ');
        }
        format.push_str(&format_piece(arg, &mut values, checked)?);
    }
    format.push('\n');
    Ok(format!(
        "printf({}{})",
        c_string(&format),
        c_arguments(values)
    ))
}

fn format_c_expr(parts: &[FStringPart], checked: &CheckedProgram) -> Result<String, String> {
    let (format, values) = format_parts_c(parts, checked)?;
    Ok(format!(
        "sv_format({}{})",
        c_string(&format),
        c_arguments(values)
    ))
}

fn format_parts_c(
    parts: &[FStringPart],
    checked: &CheckedProgram,
) -> Result<(String, Vec<String>), String> {
    let mut format = String::new();
    let mut values = Vec::new();
    for part in parts {
        match part {
            FStringPart::Text(text) => {
                for ch in text.chars() {
                    if ch == '%' {
                        format.push('%');
                    }
                    format.push(ch);
                }
            }
            FStringPart::Value(value) => {
                format.push_str(&format_piece(value, &mut values, checked)?);
            }
        }
    }
    Ok((format, values))
}

fn format_piece(
    expression: &Expr,
    values: &mut Vec<String>,
    checked: &CheckedProgram,
) -> Result<String, String> {
    let ty = expression
        .ty
        .as_ref()
        .ok_or_else(|| "内部错误：格式化表达式缺少类型".to_string())?;
    let text = emit_expr(expression, checked)?;
    match ty {
        Type::I32 => {
            values.push(format!("(int)({text})"));
            Ok("%d".into())
        }
        Type::I64 => {
            values.push(format!("(long long)({text})"));
            Ok("%lld".into())
        }
        Type::U32 => {
            values.push(format!("(unsigned int)({text})"));
            Ok("%u".into())
        }
        Type::U64 => {
            values.push(format!("(unsigned long long)({text})"));
            Ok("%llu".into())
        }
        Type::F32 => {
            values.push(format!("(double)({text})"));
            Ok("%.9g".into())
        }
        Type::F64 => {
            values.push(format!("(double)({text})"));
            Ok("%.17g".into())
        }
        Type::Bool => {
            values.push(format!("(({text}) ? \"true\" : \"false\")"));
            Ok("%s".into())
        }
        Type::String => {
            values.push(text);
            Ok("%s".into())
        }
        Type::Void => Err("内部错误：不能格式化 void".into()),
        Type::Ref { .. } => Err("内部错误：不能格式化引用".into()),
        Type::Tensor { .. } => Err("内部错误：C 后端不支持格式化 Tensor".into()),
    }
}

fn c_arguments(values: Vec<String>) -> String {
    if values.is_empty() {
        String::new()
    } else {
        format!(", {}", values.join(", "))
    }
}

fn integer_literal_c(expression: &Expr) -> Result<String, String> {
    let value = match signed_integer_literal(expression) {
        Some(result) => result?,
        None => return Err("内部错误：不是整数常量".into()),
    };
    let ty = expression
        .ty
        .as_ref()
        .ok_or_else(|| "内部错误：整数常量缺少类型".to_string())?;
    match ty {
        Type::I32 if value == i32::MIN as i128 => Ok("INT32_MIN".into()),
        Type::I64 if value == i64::MIN as i128 => Ok("INT64_MIN".into()),
        Type::I32 | Type::I64 => Ok(format!("(({})({value}LL))", c_type(ty))),
        Type::U32 | Type::U64 => Ok(format!("(({})({value}ULL))", c_type(ty))),
        Type::F32 | Type::F64 => Ok(format!("(({})({value}.0))", c_type(ty))),
        _ => Err(format!("内部错误：整数常量类型为 {ty}")),
    }
}

fn float_literal_c(expression: &Expr) -> Result<String, String> {
    let mut text =
        float_literal_text(expression).ok_or_else(|| "内部错误：不是浮点常量".to_string())?;
    if let Some(stripped) = text.strip_prefix('+') {
        text = stripped.to_string();
    }
    let ty = expression
        .ty
        .as_ref()
        .ok_or_else(|| "内部错误：浮点常量缺少类型".to_string())?;
    match ty {
        Type::F32 | Type::F64 => Ok(format!("(({})({text}))", c_type(ty))),
        _ => Err(format!("内部错误：浮点常量类型为 {ty}")),
    }
}

fn c_type(ty: &Type) -> String {
    match ty {
        Type::I32 => "int32_t".into(),
        Type::I64 => "int64_t".into(),
        Type::U32 => "uint32_t".into(),
        Type::U64 => "uint64_t".into(),
        Type::F32 => "float".into(),
        Type::F64 => "double".into(),
        Type::Bool => "bool".into(),
        Type::String => "const char *".into(),
        Type::Void => "void".into(),
        Type::Tensor { .. } => "SV_TENSOR_UNSUPPORTED".into(),
        Type::Ref { mutable, inner } => {
            if *mutable {
                format!("{} *", c_type(inner))
            } else if **inner == Type::String {
                "const char **".into()
            } else {
                format!("const {} *", c_type(inner))
            }
        }
    }
}

fn c_ident(binding: usize) -> String {
    format!("sv_v_{binding}")
}

fn c_function(name: &str) -> String {
    format!(
        "sylva_fn_{}",
        name.as_bytes()
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect::<String>()
    )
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
            0 => out.push_str("\\x00\"\""),
            0x20..=0x7e => out.push(*byte as char),
            byte => out.push_str(&format!("\\x{byte:02x}\"\"")),
        }
    }
    out.push('"');
    out
}

fn type_contains_tensor(ty: &Type) -> bool {
    match ty {
        Type::Tensor { .. } => true,
        Type::Ref { inner, .. } => type_contains_tensor(inner),
        _ => false,
    }
}

fn program_contains_tensor(checked: &CheckedProgram) -> bool {
    checked.function_types.values().any(|(params, ret)| {
        params
            .iter()
            .chain(std::iter::once(ret))
            .any(type_contains_tensor)
    }) || checked
        .bindings
        .values()
        .any(|binding| type_contains_tensor(&binding.ty))
        || checked
            .program
            .functions
            .iter()
            .any(|function| function.body.iter().any(stmt_contains_tensor))
        || checked.program.statements.iter().any(stmt_contains_tensor)
}

fn stmt_contains_tensor(statement: &Stmt) -> bool {
    match statement {
        Stmt::Let { value, .. } => expr_contains_tensor(value),
        Stmt::Assign { target, value, .. } => {
            let target_tensor = match target {
                AssignTarget::Name { .. } => false,
                AssignTarget::Deref(inner) => expr_contains_tensor(inner),
            };
            target_tensor || expr_contains_tensor(value)
        }
        Stmt::Expr(expression) => expr_contains_tensor(expression),
        Stmt::Return(value, _) => value.as_ref().is_some_and(expr_contains_tensor),
        Stmt::If {
            branches,
            otherwise,
        } => {
            branches.iter().any(|(condition, body)| {
                expr_contains_tensor(condition) || body.iter().any(stmt_contains_tensor)
            }) || otherwise
                .as_ref()
                .is_some_and(|body| body.iter().any(stmt_contains_tensor))
        }
        Stmt::While { condition, body } => {
            expr_contains_tensor(condition) || body.iter().any(stmt_contains_tensor)
        }
        Stmt::ForRange {
            start,
            end,
            step,
            body,
            ..
        } => {
            expr_contains_tensor(start)
                || expr_contains_tensor(end)
                || step.as_ref().is_some_and(expr_contains_tensor)
                || body.iter().any(stmt_contains_tensor)
        }
        Stmt::Break(_) | Stmt::Continue(_) => false,
    }
}

fn expr_contains_tensor(expression: &Expr) -> bool {
    if expression.ty.as_ref().is_some_and(type_contains_tensor) {
        return true;
    }
    match &expression.kind {
        ExprKind::Unary { value, .. }
        | ExprKind::Ref { value, .. }
        | ExprKind::Deref { value }
        | ExprKind::Transpose { value } => expr_contains_tensor(value),
        ExprKind::Binary { left, right, .. } => {
            expr_contains_tensor(left) || expr_contains_tensor(right)
        }
        ExprKind::TensorLiteral(items) => items.iter().any(expr_contains_tensor),
        ExprKind::Call { args, .. } => args.iter().any(expr_contains_tensor),
        ExprKind::FString(parts) => parts.iter().any(|part| match part {
            FStringPart::Text(_) => false,
            FStringPart::Value(value) => expr_contains_tensor(value),
        }),
        ExprKind::Int(_)
        | ExprKind::Float(_)
        | ExprKind::Bool(_)
        | ExprKind::String(_)
        | ExprKind::Name(_) => false,
    }
}

fn line(out: &mut String, depth: usize, text: &str) {
    out.push_str(&"    ".repeat(depth));
    out.push_str(text);
    out.push('\n');
}
