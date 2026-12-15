use crate::ast::{
    AssignTarget, Expr, ExprKind, FStringPart, Function, Program, Span, Stmt, Type, VarId,
};
use crate::literal::{
    float_literal_text, integer_bounds, is_float_literal, is_integer_literal, is_numeric_literal,
    signed_integer_literal, validate_float_text,
};
use std::collections::HashMap;

#[derive(Clone, Debug)]
pub struct BindingInfo {
    pub name: String,
    pub ty: Type,
}

pub struct CheckedProgram {
    pub program: Program,
    pub function_types: HashMap<String, (Vec<Type>, Type)>,
    pub bindings: HashMap<VarId, BindingInfo>,
}

#[derive(Clone)]
struct Binding {
    id: VarId,
    ty: Type,
}

pub fn check(mut program: Program) -> Result<CheckedProgram, String> {
    let mut checker = Checker {
        functions: HashMap::new(),
        scopes: vec![HashMap::new()],
        bindings: HashMap::new(),
        next_binding: 0,
        loops: 0,
        current_return: None,
    };
    for function in &program.functions {
        if function.name == "print" {
            return Err(error(function.span, "`print` 是内置函数，不能重新定义"));
        }
        if checker.functions.contains_key(&function.name) {
            return Err(error(
                function.span,
                format!("函数 `{}` 重复定义", function.name),
            ));
        }
        let mut params = Vec::new();
        for param in &function.params {
            let ty = param.ty.clone().unwrap_or(Type::I64);
            if ty == Type::Void {
                return Err(error(param.span, "函数参数不能使用 void 类型"));
            }
            params.push(ty);
        }
        let ret = function.return_type.clone().unwrap_or(Type::I64);
        if ret.contains_reference() {
            return Err(error(function.span, "v0.1 不允许函数返回引用"));
        }
        checker
            .functions
            .insert(function.name.clone(), (params, ret));
    }

    for function in &mut program.functions {
        checker.check_function(function)?;
    }
    checker.scopes.clear();
    checker.scopes.push(HashMap::new());
    checker.current_return = None;
    checker.loops = 0;
    checker.check_statements(&mut program.statements)?;
    Ok(CheckedProgram {
        program,
        function_types: checker.functions,
        bindings: checker.bindings,
    })
}

struct Checker {
    functions: HashMap<String, (Vec<Type>, Type)>,
    scopes: Vec<HashMap<String, Binding>>,
    bindings: HashMap<VarId, BindingInfo>,
    next_binding: VarId,
    loops: usize,
    current_return: Option<Type>,
}

impl Checker {
    fn check_function(&mut self, function: &mut Function) -> Result<(), String> {
        self.scopes.clear();
        self.scopes.push(HashMap::new());
        for param in &mut function.params {
            if self.scopes[0].contains_key(&param.name) {
                return Err(error(param.span, format!("参数 `{}` 重复定义", param.name)));
            }
            let ty = param.ty.clone().unwrap_or(Type::I64);
            let binding = self.declare(&param.name, ty);
            param.binding = binding;
        }
        let return_type = self.functions[&function.name].1.clone();
        self.current_return = Some(return_type.clone());
        self.loops = 0;
        self.check_statements(&mut function.body)?;
        if return_type != Type::Void && !statements_always_return(&function.body) {
            return Err(error(
                function.span,
                format!(
                    "函数 `{}` 返回类型为 {}，但存在没有返回值的路径；无返回值函数请标注 `-> void`",
                    function.name, return_type
                ),
            ));
        }
        self.current_return = None;
        Ok(())
    }

    fn declare(&mut self, name: &str, ty: Type) -> VarId {
        let id = self.next_binding;
        self.next_binding += 1;
        self.bindings.insert(
            id,
            BindingInfo {
                name: name.to_string(),
                ty: ty.clone(),
            },
        );
        self.scopes
            .last_mut()
            .unwrap()
            .insert(name.to_string(), Binding { id, ty });
        id
    }

    fn lookup(&self, name: &str) -> Option<Binding> {
        self.scopes
            .iter()
            .rev()
            .find_map(|scope| scope.get(name).cloned())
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
                binding,
            } => {
                if self.scopes.last().unwrap().contains_key(name) {
                    return Err(error(*span, format!("变量 `{name}` 在当前代码块重复定义")));
                }
                if *ty == Some(Type::Void) {
                    return Err(error(*span, "变量不能使用 void 类型"));
                }
                let declared = if let Some(annotation) = ty.clone() {
                    if annotation.is_reference() && !matches!(value.kind, ExprKind::Ref { .. }) {
                        return Err(error(
                            *span,
                            "v0.1 中引用变量只能通过 `&变量` 或 `&mut 变量` 初始化，不能复制已有引用",
                        ));
                    }
                    let actual =
                        self.check_expr(value, Some(&annotation), annotation.is_reference())?;
                    if !compatible(&annotation, &actual) {
                        return Err(error(
                            *span,
                            format!("变量 `{name}` 标注为 {}，但初始值是 {}", annotation, actual),
                        ));
                    }
                    annotation
                } else {
                    let allow_ref = matches!(value.kind, ExprKind::Ref { .. });
                    let actual = self.check_expr(value, None, allow_ref)?;
                    if actual == Type::Void {
                        return Err(error(*span, "变量不能使用 void 类型"));
                    }
                    actual
                };
                let id = self.declare(name, declared);
                *binding = id;
            }
            Stmt::Assign {
                target,
                op,
                value,
                span,
            } => {
                let target_type = match target {
                    AssignTarget::Name { name, binding } => {
                        let looked_up = self
                            .lookup(name)
                            .ok_or_else(|| error(*span, format!("变量 `{name}` 尚未定义")))?;
                        if looked_up.ty.is_reference() {
                            return Err(error(
                                *span,
                                format!(
                                    "v0.1 中引用变量 `{name}` 不能重新绑定；可通过 `*{name}` 修改目标值"
                                ),
                            ));
                        }
                        *binding = looked_up.id;
                        looked_up.ty
                    }
                    AssignTarget::Deref(inner) => {
                        if !matches!(inner.kind, ExprKind::Name(_)) {
                            return Err(error(*span, "解引用赋值只支持 `*引用变量 = 值`"));
                        }
                        let ref_type = self.check_expr(inner, None, true)?;
                        let Type::Ref { mutable, inner } = ref_type else {
                            return Err(error(*span, "只能解引用引用类型的变量"));
                        };
                        if !mutable {
                            return Err(error(
                                *span,
                                "不能通过共享引用 `&T` 修改目标；请使用 `&mut T`",
                            ));
                        }
                        *inner
                    }
                };
                if op != "=" && !matches!(op.as_str(), "+=" | "-=" | "*=" | "/=" | "%=" | "//=") {
                    return Err(error(*span, format!("不支持赋值运算符 `{op}`")));
                }
                let actual = self.check_expr(value, Some(&target_type), false)?;
                if op == "=" {
                    if !compatible(&target_type, &actual) {
                        return Err(error(
                            *span,
                            format!("不能把 {} 赋给类型为 {} 的变量", actual, target_type),
                        ));
                    }
                } else {
                    check_compound_operator(op, &target_type, &actual, *span)?;
                }
            }
            Stmt::Expr(expr) => {
                self.check_expr(expr, None, false)?;
            }
            Stmt::Return(value, span) => {
                let expected = self
                    .current_return
                    .clone()
                    .ok_or_else(|| error(*span, "return 只能出现在函数中"))?;
                if expected == Type::Void {
                    if value.is_some() {
                        return Err(error(*span, "void 函数不能返回值"));
                    }
                } else if let Some(value) = value {
                    let actual = self.check_expr(value, Some(&expected), false)?;
                    if !compatible(&expected, &actual) {
                        return Err(error(
                            *span,
                            format!("函数返回类型是 {}，但 return 返回 {}", expected, actual),
                        ));
                    }
                } else {
                    return Err(error(*span, format!("函数必须返回 {expected} 类型的值")));
                }
            }
            Stmt::If {
                branches,
                otherwise,
            } => {
                for (condition, body) in branches {
                    let ty = self.check_expr(condition, Some(&Type::Bool), false)?;
                    if ty != Type::Bool {
                        return Err(error(condition.span, "if 条件必须是 bool"));
                    }
                    self.with_scope(body)?;
                }
                if let Some(body) = otherwise {
                    self.with_scope(body)?;
                }
            }
            Stmt::While { condition, body } => {
                let ty = self.check_expr(condition, Some(&Type::Bool), false)?;
                if ty != Type::Bool {
                    return Err(error(condition.span, "while 条件必须是 bool"));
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
                step,
                body,
                span,
                binding,
            } => {
                let start_type = self.check_expr(start, None, false)?;
                let end_type = self.check_expr(end, None, false)?;
                if !compatible(&Type::I64, &start_type) || !compatible(&Type::I64, &end_type) {
                    return Err(error(
                        *span,
                        "range 的起止值必须是 i64 或可安全提升为 i64 的整数",
                    ));
                }
                if let Some(step_expr) = step {
                    let step_type = self.check_expr(step_expr, None, false)?;
                    if !compatible(&Type::I64, &step_type) {
                        return Err(error(
                            *span,
                            "range 的步长必须是 i64 或可安全提升为 i64 的整数",
                        ));
                    }
                    if matches!(signed_integer_literal(step_expr), Some(Ok(0))) {
                        return Err(error(*span, "range 的步长不能为 0"));
                    }
                }
                self.scopes.push(HashMap::new());
                let id = self.declare(name, Type::I64);
                *binding = id;
                self.loops += 1;
                let result = self.check_statements(body);
                self.loops -= 1;
                self.scopes.pop();
                result?;
            }
            Stmt::Break(span) | Stmt::Continue(span) => {
                if self.loops == 0 {
                    return Err(error(*span, "break 和 continue 只能出现在循环中"));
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

    fn check_expr(
        &mut self,
        expression: &mut Expr,
        expected: Option<&Type>,
        allow_ref: bool,
    ) -> Result<Type, String> {
        if is_integer_literal(expression) {
            return self.check_integer_literal(expression, expected);
        }
        if is_float_literal(expression) {
            return self.check_float_literal(expression, expected);
        }
        let ty = match &mut expression.kind {
            ExprKind::Int(_) | ExprKind::Float(_) => unreachable!(),
            ExprKind::Bool(_) => Type::Bool,
            ExprKind::String(_) => Type::String,
            ExprKind::FString(parts) => {
                for part in parts {
                    if let FStringPart::Value(value) = part {
                        let value_type = self.check_expr(value, None, false)?;
                        if value_type == Type::Void {
                            return Err(error(value.span, "f-string 不能插入 void 表达式"));
                        }
                        if value_type.is_reference() {
                            return Err(error(value.span, "f-string 不能插入引用；请先解引用"));
                        }
                    }
                }
                Type::String
            }
            ExprKind::Name(name) => {
                let binding = self
                    .lookup(name)
                    .ok_or_else(|| error(expression.span, format!("变量 `{name}` 尚未定义")))?;
                expression.binding = Some(binding.id);
                if binding.ty.is_reference() && !allow_ref {
                    return Err(error(
                        expression.span,
                        format!("引用变量 `{name}` 不能直接作为值使用；请解引用或传给引用参数"),
                    ));
                }
                binding.ty
            }
            ExprKind::Unary { op, value } => {
                let op_text = op.clone();
                let value_type = self.check_expr(value, None, false)?;
                match op_text.as_str() {
                    "not" if value_type == Type::Bool => Type::Bool,
                    "not" => return Err(error(expression.span, "not 只能用于 bool")),
                    "+" if value_type.is_numeric() => value_type,
                    "-" if value_type.is_numeric() => {
                        if value_type.is_unsigned_integer() {
                            return Err(error(
                                expression.span,
                                "无符号整数不能使用一元负号；请改用有符号类型",
                            ));
                        }
                        value_type
                    }
                    _ if op_text == "+" || op_text == "-" => {
                        return Err(error(expression.span, "一元 + 或 - 只能用于数值"))
                    }
                    _ => {
                        return Err(error(
                            expression.span,
                            format!("不支持的一元运算符 `{op_text}`"),
                        ))
                    }
                }
            }
            ExprKind::Binary { left, op, right } => {
                let op_text = op.clone();
                self.check_binary(left, &op_text, right, expected, expression.span)?
            }
            ExprKind::Ref { mutable, value } => {
                if !allow_ref {
                    return Err(error(
                        expression.span,
                        "引用表达式只能用于初始化引用变量或传给引用参数",
                    ));
                }
                if !matches!(value.kind, ExprKind::Name(_)) {
                    return Err(error(expression.span, "引用只能绑定到变量名"));
                }
                let mutable = *mutable;
                let operand_type = self.check_expr(value, None, true)?;
                if operand_type == Type::Void {
                    return Err(error(expression.span, "不能借用 void 表达式"));
                }
                if operand_type.is_reference() {
                    return Err(error(expression.span, "v0.1 不支持嵌套引用"));
                }
                let actual = Type::Ref {
                    mutable,
                    inner: Box::new(operand_type.clone()),
                };
                if let Some(Type::Ref {
                    mutable: expected_mutable,
                    inner: expected_inner,
                }) = expected
                {
                    if *expected_mutable && !mutable {
                        return Err(error(
                            expression.span,
                            "不能把共享引用 `&T` 当作可变引用 `&mut T` 使用",
                        ));
                    }
                    if **expected_inner != operand_type {
                        return Err(error(
                            expression.span,
                            format!(
                                "引用目标类型不匹配：需要 &{}，实际借用 {}",
                                expected_inner, operand_type
                            ),
                        ));
                    }
                    Type::Ref {
                        mutable: *expected_mutable,
                        inner: expected_inner.clone(),
                    }
                } else {
                    actual
                }
            }
            ExprKind::Deref { value } => {
                if !matches!(value.kind, ExprKind::Name(_)) {
                    return Err(error(expression.span, "解引用只能作用于引用变量"));
                }
                let value_type = self.check_expr(value, None, true)?;
                let Type::Ref { inner, .. } = value_type else {
                    return Err(error(expression.span, "只能解引用引用类型的变量"));
                };
                *inner
            }
            ExprKind::Call { name, args } => {
                if name == "print" {
                    for arg in args {
                        let arg_type = self.check_expr(arg, None, false)?;
                        if arg_type == Type::Void {
                            return Err(error(arg.span, "print 参数不能是 void"));
                        }
                        if arg_type.is_reference() {
                            return Err(error(
                                arg.span,
                                "print 不支持引用参数；请先解引用，或打印引用指向的值",
                            ));
                        }
                    }
                    Type::Void
                } else {
                    let Some((params, ret)) = self.functions.get(name).cloned() else {
                        return Err(error(expression.span, format!("函数 `{name}` 尚未定义")));
                    };
                    if params.len() != args.len() {
                        return Err(error(
                            expression.span,
                            format!(
                                "函数 `{name}` 需要 {} 个参数，收到 {} 个",
                                params.len(),
                                args.len()
                            ),
                        ));
                    }
                    for (index, (param, arg)) in params.iter().zip(args.iter_mut()).enumerate() {
                        if param.is_reference() {
                            self.check_ref_argument(arg, param, name, index)?;
                        } else {
                            let actual = self.check_expr(arg, Some(param), false)?;
                            if !compatible(param, &actual) {
                                return Err(error(
                                    arg.span,
                                    format!(
                                        "函数 `{name}` 的第 {} 个参数需要 {}，收到 {}",
                                        index + 1,
                                        param,
                                        actual
                                    ),
                                ));
                            }
                        }
                    }
                    ret
                }
            }
        };
        expression.ty = Some(ty.clone());
        Ok(ty)
    }

    fn check_integer_literal(
        &mut self,
        expression: &mut Expr,
        expected: Option<&Type>,
    ) -> Result<Type, String> {
        let value = match signed_integer_literal(expression) {
            Some(result) => result?,
            None => return Err(error(expression.span, "内部错误：不是整数常量")),
        };
        let target = match expected {
            Some(ty) if ty.is_integer() || ty.is_float() => ty.clone(),
            _ => Type::I64,
        };
        if let Some((low, high)) = integer_bounds(&target) {
            if value < low || value > high {
                let hint = if expected.is_none() && value > i64::MAX as i128 {
                    "；如需无符号值，请添加 `u64` 类型标注"
                } else {
                    ""
                };
                return Err(error(
                    expression.span,
                    format!("整数 {value} 超出 {target} 的可表示范围{hint}"),
                ));
            }
        }
        expression.ty = Some(target.clone());
        if let ExprKind::Unary { value, .. } = &mut expression.kind {
            value.ty = Some(target.clone());
        }
        Ok(target)
    }

    fn check_float_literal(
        &mut self,
        expression: &mut Expr,
        expected: Option<&Type>,
    ) -> Result<Type, String> {
        let text = float_literal_text(expression)
            .ok_or_else(|| error(expression.span, "内部错误：不是浮点常量"))?;
        let target = match expected {
            Some(Type::F32) => Type::F32,
            Some(Type::F64) => Type::F64,
            _ => Type::F64,
        };
        validate_float_text(&text, &target).map_err(|message| error(expression.span, message))?;
        expression.ty = Some(target.clone());
        if let ExprKind::Unary { value, .. } = &mut expression.kind {
            value.ty = Some(target.clone());
        }
        Ok(target)
    }

    fn check_binary(
        &mut self,
        left: &mut Expr,
        op: &str,
        right: &mut Expr,
        expected: Option<&Type>,
        span: Span,
    ) -> Result<Type, String> {
        if op == "and" || op == "or" {
            let left_type = self.check_expr(left, Some(&Type::Bool), false)?;
            let right_type = self.check_expr(right, Some(&Type::Bool), false)?;
            if left_type != Type::Bool || right_type != Type::Bool {
                return Err(error(span, format!("`{op}` 两侧都必须是 bool")));
            }
            return Ok(Type::Bool);
        }
        if op == "@" {
            return Err(error(span, "矩阵乘法 `@` 将在 Tensor 里程碑实现"));
        }
        let left_literal = is_numeric_literal(left);
        let right_literal = is_numeric_literal(right);
        let (left_type, right_type) = if left_literal && right_literal {
            let chosen = match expected {
                Some(ty) if ty.is_numeric() => ty.clone(),
                _ => {
                    if is_float_literal(left) || is_float_literal(right) {
                        Type::F64
                    } else {
                        Type::I64
                    }
                }
            };
            let left_type = self.check_expr(left, Some(&chosen), false)?;
            let right_type = self.check_expr(right, Some(&chosen), false)?;
            (left_type, right_type)
        } else if left_literal {
            let right_type = self.check_expr(right, None, false)?;
            if !right_type.is_numeric() {
                return Err(error(span, format!("运算符 `{op}` 只支持数值")));
            }
            let left_type = self.check_expr(left, Some(&right_type), false)?;
            (left_type, right_type)
        } else if right_literal {
            let left_type = self.check_expr(left, None, false)?;
            if !left_type.is_numeric() {
                return Err(error(span, format!("运算符 `{op}` 只支持数值")));
            }
            let right_type = self.check_expr(right, Some(&left_type), false)?;
            (left_type, right_type)
        } else {
            let left_type = self.check_expr(left, None, false)?;
            let right_type = self.check_expr(right, None, false)?;
            (left_type, right_type)
        };

        if matches!(op, "==" | "!=" | "<" | "<=" | ">" | ">=") {
            return check_comparison(op, &left_type, &right_type, span);
        }
        if !matches!(op, "+" | "-" | "*" | "/" | "//" | "%") {
            return Err(error(span, format!("不支持的运算符 `{op}`")));
        }
        if !left_type.is_numeric() || !right_type.is_numeric() {
            return Err(error(span, format!("运算符 `{op}` 只支持数值")));
        }
        if matches!(op, "//" | "%") && (!left_type.is_integer() || !right_type.is_integer()) {
            return Err(error(
                span,
                format!("整数运算符 `{op}` 只能用于整数；浮点请使用 `/`"),
            ));
        }
        let common = numeric_promotion(&left_type, &right_type).ok_or_else(|| {
            error(
                span,
                format!(
                    "不能混合运算 {} 与 {}，请使用一致或可安全提升的类型",
                    left_type, right_type
                ),
            )
        })?;
        if op == "/" {
            if common.is_integer() {
                Ok(Type::F64)
            } else {
                Ok(common)
            }
        } else {
            Ok(common)
        }
    }

    fn check_ref_argument(
        &mut self,
        argument: &mut Expr,
        param: &Type,
        function: &str,
        index: usize,
    ) -> Result<(), String> {
        let Type::Ref {
            mutable: param_mutable,
            inner: param_inner,
        } = param
        else {
            unreachable!()
        };
        if !matches!(argument.kind, ExprKind::Ref { .. } | ExprKind::Name(_)) {
            return Err(error(
                argument.span,
                format!(
                    "函数 `{function}` 的第 {} 个参数需要 {param}，请传入 `&变量` 或引用变量",
                    index + 1
                ),
            ));
        }
        let actual = self.check_expr(argument, Some(param), true)?;
        if !actual.is_reference() || !compatible(param, &actual) {
            let action = if *param_mutable {
                "可变引用 `&mut 变量`"
            } else {
                "共享引用 `&变量`"
            };
            return Err(error(
                argument.span,
                format!(
                    "函数 `{function}` 的第 {} 个参数需要 {param}（{} 类型的{}），收到 {}",
                    index + 1,
                    param_inner,
                    action,
                    actual
                ),
            ));
        }
        Ok(())
    }
}

pub fn numeric_promotion(left: &Type, right: &Type) -> Option<Type> {
    if !left.is_numeric() || !right.is_numeric() {
        return None;
    }
    if left == right {
        return Some(left.clone());
    }
    if left.is_float() || right.is_float() {
        if *left == Type::F64 || *right == Type::F64 {
            return Some(Type::F64);
        }
        if *left == Type::F32 && *right == Type::F32 {
            return Some(Type::F32);
        }
        return Some(Type::F64);
    }
    use Type::{I32, I64, U32, U64};
    match (left, right) {
        (I32, I64) | (I64, I32) => Some(I64),
        (I32, U32) | (U32, I32) | (U32, I64) | (I64, U32) => Some(I64),
        (U32, U64) | (U64, U32) => Some(U64),
        _ => None,
    }
}

fn compatible(target: &Type, source: &Type) -> bool {
    if target == source {
        return true;
    }
    match (target, source) {
        (Type::F64, source) if source.is_numeric() => true,
        (Type::I64, Type::I32 | Type::U32) => true,
        (Type::U64, Type::U32) => true,
        (
            Type::Ref {
                mutable: false,
                inner: target_inner,
            },
            Type::Ref {
                mutable: true,
                inner: source_inner,
            },
        ) => target_inner == source_inner,
        _ => false,
    }
}

fn check_compound_operator(
    op: &str,
    target: &Type,
    actual: &Type,
    span: Span,
) -> Result<(), String> {
    match op {
        "+=" | "-=" | "*=" => {
            if target.is_numeric() && actual.is_numeric() && compatible(target, actual) {
                Ok(())
            } else {
                Err(error(
                    span,
                    format!("`{op}` 要求右侧 {} 可赋给左侧数值类型 {target}", actual),
                ))
            }
        }
        "/=" => {
            if target.is_float() && actual.is_numeric() && compatible(target, actual) {
                Ok(())
            } else if target.is_integer() {
                Err(error(span, "`/=` 只支持浮点变量；整数除法请使用 `//=`"))
            } else {
                Err(error(
                    span,
                    format!("`/=` 只支持浮点变量，实际类型为 {target}"),
                ))
            }
        }
        "//=" | "%=" => {
            if target.is_integer() && actual.is_integer() && compatible(target, actual) {
                Ok(())
            } else {
                Err(error(
                    span,
                    format!("`{op}` 只支持整数变量，实际左侧为 {target}、右侧为 {actual}"),
                ))
            }
        }
        _ => Err(error(span, format!("不支持的复合赋值运算符 `{op}`"))),
    }
}

fn check_comparison(op: &str, left: &Type, right: &Type, span: Span) -> Result<Type, String> {
    if *left == Type::String && *right == Type::String {
        return Ok(Type::Bool);
    }
    if *left == Type::Bool && *right == Type::Bool {
        if matches!(op, "==" | "!=") {
            return Ok(Type::Bool);
        }
        return Err(error(
            span,
            format!("bool 只支持 == 与 != 比较，不支持 `{op}`"),
        ));
    }
    if left.is_numeric() && right.is_numeric() {
        if numeric_promotion(left, right).is_none() {
            return Err(error(
                span,
                format!("不能直接比较 {left} 与 {right}；请使用一致或可安全提升的类型"),
            ));
        }
        return Ok(Type::Bool);
    }
    Err(error(span, format!("不能比较 {left} 与 {right}")))
}

fn statements_always_return(statements: &[Stmt]) -> bool {
    statements.iter().any(statement_always_returns)
}

fn statement_always_returns(statement: &Stmt) -> bool {
    match statement {
        Stmt::Return(_, _) => true,
        Stmt::If {
            branches,
            otherwise: Some(otherwise),
        } => {
            branches
                .iter()
                .all(|(_, body)| statements_always_return(body))
                && statements_always_return(otherwise)
        }
        _ => false,
    }
}

fn error(span: Span, message: impl AsRef<str>) -> String {
    format!("{}:{}: {}", span.line, span.column, message.as_ref())
}
