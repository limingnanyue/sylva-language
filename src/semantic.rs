use crate::ast::{Expr, ExprKind, FStringPart, Function, Program, Span, Stmt, Type};
use std::collections::HashMap;

pub struct CheckedProgram {
    pub program: Program,
    pub function_types: HashMap<String, (Vec<Type>, Type)>,
}

pub fn check(mut program: Program) -> Result<CheckedProgram, String> {
    let mut checker = Checker {
        functions: HashMap::new(),
        scopes: vec![HashMap::new()],
        loops: 0,
        current_return: None,
    };
    for function in &program.functions {
        if function.name == "print" {
            return Err(error(function.span, "`print` ?????,??????"));
        }
        if checker.functions.contains_key(&function.name) {
            return Err(error(
                function.span,
                format!("?? `{}` ????", function.name),
            ));
        }
        let params: Vec<Type> = function
            .params
            .iter()
            .map(|p| p.ty.clone().unwrap_or(Type::I64))
            .collect();
        let ret = function.return_type.clone().unwrap_or(Type::I64);
        checker
            .functions
            .insert(function.name.clone(), (params, ret));
    }

    for function in &mut program.functions {
        checker.check_function(function)?;
    }
    checker.current_return = None;
    checker.check_statements(&mut program.statements)?;
    Ok(CheckedProgram {
        program,
        function_types: checker.functions,
    })
}

struct Checker {
    functions: HashMap<String, (Vec<Type>, Type)>,
    scopes: Vec<HashMap<String, Type>>,
    loops: usize,
    current_return: Option<Type>,
}

impl Checker {
    fn check_function(&mut self, function: &mut Function) -> Result<(), String> {
        self.scopes.clear();
        self.scopes.push(HashMap::new());
        for (index, param) in function.params.iter().enumerate() {
            let ty = param.ty.clone().unwrap_or(Type::I64);
            if self.scopes[0].insert(param.name.clone(), ty).is_some() {
                return Err(error(param.span, format!("?? `{}` ????", param.name)));
            }
            let _ = index;
        }
        let return_type = self.functions[&function.name].1.clone();
        self.current_return = Some(return_type);
        self.loops = 0;
        self.check_statements(&mut function.body)?;
        self.current_return = None;
        Ok(())
    }

    fn check_statements(&mut self, statements: &mut [Stmt]) -> Result<(), String> {
        for statement in statements {
            self.check_statement(statement)?;
        }
        Ok(())
    }

    fn check_statement(&mut self, statement: &mut Stmt) -> Result<(), String> {
        match statement {
            Stmt::Let {
                name,
                ty,
                value,
                span,
            } => {
                let value_type = self.check_expr(value)?;
                let declared = ty.clone().unwrap_or(value_type.clone());
                if !compatible(&declared, &value_type) {
                    return Err(error(
                        *span,
                        format!(
                            "?? `{name}` ??? {},????? {}",
                            show(&declared),
                            show(&value_type)
                        ),
                    ));
                }
                if declared == Type::Void {
                    return Err(error(*span, "?????? void ??"));
                }
                if self.scopes.last().unwrap().contains_key(name) {
                    return Err(error(*span, format!("?? `{name}` ??????????")));
                }
                self.scopes
                    .last_mut()
                    .unwrap()
                    .insert(name.clone(), declared);
            }
            Stmt::Assign {
                name,
                op,
                value,
                span,
            } => {
                let actual = self.check_expr(value)?;
                let target = self
                    .lookup(name)
                    .ok_or_else(|| error(*span, format!("?? `{name}` ????")))?;
                if op != "=" && !matches!(op.as_str(), "+=" | "-=" | "*=" | "/=" | "%=" | "//=") {
                    return Err(error(*span, format!("???????? `{op}`")));
                }
                if matches!(op.as_str(), "+=" | "-=" | "*=" | "/=" | "%=" | "//=")
                    && (!is_numeric(&target) || !is_numeric(&actual))
                {
                    return Err(error(*span, "???????????"));
                }
                if !compatible(&target, &actual) {
                    return Err(error(
                        *span,
                        format!(
                            "??? {} ????? {} ??? `{name}`",
                            show(&actual),
                            show(&target)
                        ),
                    ));
                }
            }
            Stmt::Expr(expr) => {
                self.check_expr(expr)?;
            }
            Stmt::Return(value, span) => {
                let expected = self
                    .current_return
                    .clone()
                    .ok_or_else(|| error(*span, "return ????????"))?;
                let actual = if let Some(value) = value {
                    self.check_expr(value)?
                } else {
                    Type::Void
                };
                if !compatible(&expected, &actual) {
                    return Err(error(
                        *span,
                        format!(
                            "??????? {},? return ?? {}",
                            show(&expected),
                            show(&actual)
                        ),
                    ));
                }
            }
            Stmt::If {
                branches,
                otherwise,
                ..
            } => {
                for (condition, body) in branches {
                    let ty = self.check_expr(condition)?;
                    if ty != Type::Bool {
                        return Err(error(condition.span, "if ????? bool"));
                    }
                    self.with_scope(body)?;
                }
                if let Some(body) = otherwise {
                    self.with_scope(body)?;
                }
            }
            Stmt::While {
                condition, body, ..
            } => {
                let ty = self.check_expr(condition)?;
                if ty != Type::Bool {
                    return Err(error(condition.span, "while ????? bool"));
                }
                self.loops += 1;
                let result = self.with_scope(body);
                self.loops -= 1;
                result?;
            }
            Stmt::ForRange {
                name,
                start,
                end,
                body,
                span,
            } => {
                let start_type = self.check_expr(start)?;
                let end_type = self.check_expr(end)?;
                if start_type != Type::I64 || end_type != Type::I64 {
                    return Err(error(*span, "range ?????????"));
                }
                self.loops += 1;
                self.scopes.push(HashMap::from([(name.clone(), Type::I64)]));
                let result = self.check_statements(body);
                self.scopes.pop();
                self.loops -= 1;
                result?;
            }
            Stmt::Break(span) | Stmt::Continue(span) => {
                if self.loops == 0 {
                    return Err(error(*span, "break ? continue ????????"));
                }
            }
        }
        Ok(())
    }

    fn with_scope(&mut self, statements: &mut [Stmt]) -> Result<(), String> {
        self.scopes.push(HashMap::new());
        let result = self.check_statements(statements);
        self.scopes.pop();
        result
    }

    fn check_expr(&mut self, expression: &mut Expr) -> Result<Type, String> {
        let ty = match &mut expression.kind {
            ExprKind::Int(_) => Type::I64,
            ExprKind::Float(_) => Type::F64,
            ExprKind::Bool(_) => Type::Bool,
            ExprKind::String(_) => Type::String,
            ExprKind::FString(parts) => {
                for part in parts {
                    if let FStringPart::Value(value) = part {
                        let value_type = self.check_expr(value)?;
                        if value_type == Type::Void {
                            return Err(error(value.span, "f-string ???? void ???"));
                        }
                    }
                }
                Type::String
            }
            ExprKind::Name(name) => self
                .lookup(name)
                .ok_or_else(|| error(expression.span, format!("?? `{name}` ????")))?,
            ExprKind::Unary { op, value } => {
                let value_type = self.check_expr(value)?;
                match op.as_str() {
                    "not" if value_type == Type::Bool => Type::Bool,
                    "+" | "-" if is_numeric(&value_type) => value_type,
                    "not" => return Err(error(expression.span, "not ???? bool")),
                    _ => return Err(error(expression.span, "?? + ? - ??????")),
                }
            }
            ExprKind::Binary { left, op, right } => {
                let left_type = self.check_expr(left)?;
                let right_type = self.check_expr(right)?;
                match op.as_str() {
                    "and" | "or" if left_type == Type::Bool && right_type == Type::Bool => {
                        Type::Bool
                    }
                    "and" | "or" => {
                        return Err(error(expression.span, format!("`{op}` ?????? bool")))
                    }
                    "==" | "!=" | "<" | "<=" | ">" | ">=" => {
                        if !(compatible(&left_type, &right_type)
                            || compatible(&right_type, &left_type))
                        {
                            return Err(error(
                                expression.span,
                                format!("???? {} ? {}", show(&left_type), show(&right_type)),
                            ));
                        }
                        Type::Bool
                    }
                    "@" => {
                        return Err(error(
                            expression.span,
                            "???? `@` ?? Tensor ?????",
                        ))
                    }
                    "+" | "-" | "*" | "/" | "//" | "%" => {
                        if !is_numeric(&left_type) || !is_numeric(&right_type) {
                            return Err(error(
                                expression.span,
                                format!("??? `{op}` ?????"),
                            ));
                        }
                        if op == "/" || left_type == Type::F64 || right_type == Type::F64 {
                            Type::F64
                        } else {
                            Type::I64
                        }
                    }
                    _ => return Err(error(expression.span, format!("??????? `{op}`"))),
                }
            }
            ExprKind::Call { name, args } if name == "print" => {
                for arg in args {
                    let ty = self.check_expr(arg)?;
                    if ty == Type::Void {
                        return Err(error(arg.span, "print ????? void"));
                    }
                }
                Type::Void
            }
            ExprKind::Call { name, args } => {
                let Some((params, ret)) = self.functions.get(name).cloned() else {
                    return Err(error(expression.span, format!("?? `{name}` ????")));
                };
                if params.len() != args.len() {
                    return Err(error(
                        expression.span,
                        format!(
                            "?? `{name}` ?? {} ???,?? {} ?",
                            params.len(),
                            args.len()
                        ),
                    ));
                }
                for (index, (param, arg)) in params.iter().zip(args.iter_mut()).enumerate() {
                    let actual = self.check_expr(arg)?;
                    if !compatible(param, &actual) {
                        return Err(error(
                            arg.span,
                            format!(
                                "?? `{name}` ?? {} ????? {},?? {}",
                                index + 1,
                                show(param),
                                show(&actual)
                            ),
                        ));
                    }
                }
                ret
            }
        };
        expression.ty = Some(ty.clone());
        Ok(ty)
    }

    fn lookup(&self, name: &str) -> Option<Type> {
        self.scopes
            .iter()
            .rev()
            .find_map(|scope| scope.get(name).cloned())
    }
}

fn compatible(target: &Type, source: &Type) -> bool {
    target == source || (*target == Type::F64 && *source == Type::I64)
}
fn is_numeric(ty: &Type) -> bool {
    matches!(ty, Type::I64 | Type::F64)
}
fn show(ty: &Type) -> &'static str {
    match ty {
        Type::I64 => "i64",
        Type::F64 => "f64",
        Type::Bool => "bool",
        Type::String => "string",
        Type::Void => "void",
    }
}
fn error(span: Span, message: impl AsRef<str>) -> String {
    format!("{}:{}: {}", span.line, span.column, message.as_ref())
}
