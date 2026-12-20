//! Rust backend for Sylva: emits a self-contained native program for the
//! default Rust code path. The platform runtime templates live in
//! `runtime_windows.rs` / `runtime_linux.rs`; cooperative tasks and HTTP live
//! in `task_runtime.rs` / `http_runtime.rs` and are only embedded when used.

use crate::ast::{
    AssignTarget, DimSpec, Expr, ExprKind, FStringPart, Function, Stmt, TensorDtype, TensorShape,
    Type,
};
use crate::http_runtime::HTTP_RUNTIME;
use crate::literal::{
    float_literal_text, is_float_literal, is_integer_literal, signed_integer_literal,
};
use crate::runtime_linux::LINUX_RUNTIME;
use crate::runtime_windows::WINDOWS_RUNTIME;
use crate::semantic::{is_task_builtin, is_tensor_builtin, numeric_promotion, CheckedProgram};
use crate::shape;
use crate::task_runtime::TASK_RUNTIME;
use crate::tensor_runtime::TENSOR_RUNTIME;
use std::cell::Cell;
use std::collections::HashMap;

pub fn generate_rust(checked: &CheckedProgram) -> Result<String, String> {
    let mut out = String::from(if cfg!(windows) {
        WINDOWS_RUNTIME
    } else {
        LINUX_RUNTIME
    });
    out.push('\n');
    if crate::semantic::program_uses_tensor(checked) {
        out.push_str(TENSOR_RUNTIME);
        out.push('\n');
    }
    if checked.uses_tasks || checked.uses_http {
        out.push_str("mod sv_task_rt {\n");
        out.push_str(TASK_RUNTIME);
        out.push_str("}\n");
    }
    if checked.uses_http {
        out.push_str("mod sv_http_rt {\n");
        out.push_str(HTTP_RUNTIME);
        out.push_str("}\n");
    }
    for function in &checked.program.functions {
        emit_function(&mut out, function, checked)?;
        out.push('\n');
    }
    let emitter = Emitter {
        checked,
        return_type: None,
        tail_expr: Some(format!(
            "{{ sv_task_rt::sv_task_raise(String::from({})); }}",
            rust_string("顶层 await/raise 出现在顶层语句中且任务失败")
        )),
        temp_counter: Cell::new(0),
        symbol_locals: HashMap::new(),
    };
    if cfg!(windows) {
        out.push_str("#[no_mangle]\npub extern \"system\" fn mainCRTStartup() -> ! {\n");
        line(&mut out, 1, "unsafe { SetConsoleOutputCP(65001); }");
        emitter.statements(&mut out, &checked.program.statements, 1)?;
        emit_program_epilogue(&mut out, checked, 1, "unsafe { ExitProcess(0) }");
        out.push_str("}\n");
    } else {
        out.push_str("fn main() {\n");
        emitter.statements(&mut out, &checked.program.statements, 1)?;
        emit_program_epilogue(&mut out, checked, 1, "std::process::exit(0)");
        out.push_str("}\n");
    }
    Ok(out)
}

/// Emits the end of `main`: drains detached tasks, reports unobserved task
/// failures and exits with `exit_statement`.
fn emit_program_epilogue(
    out: &mut String,
    checked: &CheckedProgram,
    depth: usize,
    exit_statement: &str,
) {
    if checked.uses_tasks || checked.uses_http {
        line(out, depth, "sv_task_rt::sv_task_drain();");
        line(out, depth, "sv_task_rt::sv_task_shutdown();");
    }
    line(out, depth, exit_statement);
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
        .map(|(index, param)| {
            format!(
                "mut {}: {}",
                ident(param.binding),
                rust_type(&param_types[index])
            )
        })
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
    for (index, param) in function.params.iter().enumerate() {
        let (shape, place) = match &param_types[index] {
            Type::Tensor { shape, .. } => (shape, ident(param.binding)),
            Type::Ref { inner, .. } => match inner.as_ref() {
                Type::Tensor { shape, .. } => (shape, format!("(*{})", ident(param.binding))),
                _ => continue,
            },
            _ => continue,
        };
        if let Some(pattern) = tensor_shape_pattern(shape) {
            let label = format!("函数 `{}` 的参数 `{}`", function.name, param.name);
            line(
                out,
                1,
                &format!(
                    "sv_tensor_expect_shape(&{place}, &{pattern}, {});",
                    rust_string(&label)
                ),
            );
        }
    }
    let mut symbol_locals: HashMap<String, String> = HashMap::new();
    for (index, param) in function.params.iter().enumerate() {
        let (shape, place) = match &param_types[index] {
            Type::Tensor { shape, .. } => (shape, ident(param.binding)),
            Type::Ref { inner, .. } => match inner.as_ref() {
                Type::Tensor { shape, .. } => (shape, format!("(*{})", ident(param.binding))),
                _ => continue,
            },
            _ => continue,
        };
        let TensorShape::Known(dims) = shape else {
            continue;
        };
        for (axis, dim) in dims.iter().enumerate() {
            let DimSpec::Symbol(name) = dim else {
                continue;
            };
            let access = format!("({place}).shape[{axis}]");
            if let Some(existing) = symbol_locals.get(name) {
                let message = format!(
                    "函数 `{}` 的符号维度 `{name}` 在参数间不一致",
                    function.name
                );
                line(
                    out,
                    1,
                    &format!(
                        "if {access} != {existing} {{ sv_tensor_fail({}); }}",
                        rust_string(&message)
                    ),
                );
            } else {
                let local = format!("sv_symbol_dim_{}", symbol_locals.len());
                line(out, 1, &format!("let {local} = {access};"));
                symbol_locals.insert(name.clone(), local);
            }
        }
    }
    let emitter = Emitter {
        checked,
        return_type: Some(return_type.clone()),
        tail_expr: None,
        temp_counter: Cell::new(0),
        symbol_locals,
    };
    if matches!(return_type, Type::Never) {
        // `raise(...)` performs `!`-typed divergence in place of a return.
        emitter.statements(out, &function.body, 1)?;
    } else if *return_type != Type::Void {
        // Same block as the body so `return expr` statements (which may move
        // captured String values out of a task closure) are allowed, and the
        // final expression produced by generator-built bodies (e.g. void tasks
        // that end in a spawned child's await) is returned as the value.
        line(out, 1, "{");
        emitter.statements(out, &function.body, 2)?;
        let tail = emitter.tail_value(return_type)?;
        line(out, 2, &format!("return {tail};"));
        line(out, 1, "}");
    } else {
        emitter.statements(out, &function.body, 1)?;
    }
    line(out, 0, "}");
    Ok(())
}

struct Emitter<'a> {
    checked: &'a CheckedProgram,
    return_type: Option<Type>,
    /// Rust expression to use as the implicit tail value of a body when it
    /// does not already end in a `return` statement. Builtin bodies such as
    /// `server.*` calls reference a synthetic binding, so the emitter rewrites
    /// `return expr` and the implicit tail to that expression.
    tail_expr: Option<String>,
    temp_counter: Cell<usize>,
    symbol_locals: HashMap<String, String>,
}

impl Emitter<'_> {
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
                let initializer = if declared.is_reference() {
                    self.ref_expr(value, &declared)?
                } else {
                    let text = self.expr(value)?;
                    self.coerce(text, value.ty.as_ref(), &declared)?
                };
                line(
                    out,
                    depth,
                    &format!(
                        "let mut {}: {} = {initializer};",
                        ident(*binding),
                        rust_type(&declared)
                    ),
                );
                let binding_type = self.binding(*binding)?.ty.clone();
                let tensor_binding = match &binding_type {
                    Type::Tensor { shape, .. } => Some((shape, ident(*binding))),
                    Type::Ref { inner, .. } => match inner.as_ref() {
                        Type::Tensor { shape, .. } => {
                            Some((shape, format!("(*{})", ident(*binding))))
                        }
                        _ => None,
                    },
                    _ => None,
                };
                if let Some((shape, place)) = tensor_binding {
                    if let Some(pattern) = tensor_shape_pattern(shape) {
                        line(
                            out,
                            depth,
                            &format!(
                                "sv_tensor_expect_shape(&{place}, &{pattern}, {});",
                                rust_string("变量形状标注")
                            ),
                        );
                    }
                    self.emit_tensor_symbol_checks(out, depth, shape, &place, "变量形状标注");
                }
            }
            Stmt::Assign {
                target, op, value, ..
            } => {
                let (place, target_type) = match target {
                    AssignTarget::Name { binding, .. } => {
                        let info = self.binding(*binding)?;
                        (ident(*binding), info.ty.clone())
                    }
                    AssignTarget::Deref(inner) => {
                        let Some(ref_id) = inner.binding else {
                            return Err("内部错误：解引用赋值缺少引用绑定".into());
                        };
                        let ref_info = self.binding(ref_id)?;
                        let Type::Ref {
                            inner: target_ty, ..
                        } = &ref_info.ty
                        else {
                            return Err("内部错误：解引用目标不是引用类型".into());
                        };
                        (format!("(*{})", ident(ref_id)), target_ty.as_ref().clone())
                    }
                    AssignTarget::Member { object, name } => {
                        let Type::Server = object
                            .ty
                            .clone()
                            .ok_or_else(|| "内部错误：成员赋值目标缺少类型".to_string())?
                        else {
                            return Err("内部错误：成员赋值目标不是 server".into());
                        };
                        let rhs = self.expr(value)?;
                        let call = match name.as_str() {
                            "max_body" => format!("sv_http_rt::sv_server_set_max_body({rhs})"),
                            "timeout_ms" => {
                                format!("sv_http_rt::sv_server_set_timeout_ms({rhs})")
                            }
                            "keepalive" => {
                                format!("sv_http_rt::sv_server_set_keepalive({rhs})")
                            }
                            other => {
                                return Err(format!("内部错误：server 成员 `{other}` 不可赋值"));
                            }
                        };
                        line(out, depth, &format!("{call};"));
                        return Ok(());
                    }
                };
                if target_type.is_tensor() {
                    let rhs = if op == "=" {
                        let text = self.expr(value)?;
                        self.coerce(text, value.ty.as_ref(), &target_type)?
                    } else {
                        self.tensor_compound_expression(&place, &target_type, op, value)?
                    };
                    line(out, depth, &format!("{place} = {rhs};"));
                    if let Type::Tensor { shape, .. } = &target_type {
                        if let Some(pattern) = tensor_shape_pattern(shape) {
                            line(
                                out,
                                depth,
                                &format!(
                                    "sv_tensor_expect_shape(&{place}, &{pattern}, {});",
                                    rust_string("赋值结果")
                                ),
                            );
                        }
                        self.emit_tensor_symbol_checks(out, depth, shape, &place, "赋值结果");
                    }
                } else {
                    let operator = if op == "//=" { "/=" } else { op.as_str() };
                    let rhs = self.expr(value)?;
                    let rhs = self.coerce(rhs, value.ty.as_ref(), &target_type)?;
                    line(out, depth, &format!("{place} {operator} {rhs};"));
                }
            }
            Stmt::Expr(expression) => {
                if let Some(call) = self.http_builtin_expr(expression)? {
                    // A bare builtin call used as a statement: discard any value.
                    line(out, depth, &format!("let _ = {call};"));
                } else {
                    line(out, depth, &format!("{};", self.expr(expression)?));
                }
            }
            Stmt::Import { .. } => {
                // Imports only affect name resolution and runtime selection.
            }
            Stmt::Return(value, _) => {
                if let Some(value) = value {
                    let target = self
                        .return_type
                        .as_ref()
                        .ok_or_else(|| "内部错误：return 缺少函数返回类型".to_string())?;
                    if *target == Type::Void {
                        // `return await(task)` where the task's result is void:
                        // wait for completion (propagating any failure) and
                        // then return from the void function.
                        let waited = self.expr(value)?;
                        line(out, depth, &format!("let _ = {waited};"));
                        line(out, depth, "return;");
                        return Ok(());
                    }
                    let text = if let Some(call) = self.http_builtin_expr(value)? {
                        call
                    } else {
                        let text = self.expr(value)?;
                        self.coerce(text, value.ty.as_ref(), target)?
                    };
                    if let Type::Tensor { shape, .. } = target {
                        if let Some(pattern) = tensor_shape_pattern(shape) {
                            let temporary = self.fresh_temp();
                            line(out, depth, &format!("let {temporary} = {text};"));
                            line(
                                out,
                                depth,
                                &format!(
                                    "sv_tensor_expect_shape(&{temporary}, &{pattern}, {});",
                                    rust_string("函数返回值")
                                ),
                            );
                            self.emit_tensor_symbol_checks(
                                out,
                                depth,
                                shape,
                                &temporary,
                                "函数返回值",
                            );
                            line(out, depth, &format!("return {temporary};"));
                        } else {
                            line(out, depth, &format!("return {text};"));
                        }
                    } else {
                        line(out, depth, &format!("return {text};"));
                    }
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
                line(out, depth, &format!("while {} {{", self.expr(condition)?));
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
                let prefix = format!("sv_range_{}", binding);
                let start_text = self.expr(start)?;
                let start_text = self.coerce(start_text, start.ty.as_ref(), &Type::I64)?;
                let end_text = self.expr(end)?;
                let end_text = self.coerce(end_text, end.ty.as_ref(), &Type::I64)?;
                let step_text = if let Some(step) = step {
                    let text = self.expr(step)?;
                    self.coerce(text, step.ty.as_ref(), &Type::I64)?
                } else {
                    "1i64".to_string()
                };
                line(
                    out,
                    depth,
                    &format!("let {prefix}_start: i64 = {start_text};"),
                );
                line(out, depth, &format!("let {prefix}_end: i64 = {end_text};"));
                line(
                    out,
                    depth,
                    &format!("let {prefix}_step: i64 = {step_text};"),
                );
                line(
                    out,
                    depth,
                    &format!(
                        "for mut {} in SvRange::new({prefix}_start, {prefix}_end, {prefix}_step) {{",
                        ident(*binding)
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

    fn expr(&self, expression: &Expr) -> Result<String, String> {
        if is_integer_literal(expression) {
            return integer_literal_expr(expression);
        }
        if is_float_literal(expression) {
            return float_literal_expr(expression);
        }
        if let Some(call) = self.http_builtin_expr(expression)? {
            return Ok(call);
        }
        match &expression.kind {
            ExprKind::Int(_) | ExprKind::Float(_) => unreachable!(),
            ExprKind::Bool(value) => Ok(value.to_string()),
            ExprKind::String(value) => Ok(format!("String::from({})", rust_string(value))),
            ExprKind::FString(parts) => self.format_expr(parts),
            ExprKind::Arg { value, .. } => self.expr(value),
            ExprKind::Member { name, .. } => Err(format!(
                "内部错误：成员访问 `.{name}` 未在语义阶段解析为可生成的表达式（{}:{}）",
                expression.span.line, expression.span.column
            )),
            ExprKind::MethodCall { name, .. } => Err(format!(
                "内部错误：方法调用 `.{name}(...)` 未在语义阶段解析为可生成的表达式（{}:{}）",
                expression.span.line, expression.span.column
            )),
            ExprKind::Name(_) => {
                if expression.binding.is_none() && expression.ty == Some(Type::Server) {
                    return Ok("sv_http_rt::SvServer".into());
                }
                let Some(binding) = expression.binding else {
                    return Err("内部错误：变量引用缺少绑定".into());
                };
                let name = ident(binding);
                if matches!(
                    expression.ty,
                    Some(Type::String)
                        | Some(Type::Tensor { .. })
                        | Some(Type::Response)
                        | Some(Type::Request)
                        | Some(Type::Task { .. })
                ) {
                    // Value semantics: strings, tensors and the handle-like
                    // HTTP/task values are reference-counted, so reading a
                    // variable hands out a cheap clone. Method receivers are
                    // emitted as plain places by `expr_for_http_receiver`
                    // (set_header mutates the variable itself).
                    Ok(format!("{name}.clone()"))
                } else {
                    Ok(name)
                }
            }
            ExprKind::Unary { op, value } => {
                if value.ty.as_ref().is_some_and(Type::is_tensor) {
                    let Type::Tensor { dtype, .. } = value.ty.as_ref().unwrap() else {
                        unreachable!()
                    };
                    return match op.as_str() {
                        "-" => {
                            let operand = self.tensor_operand_ref(value)?;
                            Ok(format!(
                                "sv_tensor_neg_{}({operand})",
                                tensor_dtype_suffix(dtype)
                            ))
                        }
                        "+" => self.expr(value),
                        other => Err(format!("内部错误：Tensor 不支持一元运算符 `{other}`")),
                    };
                }
                let text = self.expr(value)?;
                match op.as_str() {
                    "not" => Ok(format!("(!{text})")),
                    "+" => Ok(format!("({text})")),
                    "-" => Ok(format!("(-{text})")),
                    other => Err(format!("内部错误：不支持的一元运算符 `{other}`")),
                }
            }
            ExprKind::Binary { left, op, right } => {
                if matches!(op.as_str(), "and" | "or") {
                    let left_text = self.expr(left)?;
                    let right_text = self.expr(right)?;
                    let operator = if op == "and" { "&&" } else { "||" };
                    return Ok(format!("({left_text} {operator} {right_text})"));
                }
                if matches!(op.as_str(), "==" | "!=" | "<" | "<=" | ">" | ">=") {
                    let left_text = self.expr(left)?;
                    let right_text = self.expr(right)?;
                    let left_ty = left
                        .ty
                        .as_ref()
                        .ok_or_else(|| "内部错误：比较左值缺少类型".to_string())?;
                    let right_ty = right
                        .ty
                        .as_ref()
                        .ok_or_else(|| "内部错误：比较右值缺少类型".to_string())?;
                    if left_ty.is_numeric() && right_ty.is_numeric() {
                        let target = numeric_promotion(left_ty, right_ty)
                            .ok_or_else(|| "内部错误：比较数值没有公共类型".to_string())?;
                        let left_text = self.coerce(left_text, Some(left_ty), &target)?;
                        let right_text = self.coerce(right_text, Some(right_ty), &target)?;
                        return Ok(format!("({left_text} {op} {right_text})"));
                    }
                    return Ok(format!("({left_text} {op} {right_text})"));
                }
                if op == "@" {
                    let left_operand = self.tensor_operand_ref(left)?;
                    let right_operand = self.tensor_operand_ref(right)?;
                    let aggregate = match expression.ty.as_ref() {
                        Some(Type::Tensor { .. }) => "matmul",
                        Some(Type::F32) => "dot_f32",
                        Some(Type::F64) => "dot_f64",
                        other => {
                            return Err(format!(
                                "内部错误：Tensor 矩阵乘法结果类型为 {other:?}，不是 Tensor、f32 或 f64"
                            ))
                        }
                    };
                    return Ok(format!(
                        "sv_tensor_{aggregate}({left_operand}, {right_operand})"
                    ));
                }
                if left.ty.as_ref().is_some_and(Type::is_tensor)
                    || right.ty.as_ref().is_some_and(Type::is_tensor)
                {
                    return self.tensor_binary_expression(left, op, right);
                }
                let left_text = self.expr(left)?;
                let right_text = self.expr(right)?;
                let target = expression
                    .ty
                    .as_ref()
                    .ok_or_else(|| "内部错误：二元表达式缺少结果类型".to_string())?;
                let left_text = self.coerce(left_text, left.ty.as_ref(), target)?;
                let right_text = self.coerce(right_text, right.ty.as_ref(), target)?;
                let operator = match op.as_str() {
                    "//" => "/",
                    other => other,
                };
                Ok(format!("({left_text} {operator} {right_text})"))
            }
            ExprKind::Ref { .. } => Err("内部错误：引用表达式出现在值上下文".into()),
            ExprKind::Deref { value } => {
                let Some(ref_id) = value.binding else {
                    return Err("内部错误：解引用缺少引用绑定".into());
                };
                let info = self.binding(ref_id)?;
                let Type::Ref { inner, .. } = &info.ty else {
                    return Err("内部错误：解引用目标不是引用类型".into());
                };
                let text = format!("(*{})", ident(ref_id));
                if **inner == Type::String || inner.is_tensor() {
                    Ok(format!("{text}.clone()"))
                } else {
                    Ok(text)
                }
            }
            ExprKind::TensorLiteral(_) => self.tensor_literal_expression(expression),
            ExprKind::Transpose { value } => {
                let operand = self.tensor_operand_ref(value)?;
                Ok(format!("sv_tensor_transpose({operand})"))
            }
            ExprKind::Call { name, args } if name == "print" => self.print_expr(args),
            ExprKind::Call { name, args } if is_task_builtin(name) => {
                self.task_builtin_expression(name, args, expression)
            }
            ExprKind::Call { name, args } if is_tensor_builtin(name) => {
                self.tensor_builtin_expression(name, args, expression)
            }
            ExprKind::Call { name, args } => {
                let params = self
                    .checked
                    .function_types
                    .get(name)
                    .map(|(params, _)| params.clone())
                    .ok_or_else(|| format!("内部错误：找不到函数 `{name}`"))?;
                let mut rendered = Vec::new();
                for (arg, param) in args.iter().zip(params.iter()) {
                    if param.is_reference() {
                        rendered.push(self.ref_argument(arg, param)?);
                    } else {
                        let text = self.expr(arg)?;
                        rendered.push(self.coerce(text, arg.ty.as_ref(), param)?);
                    }
                }
                Ok(format!("{}({})", function_name(name), rendered.join(", ")))
            }
        }
    }

    fn ref_expr(&self, expression: &Expr, target: &Type) -> Result<String, String> {
        let Type::Ref { mutable, .. } = target else {
            return Err("内部错误：引用初始化目标不是引用类型".into());
        };
        if matches!(expression.ty, Some(Type::Server)) {
            // The server singleton is a zero-sized value; a reference expression
            // keeps the surface syntax but codegen uses the value directly.
            return Ok("sv_http_rt::SvServer".to_string());
        }
        match &expression.kind {
            ExprKind::Ref { value, .. } => {
                let ExprKind::Name(_) = &value.kind else {
                    return Err("内部错误：借用目标不是变量".into());
                };
                let Some(binding) = value.binding else {
                    return Err("内部错误：借用目标缺少绑定".into());
                };
                if *mutable {
                    Ok(format!("&mut {}", ident(binding)))
                } else {
                    Ok(format!("&{}", ident(binding)))
                }
            }
            ExprKind::Name(_) => {
                let Some(binding) = expression.binding else {
                    return Err("内部错误：引用重借用缺少绑定".into());
                };
                if *mutable {
                    Ok(format!("&mut *{}", ident(binding)))
                } else {
                    Ok(format!("&*{}", ident(binding)))
                }
            }
            _ => Err("内部错误：引用初始化表达式形态无效".into()),
        }
    }

    fn ref_argument(&self, argument: &Expr, target: &Type) -> Result<String, String> {
        self.ref_expr(argument, target)
    }

    fn tensor_operand_ref(&self, expression: &Expr) -> Result<String, String> {
        match &expression.kind {
            ExprKind::Name(_) => {
                let binding = expression
                    .binding
                    .ok_or_else(|| "内部错误：Tensor 变量缺少绑定".to_string())?;
                Ok(format!("&{}", ident(binding)))
            }
            ExprKind::Deref { value } => {
                let binding = value
                    .binding
                    .ok_or_else(|| "内部错误：Tensor 解引用缺少绑定".to_string())?;
                Ok(format!("&(*{})", ident(binding)))
            }
            _ => {
                let text = self.expr(expression)?;
                Ok(format!("&{{{text}}}"))
            }
        }
    }

    fn emit_tensor_symbol_checks(
        &self,
        out: &mut String,
        depth: usize,
        shape: &TensorShape,
        place: &str,
        label: &str,
    ) {
        let TensorShape::Known(dims) = shape else {
            return;
        };
        for (axis, dim) in dims.iter().enumerate() {
            let DimSpec::Symbol(name) = dim else {
                continue;
            };
            let Some(local) = self.symbol_locals.get(name) else {
                continue;
            };
            let message = format!("{label}的符号维度 `{name}` 与函数参数约束不一致");
            line(
                out,
                depth,
                &format!(
                    "if ({place}).shape[{axis}] != {local} {{ sv_tensor_fail({}); }}",
                    rust_string(&message)
                ),
            );
        }
    }

    fn display_expr(&self, expression: &Expr, allow_borrow: bool) -> Result<String, String> {
        if allow_borrow && expression.ty.as_ref().is_some_and(Type::is_tensor) {
            match &expression.kind {
                ExprKind::Name(_) => {
                    let binding = expression
                        .binding
                        .ok_or_else(|| "内部错误：Tensor 打印变量缺少绑定".to_string())?;
                    return Ok(format!("&{}", ident(binding)));
                }
                ExprKind::Deref { value } => {
                    let binding = value
                        .binding
                        .ok_or_else(|| "内部错误：Tensor 打印引用缺少绑定".to_string())?;
                    return Ok(format!("&(*{})", ident(binding)));
                }
                _ => {}
            }
        }
        self.expr(expression)
    }

    fn flatten_tensor_literal(
        &self,
        expression: &Expr,
        output: &mut Vec<String>,
    ) -> Result<(), String> {
        if let ExprKind::TensorLiteral(items) = &expression.kind {
            for item in items {
                self.flatten_tensor_literal(item, output)?;
            }
            return Ok(());
        }
        output.push(self.expr(expression)?);
        Ok(())
    }

    fn tensor_literal_expression(&self, expression: &Expr) -> Result<String, String> {
        let Some(Type::Tensor { dtype, shape }) = &expression.ty else {
            return Err("内部错误：Tensor 字面量缺少类型".into());
        };
        let Some(dims) = shape::static_dim_values(shape) else {
            return Err("内部错误：Tensor 字面量缺少静态形状".into());
        };
        let mut values = Vec::new();
        self.flatten_tensor_literal(expression, &mut values)?;
        let shape_text = dims
            .iter()
            .map(|dim| format!("{dim}usize"))
            .collect::<Vec<_>>()
            .join(", ");
        let suffix = tensor_dtype_suffix(dtype);
        Ok(format!(
            "sv_tensor_from_data_{suffix}(alloc::vec![{shape_text}], alloc::vec![{}])",
            values.join(", ")
        ))
    }

    fn dim_vec_expression(&self, args: &[Expr]) -> Result<String, String> {
        let mut dims = Vec::with_capacity(args.len());
        for arg in args {
            let text = self.expr(arg)?;
            let text = self.coerce(text, arg.ty.as_ref(), &Type::I64)?;
            dims.push(format!("sv_dim({text})"));
        }
        Ok(format!("alloc::vec![{}]", dims.join(", ")))
    }

    fn tensor_builtin_expression(
        &self,
        name: &str,
        args: &[Expr],
        result: &Expr,
    ) -> Result<String, String> {
        if name == "set_seed" {
            let seed = self.expr(&args[0])?;
            return Ok(format!("sv_set_seed({seed} as u64)"));
        }
        if matches!(name, "to_f32" | "to_f64") {
            let target_dtype = if name == "to_f32" {
                TensorDtype::F32
            } else {
                TensorDtype::F64
            };
            let target_scalar = scalar_type_for_dtype(&target_dtype);
            let source_type = args[0]
                .ty
                .as_ref()
                .ok_or_else(|| "内部错误：dtype 转换参数缺少类型".to_string())?;
            return match source_type {
                Type::Tensor { dtype, .. } => {
                    if *dtype == target_dtype {
                        self.expr(&args[0])
                    } else {
                        let operand = self.tensor_operand_ref(&args[0])?;
                        Ok(format!(
                            "sv_tensor_to_{}({operand})",
                            tensor_dtype_suffix(&target_dtype)
                        ))
                    }
                }
                ty if ty.is_numeric() => {
                    let text = self.expr(&args[0])?;
                    self.coerce(text, Some(ty), &target_scalar)
                }
                other => Err(format!(
                    "内部错误：dtype 转换参数类型为 {other}，不是数值或 Tensor"
                )),
            };
        }
        let (dtype, suffix) = match name {
            "sum" | "mean" => match result.ty.as_ref() {
                Some(Type::F32) => (TensorDtype::F32, "f32"),
                Some(Type::F64) => (TensorDtype::F64, "f64"),
                other => {
                    return Err(format!(
                        "内部错误：Tensor 归约结果类型为 {other:?}，不是 f32/f64"
                    ))
                }
            },
            _ => match result.ty.as_ref() {
                Some(Type::Tensor { dtype, .. }) => (dtype.clone(), tensor_dtype_suffix(dtype)),
                other => {
                    return Err(format!(
                        "内部错误：Tensor 内建 `{name}` 的结果类型为 {other:?}"
                    ))
                }
            },
        };
        match name {
            "zeros" => Ok(format!(
                "sv_tensor_zeros_{suffix}({})",
                self.dim_vec_expression(args)?
            )),
            "ones" => Ok(format!(
                "sv_tensor_ones_{suffix}({})",
                self.dim_vec_expression(args)?
            )),
            "randn" => Ok(format!(
                "sv_tensor_randn_{suffix}({})",
                self.dim_vec_expression(args)?
            )),
            "full" => {
                let (dims, fill) = args.split_at(args.len() - 1);
                let scalar_type = scalar_type_for_dtype(&dtype);
                let fill_text = self.expr(&fill[0])?;
                let fill_text = self.coerce(fill_text, fill[0].ty.as_ref(), &scalar_type)?;
                Ok(format!(
                    "sv_tensor_full_{suffix}({}, {fill_text})",
                    self.dim_vec_expression(dims)?
                ))
            }
            "reshape" => {
                let source = self.tensor_operand_ref(&args[0])?;
                let dims = self.dim_vec_expression(&args[1..])?;
                Ok(format!("sv_tensor_reshape({source}, {dims})"))
            }
            "sum" | "mean" | "relu" | "silu" | "softmax" | "abs" | "sqrt" | "exp" | "log"
            | "sigmoid" | "tanh" => {
                let argument = self.tensor_operand_ref(&args[0])?;
                Ok(format!("sv_tensor_{name}_{suffix}({argument})"))
            }
            _ => Err(format!("内部错误：未知 Tensor 内建 `{name}`")),
        }
    }

    fn tensor_compound_expression(
        &self,
        place: &str,
        target: &Type,
        op: &str,
        value: &Expr,
    ) -> Result<String, String> {
        let Type::Tensor { dtype, .. } = target else {
            return Err("内部错误：Tensor 复合赋值目标类型错误".into());
        };
        let suffix = tensor_dtype_suffix(dtype);
        let operation = match op {
            "+=" => "add",
            "-=" => "sub",
            "*=" => "mul",
            "/=" => "div",
            other => return Err(format!("内部错误：不支持的 Tensor 复合赋值 `{other}`")),
        };
        if value.ty.as_ref().is_some_and(|ty| ty.is_tensor()) {
            let rhs = self.tensor_operand_ref(value)?;
            Ok(format!("sv_tensor_{operation}_{suffix}(&{place}, {rhs})"))
        } else {
            let scalar_type = scalar_type_for_dtype(dtype);
            let scalar = self.expr(value)?;
            let scalar = self.coerce(scalar, value.ty.as_ref(), &scalar_type)?;
            Ok(format!(
                "sv_tensor_{operation}_scalar_{suffix}(&{place}, {scalar})"
            ))
        }
    }

    fn tensor_binary_expression(
        &self,
        left: &Expr,
        op: &str,
        right: &Expr,
    ) -> Result<String, String> {
        let left_type = left
            .ty
            .as_ref()
            .ok_or_else(|| "内部错误：Tensor 二元运算左值缺少类型".to_string())?;
        let right_type = right
            .ty
            .as_ref()
            .ok_or_else(|| "内部错误：Tensor 二元运算右值缺少类型".to_string())?;
        match (left_type, right_type) {
            (
                Type::Tensor {
                    dtype: left_dtype, ..
                },
                Type::Tensor {
                    dtype: right_dtype, ..
                },
            ) => {
                if left_dtype != right_dtype {
                    return Err("内部错误：Tensor 二元运算两侧 dtype 不一致".into());
                }
                let operation = match op {
                    "+" => "add",
                    "-" => "sub",
                    "*" => "mul",
                    "/" => "div",
                    other => return Err(format!("内部错误：Tensor 不支持运算符 `{other}`")),
                };
                let left_operand = self.tensor_operand_ref(left)?;
                let right_operand = self.tensor_operand_ref(right)?;
                Ok(format!(
                    "sv_tensor_{operation}_{}({left_operand}, {right_operand})",
                    tensor_dtype_suffix(left_dtype)
                ))
            }
            (Type::Tensor { dtype, .. }, scalar) if scalar.is_numeric() => {
                let scalar_type = scalar_type_for_dtype(dtype);
                let scalar_text = self.expr(right)?;
                let scalar_text = self.coerce(scalar_text, right.ty.as_ref(), &scalar_type)?;
                let operation = match op {
                    "+" => "add_scalar",
                    "-" => "sub_scalar",
                    "*" => "mul_scalar",
                    "/" => "div_scalar",
                    other => return Err(format!("内部错误：Tensor 不支持运算符 `{other}`")),
                };
                let tensor = self.tensor_operand_ref(left)?;
                Ok(format!(
                    "sv_tensor_{operation}_{}({tensor}, {scalar_text})",
                    tensor_dtype_suffix(dtype)
                ))
            }
            (scalar, Type::Tensor { dtype, .. }) if scalar.is_numeric() => {
                let scalar_type = scalar_type_for_dtype(dtype);
                let scalar_text = self.expr(left)?;
                let scalar_text = self.coerce(scalar_text, left.ty.as_ref(), &scalar_type)?;
                let operation = match op {
                    "+" => "add_scalar",
                    "-" => "rsub_scalar",
                    "*" => "mul_scalar",
                    "/" => "rdiv_scalar",
                    other => return Err(format!("内部错误：Tensor 不支持运算符 `{other}`")),
                };
                let tensor = self.tensor_operand_ref(right)?;
                Ok(format!(
                    "sv_tensor_{operation}_{}({tensor}, {scalar_text})",
                    tensor_dtype_suffix(dtype)
                ))
            }
            _ => Err(format!(
                "内部错误：不支持的 Tensor 二元运算 {left_type} `{op}` {right_type}"
            )),
        }
    }

    /// Rust expression used as the implicit tail value of the current body.
    /// Functions whose bodies end in `return` still get an (unreachable) tail so
    /// that `return` statements may move values out of the generated block.
    fn tail_value(&self, return_type: &Type) -> Result<String, String> {
        if let Some(tail) = &self.tail_expr {
            return Ok(tail.clone());
        }
        Ok(format!(
            "{{ sv_fail({}); #[allow(unreachable_code)] {{ loop {{}} }} }}",
            rust_string(&format!(
                "Sylva internal error: 返回类型为 {return_type} 的函数缺少 return 语句"
            ))
        ))
    }

    /// Emits `spawn(expr)`, `await(task)`, `raise(message)`, `sleep_ms(ms)` and
    /// `yield_now()`.
    fn task_builtin_expression(
        &self,
        name: &str,
        args: &[Expr],
        _result: &Expr,
    ) -> Result<String, String> {
        match name {
            "spawn" => self.spawn_expression(&args[0]),
            "await" => {
                let handle = self.expr(&args[0])?;
                Ok(format!("sv_task_rt::sv_task_await_or_fail(&({handle}))"))
            }
            "raise" => {
                let message = self.expr(&args[0])?;
                Ok(format!("sv_task_rt::sv_task_raise({message})"))
            }
            "sleep_ms" => {
                let millis = self.expr(&args[0])?;
                let millis = self.coerce(millis, args[0].ty.as_ref(), &Type::I64)?;
                Ok(format!("sv_task_rt::sv_sleep_ms({millis})"))
            }
            "yield_now" => Ok("sv_task_rt::sv_task_yield()".to_string()),
            other => Err(format!("内部错误：未知协程内建 `{other}`")),
        }
    }

    /// Emits `spawn(expr)`. The spawned expression is evaluated inside the new
    /// task on its first resume. The `move ||` closure captures every variable
    /// the expression mentions **by value**, as the task-boundary rule
    /// requires: reference-counted values (`String`, `Tensor`, `Task`,
    /// `Response`, `Request`) are cloned into a shadow local at `spawn` time,
    /// so the caller keeps its own variable untouched and the task owns an
    /// independent snapshot (later mutation of the caller's variable is not
    /// observed by the task, matching copy semantics for scalars).
    fn spawn_expression(&self, task: &Expr) -> Result<String, String> {
        let raw = if let ExprKind::Call {
            name: function,
            args: call_args,
        } = &task.kind
        {
            if self.checked.function_types.contains_key(function) {
                let mut rendered = Vec::new();
                for (arg, param) in call_args
                    .iter()
                    .zip(self.checked.function_types[function].0.iter())
                {
                    let text = self.expr(arg)?;
                    rendered.push(self.coerce(text, arg.ty.as_ref(), param)?);
                }
                format!("{}({})", function_name(function), rendered.join(", "))
            } else {
                self.expr(task)?
            }
        } else {
            self.expr(task)?
        };
        let mut captured = Vec::new();
        self.collect_task_handle_captures(task, &mut captured);
        if captured.is_empty() {
            return Ok(format!("sv_task_rt::sv_task_spawn(move || {{ {raw} }})"));
        }
        let declarations = captured
            .iter()
            .map(|(local, original)| format!("let {local} = {original}.clone();"))
            .collect::<Vec<_>>()
            .join(" ");
        Ok(format!(
            "{{ {declarations} sv_task_rt::sv_task_spawn(move || {{ {raw} }}) }}"
        ))
    }

    /// Collects `(fresh_local_name, original_variable)` for every reference-counted
    /// variable (`String`, `Tensor`, `Task`, `Response`, `Request`) referenced by a
    /// spawned expression. The expression itself is not rewritten: each fresh
    /// local is declared in the enclosing block with the same identifier the
    /// emitter already produced for the variable, so the `move ||` closure
    /// captures the shadow clone while the original binding stays valid.
    fn collect_task_handle_captures(&self, expression: &Expr, out: &mut Vec<(String, String)>) {
        match &expression.kind {
            ExprKind::Name(_) => {
                let reference_counted = matches!(
                    expression.ty,
                    Some(Type::String)
                        | Some(Type::Tensor { .. })
                        | Some(Type::Task { .. })
                        | Some(Type::Response)
                        | Some(Type::Request)
                );
                if reference_counted {
                    if let Some(binding) = expression.binding {
                        let local = ident(binding);
                        if !out.iter().any(|(existing, _)| existing == &local) {
                            out.push((local.clone(), local));
                        }
                    }
                }
            }
            ExprKind::Unary { value, .. }
            | ExprKind::Ref { value, .. }
            | ExprKind::Deref { value }
            | ExprKind::Transpose { value } => self.collect_task_handle_captures(value, out),
            ExprKind::Arg { value, .. } => self.collect_task_handle_captures(value, out),
            ExprKind::Member { object, .. } => self.collect_task_handle_captures(object, out),
            ExprKind::Binary { left, right, .. } => {
                self.collect_task_handle_captures(left, out);
                self.collect_task_handle_captures(right, out);
            }
            ExprKind::TensorLiteral(items) => {
                for item in items {
                    self.collect_task_handle_captures(item, out);
                }
            }
            ExprKind::FString(parts) => {
                for part in parts {
                    if let FStringPart::Value(value) = part {
                        self.collect_task_handle_captures(value, out);
                    }
                }
            }
            ExprKind::Call { args, .. } => {
                for arg in args {
                    self.collect_task_handle_captures(arg, out);
                }
            }
            ExprKind::MethodCall { object, args, .. } => {
                self.collect_task_handle_captures(object, out);
                for arg in args {
                    self.collect_task_handle_captures(arg, out);
                }
            }
            ExprKind::Int(_) | ExprKind::Float(_) | ExprKind::Bool(_) | ExprKind::String(_) => {}
        }
    }
    fn fresh_temp(&self) -> String {
        let index = self.temp_counter.get();
        self.temp_counter.set(index + 1);
        format!("sv_tmp_{index}")
    }

    /// Renders `server.*`, `Response(...)`, and other `sylva.http` builtin
    /// calls to Rust runtime expressions. Returns `Ok(None)` when `expression`
    /// is not an HTTP builtin call (including references to imported types as
    /// plain identifiers, which have no runtime representation).
    fn http_builtin_expr(&self, expression: &Expr) -> Result<Option<String>, String> {
        if !self.checked.uses_http {
            return Ok(None);
        }
        match &expression.kind {
            ExprKind::Call { name, args } if name == "Response" => {
                Ok(Some(self.response_constructor_expr(args)?))
            }
            ExprKind::MethodCall { object, name, args } => {
                let http = &self.checked;
                let is_module_alias = |expr: &Expr| -> bool {
                    matches!(&expr.kind, ExprKind::Name(alias) if http.module_aliases.contains(alias) && expr.binding.is_none())
                };
                if is_module_alias(object) && name == "Response" {
                    return Ok(Some(self.response_constructor_expr(args)?));
                }
                if matches!(&object.kind, ExprKind::Member { object: inner, name: member } if member == "server" && is_module_alias(inner))
                {
                    return Ok(Some(self.server_method_expr(name, args)?));
                }
                if let Some(receiver) = self.http_value_receiver(object)? {
                    return match (receiver, name.as_str()) {
                        (HttpReceiver::Server, method) => {
                            Ok(Some(self.server_method_expr(method, args)?))
                        }
                        (HttpReceiver::Response, method) => {
                            Ok(Some(self.response_method_expr(object, method, args)?))
                        }
                        (HttpReceiver::Request, method) => {
                            Ok(Some(self.request_method_expr(object, method, args)?))
                        }
                    };
                }
                Ok(None)
            }
            ExprKind::Member { object, name } => {
                let http = &self.checked;
                let is_module_alias = |expr: &Expr| -> bool {
                    matches!(&expr.kind, ExprKind::Name(alias) if http.module_aliases.contains(alias) && expr.binding.is_none())
                };
                if name == "server" && is_module_alias(object) {
                    return Ok(Some("sv_http_rt::SvServer".into()));
                }
                if let Some((receiver, receiver_expr)) = self.http_value_receiver_owned(object)? {
                    let access = match (receiver, name.as_str()) {
                        (
                            HttpReceiver::Request,
                            field @ ("method" | "path" | "query" | "version" | "target" | "peer"
                            | "body" | "body_hex"),
                        ) => {
                            format!("({receiver_expr}).sv_{field}()")
                        }
                        (HttpReceiver::Request, "body_len") => {
                            format!("({receiver_expr}).sv_body_len()")
                        }
                        (HttpReceiver::Response, field @ ("status" | "body" | "body_hex")) => {
                            format!("({receiver_expr}).sv_{field}()")
                        }
                        (HttpReceiver::Response, "body_len") => {
                            format!("({receiver_expr}).sv_body_len()")
                        }
                        (HttpReceiver::Server, "routes") => {
                            "sv_http_rt::server_routes()".to_string()
                        }
                        (HttpReceiver::Server, field @ ("keepalive" | "shutdown")) => {
                            format!("sv_http_rt::server_{field}()")
                        }
                        (HttpReceiver::Server, field @ ("max_body" | "timeout_ms")) => {
                            format!("sv_http_rt::server_{field}()")
                        }
                        _ => return Ok(None),
                    };
                    return Ok(Some(access));
                }
                Ok(None)
            }
            _ => Ok(None),
        }
    }

    fn http_value_receiver(&self, expression: &Expr) -> Result<Option<HttpReceiver>, String> {
        Ok(self
            .http_value_receiver_owned(expression)?
            .map(|(receiver, _)| receiver))
    }

    /// Returns the receiver kind and a Rust expression for it, for expressions
    /// whose static type is `Server`, `Response` or `Request`.
    fn http_value_receiver_owned(
        &self,
        expression: &Expr,
    ) -> Result<Option<(HttpReceiver, String)>, String> {
        let kind = match expression.ty.as_ref() {
            Some(Type::Server) => HttpReceiver::Server,
            Some(Type::Response) => HttpReceiver::Response,
            Some(Type::Request) => HttpReceiver::Request,
            _ => return Ok(None),
        };
        // A `Name` with neither type nor binding is a module alias namespace.
        if matches!(expression.kind, ExprKind::Name(_))
            && expression.binding.is_none()
            && !matches!(expression.ty, Some(Type::Server))
        {
            return Ok(None);
        }
        let text = if let Some(call) = self.http_builtin_expr(expression)? {
            call
        } else {
            self.expr_for_http_receiver(expression)?
        };
        Ok(Some((kind, text)))
    }

    fn expr_for_http_receiver(&self, expression: &Expr) -> Result<String, String> {
        match &expression.kind {
            ExprKind::Name(_) => {
                // A variable receiver must stay a place expression:
                // `set_header` mutates it in place, `with_header` borrows it.
                // Never clone here (the `server` singleton has no binding and
                // falls through to the generic path).
                if let Some(binding) = expression.binding {
                    let _ = self.binding(binding)?;
                    Ok(ident(binding))
                } else {
                    self.expr(expression)
                }
            }
            ExprKind::Deref { value } => {
                // `&mut Response` / `&mut Server` receiver.
                let Some(ref_id) = value.binding else {
                    return Err("内部错误：HTTP 引用接收者缺少绑定".into());
                };
                let info = self.binding(ref_id)?;
                if matches!(info.ty, Type::Ref { .. }) {
                    Ok(format!("(*{})", ident(ref_id)))
                } else {
                    self.expr(expression)
                }
            }
            _ => self.expr(expression),
        }
    }

    fn response_constructor_expr(&self, args: &[Expr]) -> Result<String, String> {
        let mut status: Option<&Expr> = None;
        let mut body: Option<&Expr> = None;
        let mut body_hex: Option<&Expr> = None;
        let mut next_positional = 0usize;
        for arg in args {
            if let ExprKind::Arg {
                name: Some(keyword),
                value,
            } = &arg.kind
            {
                match keyword.as_str() {
                    "status" => status = Some(value),
                    "body" => body = Some(value),
                    "body_hex" => body_hex = Some(value),
                    other => {
                        return Err(format!(
                            "内部错误：Response 参数 `{other}` 未在语义阶段拒绝"
                        ));
                    }
                }
                continue;
            }
            match next_positional {
                0 => status = Some(arg),
                1 => body = Some(arg),
                2 => body_hex = Some(arg),
                _ => return Err("内部错误：Response 位置参数过多".into()),
            }
            next_positional += 1;
        }
        let status = status.ok_or_else(|| "内部错误：Response 缺少 status".to_string())?;
        let status_text = self.expr(status)?;
        let status_text = self.coerce(status_text, status.ty.as_ref(), &Type::I64)?;
        if let Some(hex) = body_hex {
            let hex_text = self.expr(hex)?;
            Ok(format!(
                "sv_http_rt::SvResponse::sv_from_hex({status_text}, &({hex_text}))"
            ))
        } else if let Some(body) = body {
            let body_text = self.expr(body)?;
            Ok(format!(
                "sv_http_rt::SvResponse::sv_new({status_text}, {body_text})"
            ))
        } else {
            Err("内部错误：Response 缺少 body 或 body_hex".into())
        }
    }

    fn response_method_expr(
        &self,
        object: &Expr,
        method: &str,
        args: &[Expr],
    ) -> Result<String, String> {
        let Some((_, receiver)) = self.http_value_receiver_owned(object)? else {
            return Err("内部错误：Response 方法接收者无效".into());
        };
        match method {
            "header" => {
                let name = self.expr(&args[0])?;
                Ok(format!("({receiver}).sv_header(&({name}))"))
            }
            "set_header" => {
                let name = self.expr(&args[0])?;
                let value = self.expr(&args[1])?;
                Ok(format!(
                    "{{ ({receiver}).sv_set_header({name}, {value}); }}"
                ))
            }
            "with_header" => {
                let name = self.expr(&args[0])?;
                let value = self.expr(&args[1])?;
                Ok(format!("({receiver}).sv_with_header({name}, {value})"))
            }
            other => Err(format!("内部错误：未知 Response 方法 `{other}`")),
        }
    }

    fn request_method_expr(
        &self,
        object: &Expr,
        method: &str,
        args: &[Expr],
    ) -> Result<String, String> {
        let Some((_, receiver)) = self.http_value_receiver_owned(object)? else {
            return Err("内部错误：Request 方法接收者无效".into());
        };
        let name = self.expr(&args[0])?;
        match method {
            "header" | "get_header" => Ok(format!("({receiver}).sv_header(&({name}))")),
            other => Err(format!("内部错误：未知 Request 方法 `{other}`")),
        }
    }

    fn server_method_expr(&self, method: &str, args: &[Expr]) -> Result<String, String> {
        match method {
            "route" => {
                let http_method = self.expr(&args[0])?;
                let path = self.expr(&args[1])?;
                let ExprKind::Name(handler) = &args[2].kind else {
                    return Err("内部错误：route 处理器不是函数名".into());
                };
                let handler_ident = function_name(handler);
                Ok(format!(
                    "{{ let __sv_route_result = sv_http_rt::sv_http_add_route(&({http_method}), &({path}), alloc::boxed::Box::new(|__sv_route_req: sv_http_rt::SvRequest| -> sv_http_rt::SvResponse {{ {handler_ident}(__sv_route_req) }})); if let Err(__sv_route_message) = __sv_route_result {{ sv_task_rt::sv_task_raise(format!(\"Sylva http runtime error: {{}}\", __sv_route_message)); }} }}"
                ))
            }
            "listen" => {
                let address = self.expr(&args[0])?;
                Ok(format!(
                    "{{ let __sv_server = sv_http_rt::SvServer; if let Err(__sv_listen_message) = sv_http_rt::sv_server_listen(&__sv_server, &({address})) {{ sv_fail(&format!(\"Sylva http runtime error: {{}}\", __sv_listen_message)); }} }}"
                ))
            }
            "shutdown" => Ok("sv_http_rt::sv_server_shutdown()".to_string()),
            "reset" => Ok("sv_http_rt::sv_server_reset()".to_string()),
            "debug_exchange" => {
                let raw = self.expr(&args[0])?;
                Ok(format!(
                    "{{ let __sv_server = sv_http_rt::SvServer; sv_http_rt::sv_server_debug_exchange(&__sv_server, &({raw})) }}"
                ))
            }
            other => Err(format!("内部错误：未知 Server 方法 `{other}`")),
        }
    }

    fn print_expr(&self, args: &[Expr]) -> Result<String, String> {
        if let [Expr {
            kind: ExprKind::FString(parts),
            ..
        }] = args
        {
            let formatted = self.format_expr(parts)?;
            return Ok(format!("sv_println(&{formatted})"));
        }
        if args.is_empty() {
            return Ok("sv_println(\"\")".into());
        }
        let format = (0..args.len()).map(|_| "{}").collect::<Vec<_>>().join(" ");
        let mut bindings = Vec::new();
        let mut names = Vec::new();
        for (index, arg) in args.iter().enumerate() {
            let name = self.fresh_temp();
            // Each argument is bound in source order before the single
            // `format!` call runs, so side effects (prints, `await`, user
            // calls) happen strictly left to right. A tensor variable is only
            // shown by reference when no later argument can call a user
            // function that might mutate it through a `&mut` reference;
            // otherwise an owned snapshot is bound first.
            let later_may_call = args[index + 1..].iter().any(expr_may_call_user_function);
            let expression = self.display_expr(arg, !later_may_call)?;
            names.push(name.clone());
            bindings.push((name, expression));
        }
        let tail = format!(
            "sv_println(&format!({}, {}));",
            rust_string(&format),
            names.join(", ")
        );
        Ok(block_expression(&bindings, tail))
    }

    fn format_expr(&self, parts: &[FStringPart]) -> Result<String, String> {
        let mut format = String::new();
        let mut bindings = Vec::new();
        let mut names = Vec::new();
        for (part_index, part) in parts.iter().enumerate() {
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
                    let name = self.fresh_temp();
                    // Every interpolation is evaluated into its own binding in
                    // source order before `format!` runs. Letting `format!`
                    // evaluate the expression lazily reordered side effects
                    // (prints, user calls and especially `await`) relative to
                    // the other interpolations and broke left-to-right
                    // evaluation. Tensors are borrowed only when no later
                    // interpolation can mutate them through a user call.
                    let later_may_call = parts[part_index + 1..].iter().any(|later| match later {
                        FStringPart::Value(value) => expr_may_call_user_function(value),
                        FStringPart::Text(_) => false,
                    });
                    let expression = self.display_expr(value, !later_may_call)?;
                    names.push(name.clone());
                    bindings.push((name, expression));
                }
            }
        }
        let tail = format!("format!({}{})", rust_string(&format), format_args(names));
        Ok(block_expression(&bindings, tail))
    }

    fn coerce(
        &self,
        expression: String,
        source: Option<&Type>,
        target: &Type,
    ) -> Result<String, String> {
        let Some(source) = source else {
            return Ok(expression);
        };
        if source == target {
            return Ok(expression);
        }
        if let (
            Type::Tensor {
                dtype: source_dtype,
                ..
            },
            Type::Tensor {
                dtype: target_dtype,
                ..
            },
        ) = (source, target)
        {
            if source_dtype == target_dtype {
                return Ok(expression);
            }
        }
        if source.is_numeric() && target.is_numeric() {
            return Ok(format!("({expression} as {})", rust_type(target)));
        }
        Err(format!("内部错误：无法从 {source} 转换到 {target}"))
    }
}

fn block_expression(bindings: &[(String, String)], tail: String) -> String {
    if bindings.is_empty() {
        return tail;
    }
    let mut out = String::from("{ ");
    for (name, expression) in bindings {
        out.push_str(&format!("let {name} = {expression}; "));
    }
    out.push_str(&tail);
    out.push_str(" }");
    out
}

/// Conservative "might have observable side effects or mutate borrowed data"
/// test used when ordering print/f-string argument evaluation. User function
/// calls and await/spawn/raise/sleep builtins may run arbitrary code; `print`
/// itself is handled as a nested formatting expression, and pure tensor
/// constructors/math do not touch variables captured by reference.
fn expr_may_call_user_function(expression: &Expr) -> bool {
    match &expression.kind {
        ExprKind::Call { name, args } => {
            let pure_builtin =
                name == "print" || (is_tensor_builtin(name) && !matches!(name.as_str(), "randn"));
            !pure_builtin || args.iter().any(expr_may_call_user_function)
        }
        ExprKind::Unary { value, .. }
        | ExprKind::Ref { value, .. }
        | ExprKind::Deref { value }
        | ExprKind::Transpose { value }
        | ExprKind::Arg { value, .. } => expr_may_call_user_function(value),
        ExprKind::Member { object, .. } => expr_may_call_user_function(object),
        ExprKind::MethodCall { object, args, .. } => {
            expr_may_call_user_function(object) || args.iter().any(expr_may_call_user_function)
        }
        ExprKind::Binary { left, right, .. } => {
            expr_may_call_user_function(left) || expr_may_call_user_function(right)
        }
        ExprKind::TensorLiteral(items) => items.iter().any(expr_may_call_user_function),
        ExprKind::FString(parts) => parts.iter().any(|part| match part {
            FStringPart::Text(_) => false,
            FStringPart::Value(value) => expr_may_call_user_function(value),
        }),
        ExprKind::Int(_)
        | ExprKind::Float(_)
        | ExprKind::Bool(_)
        | ExprKind::String(_)
        | ExprKind::Name(_) => false,
    }
}
fn format_args(values: Vec<String>) -> String {
    if values.is_empty() {
        String::new()
    } else {
        format!(", {}", values.join(", "))
    }
}

fn integer_literal_expr(expression: &Expr) -> Result<String, String> {
    let value = match signed_integer_literal(expression) {
        Some(result) => result?,
        None => return Err("内部错误：不是整数常量".into()),
    };
    let ty = expression
        .ty
        .as_ref()
        .ok_or_else(|| "内部错误：整数常量缺少类型".to_string())?;
    match ty {
        Type::I32 if value == i32::MIN as i128 => Ok("i32::MIN".into()),
        Type::I64 if value == i64::MIN as i128 => Ok("i64::MIN".into()),
        Type::I32 => Ok(format!("({value}i32)")),
        Type::I64 => Ok(format!("({value}i64)")),
        Type::U32 => Ok(format!("({value}u32)")),
        Type::U64 => Ok(format!("({value}u64)")),
        Type::F32 | Type::F64 => Ok(format!("(({value}i128) as {})", rust_type(ty))),
        _ => Err(format!("内部错误：整数常量类型为 {ty}")),
    }
}

fn float_literal_expr(expression: &Expr) -> Result<String, String> {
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
        Type::F32 => Ok(format!("({text}f32)")),
        Type::F64 => Ok(format!("({text}f64)")),
        _ => Err(format!("内部错误：浮点常量类型为 {ty}")),
    }
}

fn rust_type(ty: &Type) -> String {
    match ty {
        Type::I32 => "i32".into(),
        Type::I64 => "i64".into(),
        Type::U32 => "u32".into(),
        Type::U64 => "u64".into(),
        Type::F32 => "f32".into(),
        Type::F64 => "f64".into(),
        Type::Bool => "bool".into(),
        Type::String => "String".into(),
        Type::Void => "()".into(),
        Type::Tensor { .. } => "SvTensor".into(),
        Type::Task { inner } => format!("sv_task_rt::SvTask<{}>", rust_type(inner)),
        Type::Request => "sv_http_rt::SvRequest".into(),
        Type::Response => "sv_http_rt::SvResponse".into(),
        Type::Server => "sv_http_rt::SvServer".into(),
        Type::Ref { mutable, inner } => {
            if *mutable {
                format!("&mut {}", rust_type(inner))
            } else {
                format!("&{}", rust_type(inner))
            }
        }
        Type::Handler | Type::Never => {
            unreachable!("internal types cannot be named in generated bindings")
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum HttpReceiver {
    Request,
    Response,
    Server,
}

fn tensor_dtype_suffix(dtype: &TensorDtype) -> &'static str {
    match dtype {
        TensorDtype::F32 => "f32",
        TensorDtype::F64 => "f64",
    }
}

fn scalar_type_for_dtype(dtype: &TensorDtype) -> Type {
    match dtype {
        TensorDtype::F32 => Type::F32,
        TensorDtype::F64 => Type::F64,
    }
}

fn tensor_shape_pattern(shape: &TensorShape) -> Option<String> {
    let TensorShape::Known(dims) = shape else {
        return None;
    };
    let pattern = dims
        .iter()
        .map(|dim| match dim {
            DimSpec::Static(value) => format!("{value}usize"),
            DimSpec::Symbol(_) | DimSpec::Dynamic => "usize::MAX".to_string(),
        })
        .collect::<Vec<_>>()
        .join(", ");
    Some(format!("[{pattern}]"))
}

fn ident(binding: usize) -> String {
    format!("sv_v_{binding}")
}

fn function_name(name: &str) -> String {
    format!(
        "sylva_fn_{}",
        name.as_bytes()
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect::<String>()
    )
}

fn rust_string(value: &str) -> String {
    format!("{value:?}")
}

fn line(out: &mut String, depth: usize, text: &str) {
    out.push_str(&"    ".repeat(depth));
    out.push_str(text);
    out.push('\n');
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{parser, semantic};

    fn checked(source: &str) -> CheckedProgram {
        let program = parser::parse(source).expect("test source should parse");
        semantic::check(program).expect("test source should pass semantic checks")
    }

    #[test]
    fn emits_tensor_runtime_only_when_needed_and_does_not_clone_for_print() {
        let scalar = generate_rust(&checked("let value = 1\nprint(value)\n"))
            .expect("scalar program should generate");
        assert!(!scalar.contains("struct SvTensor"));
        assert!(!scalar.contains("sv_tensor_add_f32"));

        let tensor = generate_rust(&checked(
            "let values: Tensor[f32, (2)] = [1, 2]\nprint(values)\n",
        ))
        .expect("tensor program should generate");
        assert!(tensor.contains("struct SvTensor"));
        assert!(tensor.contains("sv_tensor_from_data_f32"));
        assert!(tensor.contains("let sv_tmp_0 = &sv_v_0;"));
    }
}
