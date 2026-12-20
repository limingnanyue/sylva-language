use crate::ast::{
    AssignTarget, DimSpec, Expr, ExprKind, FStringPart, Function, Program, Span, Stmt, TensorDtype,
    TensorShape, Type, VarId,
};
use crate::literal::{
    float_literal_text, integer_bounds, is_float_literal, is_integer_literal, is_numeric_literal,
    signed_integer_literal, validate_float_text,
};
use crate::shape;
use std::collections::{HashMap, HashSet};

#[derive(Clone, Debug)]
pub struct BindingInfo {
    pub name: String,
    pub ty: Type,
}

pub struct CheckedProgram {
    pub program: Program,
    pub function_types: HashMap<String, (Vec<Type>, Type)>,
    pub bindings: HashMap<VarId, BindingInfo>,
    /// Whether the program uses cooperative tasks (`spawn`/`await`/`raise`/`sleep_ms`/`yield_now`) or any HTTP API.
    pub uses_tasks: bool,
    /// Whether the program imports and uses `sylva.http`.
    pub uses_http: bool,
    /// Names bound to a module alias by `import sylva.http as alias`.
    pub module_aliases: HashSet<String>,
}

/// Names provided by `sylva.http` imports that are values rather than types.
const HTTP_SERVER_NAME: &str = "server";

pub fn is_task_builtin(name: &str) -> bool {
    matches!(name, "spawn" | "await" | "raise" | "sleep_ms" | "yield_now")
}

pub fn program_uses_tensor(checked: &CheckedProgram) -> bool {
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

fn type_contains_tensor(ty: &Type) -> bool {
    match ty {
        Type::Tensor { .. } => true,
        Type::Ref { inner, .. } | Type::Task { inner } => type_contains_tensor(inner),
        _ => false,
    }
}

fn stmt_contains_tensor(statement: &Stmt) -> bool {
    match statement {
        Stmt::Let { value, .. } => expr_contains_tensor(value),
        Stmt::Assign { target, value, .. } => {
            let target_tensor = match target {
                AssignTarget::Name { .. } => false,
                AssignTarget::Deref(inner) => expr_contains_tensor(inner),
                AssignTarget::Member { object, .. } => expr_contains_tensor(object),
            };
            target_tensor || expr_contains_tensor(value)
        }
        Stmt::Expr(expression) => expr_contains_tensor(expression),
        Stmt::Return(value, _) => value.as_ref().is_some_and(expr_contains_tensor),
        Stmt::Import { .. } => false,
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
        | ExprKind::Transpose { value }
        | ExprKind::Arg { value, .. } => expr_contains_tensor(value),
        ExprKind::Member { object, .. } => expr_contains_tensor(object),
        ExprKind::MethodCall { object, args, .. } => {
            expr_contains_tensor(object) || args.iter().any(expr_contains_tensor)
        }
        ExprKind::Binary { left, right, .. } => {
            expr_contains_tensor(left) || expr_contains_tensor(right)
        }
        ExprKind::TensorLiteral(items) => items.iter().any(expr_contains_tensor),
        ExprKind::Call { name, args } => {
            name == "set_seed" || args.iter().any(expr_contains_tensor)
        }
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
        function_symbols: HashMap::new(),
        current_formal_symbols: HashSet::new(),
        uses_tasks: false,
        uses_http: false,
        http_type_names: HashSet::new(),
        module_aliases: HashSet::new(),
        server_singletons: HashSet::new(),
        consumed_server_singletons: HashSet::new(),
        bound_module_aliases: HashSet::new(),
        signature_http_types: HashSet::new(),
        registered_routes: Vec::new(),
    };
    prescan_http_imports(
        &program.statements,
        &mut checker.signature_http_types,
        &mut checker.module_aliases,
        &mut checker.server_singletons,
    );
    for function in &program.functions {
        if is_builtin_function(&function.name) {
            return Err(error(
                function.span,
                format!("`{}` 是内置函数，不能重新定义", function.name),
            ));
        }
        if is_task_builtin(&function.name) {
            return Err(error(
                function.span,
                format!("`{}` 是协程内建函数，不能重新定义", function.name),
            ));
        }
        if function.name == HTTP_SERVER_NAME
            || function.name == "Request"
            || function.name == "Response"
            || function.name == "Server"
        {
            return Err(error(
                function.span,
                format!("`{}` 是 sylva.http 保留名称，不能用作函数名", function.name),
            ));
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
            return Err(error(function.span, "v0.2 不允许函数返回引用"));
        }
        if !ret.is_value_type() {
            return Err(error(
                function.span,
                format!("函数 `{}` 的返回类型不能是 {ret}", function.name),
            ));
        }
        for param in &function.params {
            checker.ensure_signature_types(param.ty.as_ref().unwrap_or(&Type::I64), param.span)?;
        }
        checker.ensure_signature_types(&ret, function.span)?;
        let mut symbols = HashSet::new();
        for ty in params.iter().chain(std::iter::once(&ret)) {
            collect_type_symbols(ty, &mut symbols);
        }
        checker
            .function_symbols
            .insert(function.name.clone(), symbols);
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
    checker.current_formal_symbols.clear();
    checker.check_statements(&mut program.statements)?;

    Ok(CheckedProgram {
        program,
        function_types: checker.functions,
        bindings: checker.bindings,
        uses_tasks: checker.uses_tasks,
        uses_http: checker.uses_http,
        module_aliases: checker.module_aliases,
    })
}

struct Checker {
    functions: HashMap<String, (Vec<Type>, Type)>,
    scopes: Vec<HashMap<String, Binding>>,
    bindings: HashMap<VarId, BindingInfo>,
    next_binding: VarId,
    loops: usize,
    current_return: Option<Type>,
    function_symbols: HashMap<String, HashSet<String>>,
    current_formal_symbols: HashSet<String>,
    uses_tasks: bool,
    uses_http: bool,
    /// Local names bound to type names by `from sylva.http import Request/Response/Server [as alias]`.
    http_type_names: HashSet<String>,
    /// Local names bound to module aliases by `import sylva.http as alias`.
    module_aliases: HashSet<String>,
    /// Local names bound to the `server` singleton.
    server_singletons: HashSet<String>,
    /// Server singleton names already claimed by an executed import statement.
    consumed_server_singletons: HashSet<String>,
    /// Module aliases (from `import sylva.http as alias`) already claimed by an
    /// executed import statement; helps reject duplicate aliases.
    bound_module_aliases: HashSet<String>,
    /// HTTP type names made available by top-level `from sylva.http import ...`
    /// statements (pre-scanned so function signatures can use them).
    signature_http_types: HashSet<String>,
    /// Statically known `(method, path)` pairs registered via `server.route`.
    registered_routes: Vec<(String, String)>,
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
        self.current_formal_symbols = self
            .function_symbols
            .get(&function.name)
            .cloned()
            .unwrap_or_default();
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
        self.current_formal_symbols.clear();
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

    /// The `from sylva.http import server` singleton is visible in every block
    /// of the program (the hidden binding exists only for code generation).
    /// `sylva.http` is not one of the names bound by such an import.
    fn http_singleton_shadows(&self, name: &str) -> bool {
        // `server_singletons` comes from the import prescan; bindings are read
        // too so that a user binding named like the singleton is never shadowed.
        self.bindings.len() >= self.bindings.len() && self.server_singletons.contains(name)
    }

    /// Recovers from a pre-scanned `from sylva.http import Request/Response`
    /// whose import statement has not executed yet: the name is still known
    /// for type annotations, so references to it are resolved as types.
    fn name_is_prescan_only_type(&self, name: &str) -> bool {
        matches!(name, "Request" | "Response" | "Server")
            && self.signature_http_types.contains(name)
            && !self.http_type_names.contains(name)
            && self.lookup(name).is_none()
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
                if self.bound_module_aliases.contains(name) {
                    return Err(error(
                        *span,
                        format!(
                            "`{name}` 已被导入的模块别名占用，不能重新定义为变量；请换用其它名称"
                        ),
                    ));
                }
                if self.consumed_server_singletons.contains(name) {
                    return Err(error(
                        *span,
                        format!("`{name}` 已被导入的 `sylva.http` 服务器单例占用，不能重新定义为变量；请换用其它名称"),
                    ));
                }
                if *ty == Some(Type::Void) {
                    return Err(error(*span, "变量不能使用 void 类型"));
                }
                if let Some(Type::Handler) = ty {
                    return Err(error(
                        *span,
                        "路由处理器只能直接作为 server.route 的实参传入，不能存储到变量",
                    ));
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
                    if annotation.is_tensor() {
                        let Type::Tensor {
                            dtype: annotation_dtype,
                            shape: annotation_shape,
                        } = &annotation
                        else {
                            unreachable!()
                        };
                        let Type::Tensor {
                            dtype: actual_dtype,
                            shape: actual_shape,
                        } = &actual
                        else {
                            return Err(error(
                                *span,
                                format!("变量 `{name}` 标注为 {annotation}，但初始值是 {actual}"),
                            ));
                        };
                        if annotation_dtype != actual_dtype {
                            return Err(error(
                                *span,
                                format!(
                                    "变量 `{name}` 标注为 {annotation}，但初始化 Tensor 的元素类型是 {actual_dtype}"
                                ),
                            ));
                        }
                        let resolved_shape = shape::unify_annotation(
                            annotation_shape,
                            actual_shape,
                            &self.current_formal_symbols,
                        )
                        .map_err(|err| {
                            error(
                                *span,
                                format!(
                                    "变量 `{name}` 的形状标注 {annotation} 与初始值 {actual} 不匹配：{err}"
                                ),
                            )
                        })?;
                        Type::Tensor {
                            dtype: annotation_dtype.clone(),
                            shape: resolved_shape,
                        }
                    } else if !compatible(&annotation, &actual) {
                        return Err(error(
                            *span,
                            format!("变量 `{name}` 标注为 {}，但初始值是 {}", annotation, actual),
                        ));
                    } else {
                        annotation
                    }
                } else {
                    let allow_ref = matches!(value.kind, ExprKind::Ref { .. });
                    let actual = self.check_expr(value, None, allow_ref)?;
                    if actual == Type::Void || actual == Type::Never {
                        return Err(error(*span, "变量不能使用 void 类型"));
                    }
                    if actual == Type::Handler {
                        return Err(error(
                            *span,
                            "路由处理器只能直接作为 server.route 的实参传入，不能存储到变量",
                        ));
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
                    AssignTarget::Member { object, name } => {
                        self.uses_http = true;
                        let object_type = self.check_expr(object, None, false)?;
                        if object_type != Type::Server {
                            return Err(error(
                                *span,
                                format!("类型 {object_type} 没有可赋值的成员 `{name}`；v0.3 仅 server 的 max_body、timeout_ms、keepalive 可赋值"),
                            ));
                        }
                        if op != "=" {
                            return Err(error(
                                *span,
                                format!("server.{name} 不支持复合赋值 `{op}`"),
                            ));
                        }
                        let expected = match name.as_str() {
                            "max_body" | "timeout_ms" => Type::I64,
                            "keepalive" => Type::Bool,
                            other => {
                                return Err(error(
                                    *span,
                                    format!("server.{other} 是只读属性；可赋值属性：max_body、timeout_ms、keepalive"),
                                ));
                            }
                        };
                        let actual = self.check_expr(value, Some(&expected), false)?;
                        if !compatible(&expected, &actual) {
                            return Err(error(
                                *span,
                                format!("server.{name} 需要 {expected}，收到 {actual}"),
                            ));
                        }
                        if let Some(Ok(number)) = signed_integer_literal(value) {
                            match name.as_str() {
                                "max_body" if number <= 0 || number > 16 * 1024 * 1024 => {
                                    return Err(error(
                                        *span,
                                        "server.max_body 需要在 1..=16777216 字节之间",
                                    ));
                                }
                                "timeout_ms" if number <= 0 || number > 600_000 => {
                                    return Err(error(
                                        *span,
                                        "server.timeout_ms 需要在 1..=600000 毫秒之间",
                                    ));
                                }
                                _ => {}
                            }
                        }
                        return Ok(());
                    }
                };
                if op != "=" && !matches!(op.as_str(), "+=" | "-=" | "*=" | "/=" | "%=" | "//=") {
                    return Err(error(*span, format!("不支持赋值运算符 `{op}`")));
                }
                if target_type.is_tensor() {
                    if op == "=" {
                        let actual = self.check_expr(value, Some(&target_type), false)?;
                        self.ensure_tensor_assignable(&target_type, &actual)
                            .map_err(|err| {
                                error(
                                    *span,
                                    format!(
                                        "不能把 {actual} 赋给类型为 {target_type} 的 Tensor：{err}"
                                    ),
                                )
                            })?;
                    } else if matches!(op.as_str(), "%=" | "//=") {
                        return Err(error(
                            *span,
                            format!("`{op}` 不支持 Tensor；Tensor 复合赋值仅支持 +=、-=、*=、/="),
                        ));
                    } else {
                        self.check_tensor_compound_operator(op, &target_type, value, *span)?;
                    }
                } else {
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
            }
            Stmt::Expr(expr) => {
                self.check_expr(expr, None, false)?;
            }
            Stmt::Import {
                module,
                names,
                span,
                bindings,
            } => {
                self.check_import(module, names, *span, bindings)?;
            }
            Stmt::Return(value, span) => {
                let expected = self
                    .current_return
                    .clone()
                    .ok_or_else(|| error(*span, "return 只能出现在函数中"))?;
                if expected == Type::Void {
                    if let Some(value) = value {
                        // `return await(task)` where the awaited result is void
                        // performs the cooperative wait and then returns; any
                        // other value in a void function is still an error.
                        let actual = self.check_expr(value, Some(&Type::Void), false)?;
                        let awaited_void = actual == Type::Void
                            && matches!(value.kind, ExprKind::Call { ref name, .. } if name == "await")
                            || actual == Type::Never;
                        if !awaited_void {
                            return Err(error(*span, "void 函数不能返回值"));
                        }
                    }
                } else if let Some(value) = value {
                    let actual = self.check_expr(value, Some(&expected), false)?;
                    if expected.is_tensor() {
                        self.ensure_tensor_assignable(&expected, &actual)
                            .map_err(|err| {
                                error(
                                    *span,
                                    format!(
                                        "函数返回类型是 {expected}，但 return 返回 {actual}：{err}"
                                    ),
                                )
                            })?;
                    } else if !compatible(&expected, &actual) {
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

    fn check_import(
        &mut self,
        module: &str,
        names: &[(String, Option<String>)],
        span: Span,
        bindings_out: &mut Vec<(String, VarId)>,
    ) -> Result<(), String> {
        if module != "sylva.http" {
            return Err(error(
                span,
                format!("未知模块 `{module}`；v0.3 仅支持编译器内置模块 `sylva.http`"),
            ));
        }
        self.uses_http = true;
        let is_module_import =
            names.len() == 1 && (names[0].0 == module || names[0].0.starts_with("import:"));
        if is_module_import {
            // `import sylva.http as http`
            let Some(alias) = names[0].1.clone() else {
                return Err(error(
                    span,
                    "`import sylva.http` 不带别名时只能用于类型标注；访问成员请写 `import sylva.http as http` 或 `from sylva.http import ...`",
                ));
            };
            if is_reserved_binding(&alias) || self.lookup(&alias).is_some() {
                return Err(error(span, format!("模块别名 `{alias}` 与已有名称冲突")));
            }
            // Module aliases are pre-registered by `prescan_http_imports` so
            // that function bodies can use them; the second statement claiming
            // the same alias is a duplicate import. A module alias may not
            // share a name with a `server` singleton or imported type either.
            if self.bound_module_aliases.contains(&alias)
                || self.consumed_server_singletons.contains(&alias)
                || self.bindings.values().any(|info| {
                    info.name == alias
                        && matches!(info.ty, Type::Request | Type::Response | Type::Server)
                })
            {
                return Err(error(
                    span,
                    format!("模块别名 `{alias}` 与已有导入重复或冲突"),
                ));
            }
            self.bound_module_aliases.insert(alias.clone());
            self.module_aliases.insert(alias.clone());
            bindings_out.push((String::new(), 0));
            return Ok(());
        }
        if names.is_empty() {
            // Plain `import sylva.http`: type names become usable in annotations.
            self.signature_http_types.extend(
                ["Request", "Response", "Server"]
                    .map(str::to_string)
                    .to_vec(),
            );
            return Ok(());
        }
        let mut seen_locals: HashSet<String> = HashSet::new();
        for (name, alias) in names {
            let local = alias.clone().unwrap_or_else(|| name.clone());
            if is_reserved_binding(&local)
                || self.lookup(&local).is_some()
                || !seen_locals.insert(local.clone())
            {
                return Err(error(
                    span,
                    format!("导入名称 `{local}` 与已有名称或本次导入重复"),
                ));
            }
            match name.as_str() {
                "Request" | "Response" | "Server" => {
                    let ty = match name.as_str() {
                        "Request" => Type::Request,
                        "Response" => Type::Response,
                        _ => Type::Server,
                    };
                    // Aliases are resolved to their canonical names by the
                    // parser; registering the local name (even when it is an
                    // alias) keeps duplicate-import detection accurate.
                    self.http_type_names.insert(local.clone());
                    self.signature_http_types.insert(local.clone());
                    if self.scopes.iter().any(|scope| scope.contains_key(&local))
                        || self.consumed_server_singletons.contains(&local)
                        || self.bound_module_aliases.contains(&local)
                    {
                        return Err(error(
                            span,
                            format!("导入名称 `{local}` 与已有名称或本次导入重复"),
                        ));
                    }
                    self.declare(&local, ty);
                    bindings_out.push((String::new(), 0));
                }
                "server" => {
                    // Zero-sized singleton available program-wide; not a
                    // lexical variable, but tracked for semantic resolution.
                    // Prescan pre-registers the first binding of each name, so
                    // bindings already consumed by an earlier import statement
                    // (or a user variable of the same name) are duplicates.
                    if (self.server_singletons.contains(&local)
                        && self.consumed_server_singletons.contains(&local))
                        || self.bound_module_aliases.contains(&local)
                        || self.bindings.values().any(|info| {
                            info.name == local
                                && matches!(info.ty, Type::Request | Type::Response | Type::Server)
                        })
                    {
                        return Err(error(
                            span,
                            format!("导入名称 `{local}` 与已有名称或本次导入重复"),
                        ));
                    }
                    self.consumed_server_singletons.insert(local.clone());
                    self.server_singletons.insert(local.clone());
                    bindings_out.push((String::new(), 0));
                }
                other => {
                    return Err(error(
                        span,
                        format!("模块 `sylva.http` 没有名为 `{other}` 的导出；可用：Request、Response、Server、server"),
                    ));
                }
            }
        }
        Ok(())
    }
    fn ensure_signature_types(&self, ty: &Type, span: Span) -> Result<(), String> {
        match ty {
            Type::Request if !self.signature_http_types.contains("Request") => Err(error(
                span,
                "未知类型 `Request`；请先在文件顶层写 `from sylva.http import Request`",
            )),
            Type::Response if !self.signature_http_types.contains("Response") => Err(error(
                span,
                "未知类型 `Response`；请先在文件顶层写 `from sylva.http import Response`",
            )),
            Type::Server
                if !self.signature_http_types.contains("server")
                    && !self.signature_http_types.contains("Server") =>
            {
                Err(error(
                    span,
                    "未知类型 `Server`；请先写 `from sylva.http import server` 或 `from sylva.http import Server`",
                ))
            }
            Type::Ref { inner, .. } | Type::Task { inner } => self.ensure_signature_types(inner, span),
            _ => Ok(()),
        }
    }

    fn ensure_tensor_assignable(&self, target: &Type, actual: &Type) -> Result<(), String> {
        let Type::Tensor {
            dtype: target_dtype,
            shape: target_shape,
        } = target
        else {
            return Err(format!("目标类型 {target} 不是 Tensor"));
        };
        let Type::Tensor {
            dtype: actual_dtype,
            shape: actual_shape,
        } = actual
        else {
            return Err(format!("收到非 Tensor 类型 {actual}"));
        };
        if target_dtype != actual_dtype {
            return Err(format!(
                "Tensor 元素类型不匹配：需要 {target_dtype}，实际为 {actual_dtype}"
            ));
        }
        shape::unify_annotation(target_shape, actual_shape, &self.current_formal_symbols)
            .map(|_| ())
            .map_err(|err| err.to_string())
    }

    fn tensor_ref_inner_compatible(&self, target: &Type, actual: &Type) -> bool {
        match (target, actual) {
            (
                Type::Tensor {
                    dtype: target_dtype,
                    shape: target_shape,
                },
                Type::Tensor {
                    dtype: actual_dtype,
                    shape: actual_shape,
                },
            ) => {
                target_dtype == actual_dtype
                    && shape::unify_annotation(
                        target_shape,
                        actual_shape,
                        &self.current_formal_symbols,
                    )
                    .is_ok()
            }
            _ => target == actual,
        }
    }

    fn check_tensor_compound_operator(
        &mut self,
        op: &str,
        target: &Type,
        value: &mut Expr,
        span: Span,
    ) -> Result<(), String> {
        let Type::Tensor {
            dtype,
            shape: target_shape,
        } = target
        else {
            unreachable!()
        };
        let hint = Type::Tensor {
            dtype: dtype.clone(),
            shape: TensorShape::DynamicAny,
        };
        let rhs_type = self.check_expr(value, Some(&hint), false)?;
        if let Type::Tensor {
            dtype: rhs_dtype,
            shape: rhs_shape,
        } = &rhs_type
        {
            if rhs_dtype != dtype {
                return Err(error(
                    span,
                    format!(
                        "Tensor `{op}` 要求两侧元素类型一致：左侧为 {dtype}，右侧为 {rhs_dtype}"
                    ),
                ));
            }
            let result_shape = shape::broadcast_shape(target_shape, rhs_shape)
                .map_err(|err| error(span, format!("Tensor `{op}` 广播形状失败：{err}")))?;
            shape::unify_annotation(target_shape, &result_shape, &self.current_formal_symbols)
                .map_err(|err| {
                    error(
                        span,
                        format!(
                            "Tensor `{op}` 的结果形状 {result_shape} 不能赋回类型 {target}：{err}"
                        ),
                    )
                })?;
            return Ok(());
        }
        if rhs_type.is_numeric() {
            let scalar_type = scalar_type_for_dtype(dtype);
            let actual = self.check_expr(value, Some(&scalar_type), false)?;
            if !compatible(&scalar_type, &actual) {
                return Err(error(
                    span,
                    format!(
                        "Tensor `{op}` 的标量右侧需要可转换为 {scalar_type} 的数值，收到 {actual}"
                    ),
                ));
            }
            return Ok(());
        }
        Err(error(
            span,
            format!("Tensor `{op}` 右侧必须是同 dtype 的 Tensor 或兼容数值标量，收到 {rhs_type}"),
        ))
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
                        if let Some(message) = unprintable_value_hint(&value_type) {
                            return Err(error(
                                value.span,
                                message.replace("print 不能输出", "f-string 不能插入"),
                            ));
                        }
                    }
                }
                Type::String
            }
            ExprKind::Name(name) => {
                if self.name_is_prescan_only_type(name.as_str()) {
                    // `Response(...)` / `Server` used before the top-level import line.
                    let ty = match name.as_str() {
                        "Response" => Type::Response,
                        "Server" => Type::Server,
                        "Request" => Type::Request,
                        _ => Type::Void,
                    };
                    if ty != Type::Void {
                        expression.ty = Some(ty.clone());
                        return Ok(ty);
                    }
                }
                if self.http_singleton_shadows(name.as_str())
                    && self.lookup(name.as_str()).is_none()
                {
                    expression.binding = None;
                    expression.ty = Some(Type::Server);
                    return Ok(Type::Server);
                }
                if self.module_aliases.contains(name) && self.lookup(name).is_none() {
                    return Err(error(
                        expression.span,
                        format!("`{name}` 是模块 `sylva.http` 的别名，不能单独作为值使用；请访问 `{name}.server` 或调用 `{name}.Response(...)`"),
                    ));
                }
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
                let hint = tensor_dtype_hint(expected);
                let value_type = self.check_expr(value, hint.as_ref(), false)?;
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
                    "+" | "-" if value_type.is_tensor() => value_type,
                    _ if op_text == "+" || op_text == "-" => {
                        return Err(error(expression.span, "一元 + 或 - 只能用于数值或 Tensor"))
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
                    return Err(error(expression.span, "v0.2 不支持嵌套引用"));
                }
                if operand_type == Type::Server {
                    return Err(error(
                        expression.span,
                        "不能借用 `server` 单例或 `Server` 类型值；`server` 是零大小全局对象，请直接访问 `server.route(...)`、`server.max_body` 等成员",
                    ));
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
                    if !self.tensor_ref_inner_compatible(expected_inner, &operand_type) {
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
            ExprKind::Arg { .. } => {
                return Err(error(
                    expression.span,
                    "关键字参数 `name=value` 只能直接用在函数或内建调用中",
                ));
            }
            ExprKind::Member { object, name } => {
                let ty = self.check_member_expression(object, name, expression.span, expected)?;
                expression.ty = Some(ty.clone());
                return Ok(ty);
            }
            ExprKind::MethodCall { object, name, args } => {
                if let Some(alias) = direct_module_alias(object, &self.module_aliases) {
                    let ty = self.check_http_module_call(&alias, name, args, expression.span)?;
                    expression.ty = Some(ty.clone());
                    return Ok(ty);
                }
                if let ExprKind::Member {
                    object: inner,
                    name: member,
                } = &object.kind
                {
                    if let Some(alias) = direct_module_alias(inner, &self.module_aliases) {
                        if member == "server" {
                            self.uses_http = true;
                            let ty = self.check_server_method(name, args, expression.span)?;
                            expression.ty = Some(ty.clone());
                            return Ok(ty);
                        }
                        return Err(error(
                            expression.span,
                            format!("模块 `{alias}`（sylva.http）没有成员 `{member}`；可用：server、Response、Request"),
                        ));
                    }
                }
                let object_type = self.check_expr(object, None, false)?;
                let method_name = name.clone();
                let ty = self.check_method_call(
                    object,
                    object_type,
                    &method_name,
                    args,
                    expression.span,
                )?;
                expression.ty = Some(ty.clone());
                return Ok(ty);
            }
            ExprKind::TensorLiteral(items) => {
                self.check_tensor_literal(items, expected, expression.span)?
            }
            ExprKind::Transpose { value } => {
                let hint = tensor_dtype_hint(expected);
                let value_type = self.check_expr(value, hint.as_ref(), false)?;
                let Type::Tensor { dtype, shape } = value_type else {
                    return Err(error(
                        expression.span,
                        format!(".T 只能用于 Tensor，实际类型为 {value_type}"),
                    ));
                };
                let transposed = shape::transpose_shape(&shape)
                    .map_err(|err| error(expression.span, err.to_string()))?;
                Type::Tensor {
                    dtype,
                    shape: transposed,
                }
            }
            ExprKind::Call { name, args } => {
                if name == "print" {
                    for arg in args {
                        self.reject_keyword_arg(arg, "print")?;
                        let arg_type = self.check_expr(arg, None, false)?;
                        if arg_type == Type::Void || arg_type == Type::Never {
                            return Err(error(arg.span, "print 参数不能是 void"));
                        }
                        if arg_type.is_reference() {
                            return Err(error(
                                arg.span,
                                "print 不支持引用参数；请先解引用，或打印引用指向的值",
                            ));
                        }
                        if arg_type == Type::Handler {
                            return Err(error(arg.span, "print 不能输出路由处理器函数名"));
                        }
                        if let Some(message) = unprintable_value_hint(&arg_type) {
                            return Err(error(arg.span, message));
                        }
                    }
                    Type::Void
                } else if is_tensor_builtin(name) {
                    for arg in args.iter() {
                        self.reject_keyword_arg(arg, name)?;
                    }
                    self.check_tensor_builtin(name, args, expression.span, expected)?
                } else if is_task_builtin(name) {
                    let ty = self.check_task_builtin(name, args, expression.span, expected)?;
                    expression.ty = Some(ty.clone());
                    return Ok(ty);
                } else if name == "Request" || name == "Response" || name == "Server" {
                    let ty = self.check_http_type_call(name, args, expression.span)?;
                    expression.ty = Some(ty.clone());
                    return Ok(ty);
                } else if let Some(rendered) =
                    self.check_qualified_http_call(name, args, expression.span)?
                {
                    rendered
                } else {
                    let Some((params, _ret)) = self.functions.get(name).cloned() else {
                        if self.server_singletons.contains(name) {
                            // `server()` is not a constructor; give a targeted hint.
                            return Err(error(
                                expression.span,
                                format!("`{name}` 是 sylva.http 的服务器对象，不是函数；请使用 `{name}.route(...)`、`{name}.listen(...)` 等成员"),
                            ));
                        }
                        if is_builtin_function(name) || is_task_builtin(name) {
                            unreachable!()
                        }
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
                    for arg in args.iter_mut() {
                        self.reject_keyword_arg(arg, name)?;
                    }
                    self.check_call_arguments(name, args, &params, expression.span)?
                }
            }
        };
        expression.ty = Some(ty.clone());
        Ok(ty)
    }

    fn reject_keyword_arg(&self, arg: &Expr, callee: &str) -> Result<(), String> {
        if let ExprKind::Arg {
            name: Some(name), ..
        } = &arg.kind
        {
            return Err(error(
                arg.span,
                format!("`{callee}` 不接受关键字参数 `{name}=...`"),
            ));
        }
        Ok(())
    }

    /// Recognises `import sylva.http as http` style qualified calls:
    /// `http.Response(...)` and `http.server.route(...)` are handled through
    /// the member/method paths; a bare call to the alias itself is an error.
    fn check_qualified_http_call(
        &mut self,
        name: &str,
        _args: &mut [Expr],
        span: Span,
    ) -> Result<Option<Type>, String> {
        if self.server_singletons.contains(name) {
            return Err(error(
                span,
                format!("`{name}` 是 sylva.http 的服务器对象，不能直接调用；请使用 `{name}.route(...)`、`{name}.listen(...)` 等成员"),
            ));
        }
        Ok(None)
    }

    /// Type-checks call arguments, binds symbolic shapes and returns the
    /// substituted return type for a user function call.
    fn check_call_arguments(
        &mut self,
        name: &str,
        args: &mut [Expr],
        params: &[Type],
        _span: Span,
    ) -> Result<Type, String> {
        let ret = self.functions[name].1.clone();
        let mut shape_bindings = HashMap::new();
        for (index, (param, arg)) in params.iter().zip(args.iter_mut()).enumerate() {
            if param.is_reference() {
                self.check_ref_argument(arg, param, name, index, &mut shape_bindings)?;
                continue;
            }
            let actual = self.check_expr(arg, Some(param), false)?;
            if let Type::Tensor {
                dtype: param_dtype,
                shape: param_shape,
            } = param
            {
                let Type::Tensor {
                    dtype: actual_dtype,
                    shape: actual_shape,
                } = &actual
                else {
                    return Err(error(
                        arg.span,
                        format!(
                            "函数 `{name}` 的第 {} 个参数需要 {param}，收到 {actual}",
                            index + 1
                        ),
                    ));
                };
                if param_dtype != actual_dtype {
                    return Err(error(
                        arg.span,
                        format!(
                            "函数 `{name}` 的第 {} 个参数需要 {param}，但 Tensor 元素类型为 {actual_dtype}",
                            index + 1
                        ),
                    ));
                }
                shape::bind_signature_shape(param_shape, actual_shape, &mut shape_bindings)
                    .map_err(|err| {
                        error(
                            arg.span,
                            format!("函数 `{name}` 的第 {} 个参数形状不匹配：{err}", index + 1),
                        )
                    })?;
            } else if !compatible(param, &actual) {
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
        Ok(match ret {
            Type::Tensor { dtype, shape } => Type::Tensor {
                dtype,
                shape: shape::substitute_symbols(&shape, &shape_bindings),
            },
            other => other,
        })
    }

    fn check_task_builtin(
        &mut self,
        name: &str,
        args: &mut [Expr],
        span: Span,
        expected: Option<&Type>,
    ) -> Result<Type, String> {
        self.uses_tasks = true;
        match name {
            "spawn" => {
                if args.len() != 1 {
                    return Err(error(
                        span,
                        format!(
                            "`spawn` 需要恰好 1 个任务表达式，收到 {} 个参数",
                            args.len()
                        ),
                    ));
                }
                let arg = &mut args[0];
                self.reject_keyword_arg(arg, "spawn")?;
                let mut has_reference_argument = false;
                if let ExprKind::Call {
                    name: function,
                    args: call_args,
                } = &arg.kind
                {
                    if !is_builtin_function(function)
                        && !is_task_builtin(function)
                        && !matches!(function.as_str(), "Request" | "Response" | "Server")
                    {
                        if let Some((params, _)) = self.functions.get(function).cloned() {
                            for (index, candidate) in call_args.iter().enumerate() {
                                let is_ref = matches!(candidate.kind, ExprKind::Ref { .. })
                                    || matches!(candidate.kind, ExprKind::Name(_))
                                        && params.get(index).is_some_and(Type::is_reference);
                                if is_ref {
                                    has_reference_argument = true;
                                }
                            }
                        }
                    }
                }
                if has_reference_argument {
                    return Err(error(
                        arg.span,
                        "任务边界只能按值捕获；`spawn(...)` 的任务表达式不能借用或传入引用（引用生命周期不能逃逸到任务中）",
                    ));
                }
                if let ExprKind::Name(target) = &arg.kind {
                    if self
                        .lookup(target)
                        .is_some_and(|binding| binding.ty.is_reference())
                    {
                        return Err(error(
                            arg.span,
                            format!("任务边界只能按值捕获；不能把引用 `{target}` 作为 spawn 的任务表达式"),
                        ));
                    }
                }
                // References held in local variables cannot cross the task
                // boundary either: `let r = &x; spawn(use_ref(r))` would let the
                // reference escape the lifetime of `x` into the task closure.
                let mut captured = Vec::new();
                collect_spawn_captures(arg, &mut captured);
                for name in captured {
                    let Some(binding) = self.lookup(&name) else {
                        continue;
                    };
                    let holds_reference = match &binding.ty {
                        Type::Ref { .. } => true,
                        Type::Task { inner } => matches!(inner.as_ref(), Type::Ref { .. }),
                        _ => false,
                    };
                    if holds_reference {
                        return Err(error(
                            arg.span,
                            format!("任务边界只能按值捕获；`spawn(...)` 的表达式捕获了引用变量 `{name}`，引用生命周期不能逃逸到任务中"),
                        ));
                    }
                }
                // `spawn(&x)` / `spawn(&mut x)` directly: give the task-boundary
                // diagnostic rather than the generic reference-position error.
                if matches!(arg.kind, ExprKind::Ref { .. }) {
                    return Err(error(
                        arg.span,
                        "任务边界只能按值捕获；`spawn(...)` 中不能借用 `&变量`/`&mut 变量`，引用生命周期不能逃逸到任务中",
                    ));
                }
                let inner = self.check_expr(arg, None, false)?;
                match inner {
                    // A void task expression is allowed and yields `Task[void]`;
                    // its side effects still run on the cooperative scheduler
                    // and `await` on it simply waits for completion.
                    Type::Void => Ok(Type::Task {
                        inner: Box::new(Type::Void),
                    }),
                    Type::Never => Ok(Type::Task {
                        inner: Box::new(Type::Void),
                    }),
                    Type::Handler | Type::Ref { .. } => Err(error(
                        arg.span,
                        format!("`spawn(...)` 的任务表达式必须产生可存储的值，不能是 {inner}"),
                    )),
                    other => Ok(Type::Task {
                        inner: Box::new(other),
                    }),
                }
            }
            "await" => {
                if args.len() != 1 {
                    return Err(error(
                        span,
                        format!("`await` 需要恰好 1 个任务句柄，收到 {} 个参数", args.len()),
                    ));
                }
                self.reject_keyword_arg(&args[0], "await")?;
                let hint = expected.cloned().map(|inner| Type::Task {
                    inner: Box::new(inner),
                });
                let actual = self.check_expr(&mut args[0], hint.as_ref(), false)?;
                match actual {
                    Type::Task { inner } => Ok(*inner),
                    other => Err(error(
                        args[0].span,
                        format!("`await` 需要一个任务句柄 Task[T]，收到 {other}；任务句柄由 `spawn(...)` 创建"),
                    )),
                }
            }
            "raise" => {
                if args.len() != 1 {
                    return Err(error(
                        span,
                        format!(
                            "`raise` 需要恰好 1 个 string 消息参数，收到 {} 个",
                            args.len()
                        ),
                    ));
                }
                self.reject_keyword_arg(&args[0], "raise")?;
                let actual = self.check_expr(&mut args[0], Some(&Type::String), false)?;
                if actual != Type::String {
                    return Err(error(
                        args[0].span,
                        format!("`raise` 需要 string 类型的原因，收到 {actual}"),
                    ));
                }
                Ok(Type::Never)
            }
            "sleep_ms" => {
                if args.len() != 1 {
                    return Err(error(
                        span,
                        format!("`sleep_ms` 需要恰好 1 个毫秒数参数，收到 {} 个", args.len()),
                    ));
                }
                self.reject_keyword_arg(&args[0], "sleep_ms")?;
                let actual = self.check_expr(&mut args[0], Some(&Type::I64), false)?;
                if !compatible(&Type::I64, &actual) {
                    return Err(error(
                        args[0].span,
                        format!("`sleep_ms` 需要可安全提升为 i64 的整数毫秒数，收到 {actual}"),
                    ));
                }
                Ok(Type::Void)
            }
            "yield_now" => {
                if !args.is_empty() {
                    return Err(error(span, "`yield_now` 不需要参数"));
                }
                Ok(Type::Void)
            }
            _ => Err(error(span, format!("内部错误：未知协程内建 `{name}`"))),
        }
    }

    fn check_http_type_call(
        &mut self,
        name: &str,
        args: &mut [Expr],
        span: Span,
    ) -> Result<Type, String> {
        self.uses_http = true;
        match name {
            "Request" => Err(error(
                span,
                "`Request` 由 `sylva.http` 服务器根据传入连接构造，用户代码不能直接调用 `Request(...)`",
            )),
            "Server" => Err(error(
                span,
                "`Server` 类型不能直接实例化；请使用 `sylva.http` 导出的 `server` 对象",
            )),
            "Response" => {
                if !self.signature_http_types.contains("Response") {
                    return Err(error(
                        span,
                        "`Response` 来自模块 `sylva.http`，请先写 `from sylva.http import Response` 或 `import sylva.http as http`",
                    ));
                }
                self.check_response_call(args, span)
            }
            _ => unreachable!(),
        }
    }

    /// Validates keyword arguments of a call. `params` lists allowed parameter
    /// names in positional order; returns the argument index for each declared
    /// parameter. Positional arguments are plain expressions; keyword arguments
    /// are `ExprKind::Arg` nodes.
    fn bind_keyword_arguments(
        &self,
        callee: &str,
        args: &[Expr],
        params: &[&str],
        keyword_only: bool,
    ) -> Result<Vec<Option<usize>>, String> {
        let mut slots: Vec<Option<usize>> = vec![None; params.len()];
        let mut next_positional = 0usize;
        let mut saw_keyword = false;
        for (index, arg) in args.iter().enumerate() {
            if let ExprKind::Arg {
                name: Some(keyword),
                ..
            } = &arg.kind
            {
                saw_keyword = true;
                let Some(target) = params.iter().position(|param| param == keyword) else {
                    return Err(error(
                        arg.span,
                        format!(
                            "`{callee}` 不支持参数 `{keyword}`；可用参数：{}",
                            params.join("、")
                        ),
                    ));
                };
                if slots[target].is_some() {
                    return Err(error(
                        arg.span,
                        format!("`{callee}` 的参数 `{keyword}` 重复给出"),
                    ));
                }
                slots[target] = Some(index);
                continue;
            }
            if saw_keyword {
                return Err(error(
                    arg.span,
                    format!("`{callee}` 的位置参数不能出现在关键字参数之后"),
                ));
            }
            if keyword_only {
                return Err(error(
                    arg.span,
                    format!(
                        "`{callee}` 仅接受关键字参数：{}",
                        params
                            .iter()
                            .map(|param| format!("{param}=..."))
                            .collect::<Vec<_>>()
                            .join("、")
                    ),
                ));
            }
            if next_positional >= params.len() {
                return Err(error(
                    arg.span,
                    format!(
                        "`{callee}` 最多接受 {} 个参数，多余的位置实参无法绑定",
                        params.len()
                    ),
                ));
            }
            if slots[next_positional].is_some() {
                return Err(error(
                    arg.span,
                    format!(
                        "`{callee}` 的参数 `{}` 已由关键字指定，不能再作为位置参数传入",
                        params[next_positional]
                    ),
                ));
            }
            slots[next_positional] = Some(index);
            next_positional += 1;
        }
        Ok(slots)
    }

    /// Returns the payload expression of an argument, unwrapping `name=value`.
    fn argument_value(arg: &mut Expr) -> &mut Expr {
        if matches!(arg.kind, ExprKind::Arg { .. }) {
            if let ExprKind::Arg { value, .. } = &mut arg.kind {
                return value.as_mut();
            }
            unreachable!()
        }
        arg
    }

    fn check_response_call(&mut self, args: &mut [Expr], span: Span) -> Result<Type, String> {
        // Parameter order: status, body, body_hex, headers. `headers=` is not
        // supported yet and is reported explicitly instead of silently ignored.
        let slots = self.bind_keyword_arguments(
            "Response",
            args,
            &["status", "body", "body_hex", "headers"],
            false,
        )?;
        if slots[3].is_some() {
            return Err(error(
                span,
                "`Response` 暂不支持 `headers=` 参数；请创建后用 `.header(name, value)` 或 `.set_header(name, value)` 添加响应头",
            ));
        }
        if slots[0].is_none() {
            return Err(error(span, "`Response(...)` 缺少必需参数 `status`"));
        }
        let has_body = slots[1].is_some();
        let has_hex = slots[2].is_some();
        if has_body == has_hex {
            return Err(error(
                span,
                "`Response(...)` 需要且只能指定 `body`（UTF-8 文本）与 `body_hex`（十六进制字节串）之一",
            ));
        }
        let status_index = slots[0];
        for index in [slots[0], slots[1], slots[2]].into_iter().flatten() {
            let arg_span = args[index].span;
            let expected = if Some(index) == status_index {
                Type::I64
            } else {
                Type::String
            };
            let value = Self::argument_value(&mut args[index]);
            let actual = self.check_expr(value, Some(&expected), false)?;
            let ok = if Some(index) == status_index {
                actual.is_integer() && compatible(&Type::I64, &actual)
            } else {
                actual == Type::String
            };
            if !ok {
                let label = if Some(index) == status_index {
                    "status（整数状态码）"
                } else if slots[1] == Some(index) {
                    "body（string）"
                } else {
                    "body_hex（string）"
                };
                return Err(error(
                    arg_span,
                    format!("`Response` 的参数 {label} 类型不匹配，收到 {actual}"),
                ));
            }
        }
        Ok(Type::Response)
    }

    /// Resolves `http.Response(...)` / `http.Request(...)` / `http.Server`
    /// where `http` is a module alias created by `import sylva.http as http`.
    fn check_http_module_call(
        &mut self,
        _alias: &str,
        name: &str,
        args: &mut [Expr],
        span: Span,
    ) -> Result<Type, String> {
        self.uses_http = true;
        match name {
            "Response" => self.check_response_call(args, span),
            "Request" | "Server" => self.check_http_type_call(name, args, span),
            other => Err(error(
                span,
                format!("模块 `sylva.http` 没有函数 `{other}`；可用：Response、Request、Server，或通过别名访问 `server.route/listen`"),
            )),
        }
    }

    /// Looks up a member on a value receiver type.
    fn check_member_expression(
        &mut self,
        object: &mut Expr,
        name: &str,
        span: Span,
        _expected: Option<&Type>,
    ) -> Result<Type, String> {
        if direct_module_alias(object, &self.module_aliases).is_some() {
            self.uses_http = true;
            return match name {
                "server" => Ok(Type::Server),
                other => Err(error(
                    span,
                    format!("模块 `sylva.http` 没有常量 `{other}`；可用 `server`、类型 `Response`/`Request`/`Server`"),
                )),
            };
        }
        let object_type = self.check_expr(object, None, false)?;
        self.uses_http = true;
        match (&object_type, name) {
            (Type::Request, "method" | "path" | "query" | "version" | "target" | "peer") => {
                Ok(Type::String)
            }
            (Type::Request, "body") => Ok(Type::String),
            (Type::Request, "body_hex") => Ok(Type::String),
            (Type::Request, "body_len") => Ok(Type::I64),
            (Type::Response, "status") => Ok(Type::I64),
            (Type::Response, "body") => Ok(Type::String),
            (Type::Response, "body_hex") => Ok(Type::String),
            (Type::Response, "body_len") => Ok(Type::I64),
            (Type::Server, "routes") => Ok(Type::I64),
            (Type::Server, "keepalive" | "shutdown") => Ok(Type::Bool),
            (Type::Server, "max_body" | "timeout_ms") => Ok(Type::I64),
            (Type::Task { inner }, _) => Err(error(
                span,
                format!("Task[{inner}] 没有成员 `{name}`；请使用 `await(任务)` 获取结果"),
            )),
            (other, _) => Err(error(span, format!("类型 {other} 没有成员 `{name}`"))),
        }
    }

    fn check_method_call(
        &mut self,
        object: &mut Expr,
        object_type: Type,
        name: &str,
        args: &mut [Expr],
        span: Span,
    ) -> Result<Type, String> {
        self.uses_http = true;
        if let ExprKind::Name(alias) = &object.kind {
            if self.module_aliases.contains(alias)
                && object.ty == Some(Type::Server)
                && object.binding.is_none()
            {
                // `http.Response(...)` / `http.Request(...)` via a module alias.
                if name == "Response" {
                    return self.check_response_call(args, span);
                }
                if name == "Request" || name == "Server" {
                    return self.check_http_type_call(name, args, span);
                }
                return Err(error(
                    span,
                    format!("模块 `{alias}`（sylva.http）没有成员 `{name}`；可用：Response、Request、Server"),
                ));
            }
        }
        match object_type {
            Type::Request => {
                if !matches!(name, "header" | "get_header") {
                    return Err(error(
                        span,
                        format!("Request 没有方法 `{name}`；可用方法：header(name)、get_header(name) 与成员 method/path/query/body"),
                    ));
                }
                if args.len() != 1 {
                    return Err(error(span, format!("`Request.{name}` 需要恰好 1 个 header 名称参数")));
                }
                self.reject_keyword_arg(&args[0], name)?;
                let actual = self.check_expr(&mut args[0], Some(&Type::String), false)?;
                if actual != Type::String {
                    return Err(error(args[0].span, format!("`Request.{name}` 的头名称必须是 string，收到 {actual}")));
                }
                Ok(Type::String)
            }
            Type::Response => match name {
                "header" => {
                    if args.len() != 1 {
                        return Err(error(span, "`Response.header(name)` 需要恰好 1 个 header 名称参数"));
                    }
                    self.reject_keyword_arg(&args[0], "header")?;
                    let actual = self.check_expr(&mut args[0], Some(&Type::String), false)?;
                    if actual != Type::String {
                        return Err(error(args[0].span, format!("`Response.header` 的名称必须是 string，收到 {actual}")));
                    }
                    Ok(Type::String)
                }
                "set_header" => {
                    if args.len() != 2 {
                        return Err(error(span, "`Response.set_header(name, value)` 需要恰好 2 个 string 参数"));
                    }
                    for arg in args.iter_mut() {
                        self.reject_keyword_arg(arg, "set_header")?;
                        let actual = self.check_expr(arg, Some(&Type::String), false)?;
                        if actual != Type::String {
                            return Err(error(arg.span, format!("`Response.set_header` 的名称和值必须是 string，收到 {actual}")));
                        }
                    }
                    Ok(Type::Void)
                }
                "with_header" => {
                    if args.len() != 2 {
                        return Err(error(span, "`Response.with_header(name, value)` 需要恰好 2 个 string 参数"));
                    }
                    for arg in args.iter_mut() {
                        self.reject_keyword_arg(arg, "with_header")?;
                        let actual = self.check_expr(arg, Some(&Type::String), false)?;
                        if actual != Type::String {
                            return Err(error(arg.span, format!("`Response.with_header` 的名称和值必须是 string，收到 {actual}")));
                        }
                    }
                    Ok(Type::Response)
                }
                other => Err(error(
                    span,
                    format!("Response 没有方法 `{other}`；可用方法：header(name)、set_header(name, value)、with_header(name, value)"),
                )),
            },
            Type::Server => self.check_server_method(name, args, span),
            other => Err(error(
                span,
                format!("类型 {other} 没有方法 `{name}`"),
            )),
        }
    }

    fn check_server_method(
        &mut self,
        name: &str,
        args: &mut [Expr],
        span: Span,
    ) -> Result<Type, String> {
        match name {
            "route" => {
                if args.len() != 3 {
                    return Err(error(
                        span,
                        format!("`server.route(method, path, handler)` 需要恰好 3 个参数，收到 {} 个", args.len()),
                    ));
                }
                for arg in args.iter_mut() {
                    self.reject_keyword_arg(arg, "route")?;
                }
                let method_type = self.check_expr(&mut args[0], Some(&Type::String), false)?;
                if method_type != Type::String {
                    return Err(error(args[0].span, format!("`server.route` 的 method 必须是 string，收到 {method_type}")));
                }
                let path_type = self.check_expr(&mut args[1], Some(&Type::String), false)?;
                if path_type != Type::String {
                    return Err(error(args[1].span, format!("`server.route` 的 path 必须是 string，收到 {path_type}")));
                }
                if let Some(literal) = literal_string(&args[0]) {
                    if http_method_constant(&literal).is_none() {
                        return Err(error(
                            args[0].span,
                            format!("不支持的路由方法 `{literal}`；可用：GET、POST、PUT、DELETE、PATCH、HEAD、OPTIONS"),
                        ));
                    }
                }
                if let Some(literal) = literal_string(&args[1]) {
                    if !literal.starts_with('/') {
                        return Err(error(args[1].span, format!("路由路径 `{literal}` 必须以 `/` 开头")));
                    }
                    if literal.contains('?') || literal.contains('#') || literal.contains(' ') {
                        return Err(error(args[1].span, format!("路由路径 `{literal}` 必须是静态路径，不能包含查询串、片段或空格")));
                    }
                    let existing = self.registered_routes.iter().find(|(m, p)| {
                        m == &method_key(&literal_method(&args[0]).unwrap_or_else(|| literal.clone()))
                            && p == &literal
                    });
                    if let Some((method, path)) = existing {
                        return Err(error(
                            args[1].span,
                            format!("重复注册路由 {method} {path}；同一方法和路径只能注册一个处理器"),
                        ));
                    }
                }
                // Handler: a function name with the exact `(Request) -> Response` signature.
                let ExprKind::Name(handler_name) = &args[2].kind else {
                    return Err(error(
                        args[2].span,
                        "`server.route` 的 handler 必须是已定义的处理器函数名（形如 `def index(req: Request) -> Response`）",
                    ));
                };
                let handler_name = handler_name.clone();
                let Some((params, ret)) = self.functions.get(&handler_name).cloned() else {
                    return Err(error(
                        args[2].span,
                        format!("`server.route` 的处理器 `{handler_name}` 尚未定义为函数"),
                    ));
                };
                if params.len() != 1 || params[0] != Type::Request || ret != Type::Response {
                    return Err(error(
                        args[2].span,
                        format!(
                            "路由处理器 `{handler_name}` 的签名必须是 `(Request) -> Response`，实际为 ({}) -> {ret}",
                            params.iter().map(ToString::to_string).collect::<Vec<_>>().join(", ")
                        ),
                    ));
                }
                args[2].ty = Some(Type::Handler);
                if let (Some(method), Some(path)) = (literal_string(&args[0]), literal_string(&args[1])) {
                    if self.registered_routes.contains(&(method.clone(), path.clone())) {
                        return Err(error(
                            args[1].span,
                            format!("重复注册路由 {method} {path}；同一方法和路径只能注册一个处理器"),
                        ));
                    }
                    self.registered_routes.push((method, path));
                }
                Ok(Type::Void)
            }
            "listen" => {
                if args.len() != 1 {
                    return Err(error(span, format!("`server.listen(address)` 需要恰好 1 个监听地址参数，收到 {} 个", args.len())));
                }
                self.reject_keyword_arg(&args[0], "listen")?;
                let actual = self.check_expr(&mut args[0], Some(&Type::String), false)?;
                if actual != Type::String {
                    return Err(error(args[0].span, format!("`server.listen` 的地址必须是 string，收到 {actual}")));
                }
                if let Some(literal) = literal_string(&args[0]) {
                    if let Err(message) = validate_listen_address(&literal) {
                        return Err(error(args[0].span, message));
                    }
                }
                Ok(Type::Void)
            }
            "shutdown" => {
                if !args.is_empty() {
                    return Err(error(span, "`server.shutdown()` 不接受参数"));
                }
                Ok(Type::Void)
            }
            "reset" => {
                if !args.is_empty() {
                    return Err(error(span, "`server.reset()` 不接受参数"));
                }
                self.registered_routes.clear();
                Ok(Type::Void)
            }
            "debug_exchange" => {
                if args.len() != 1 {
                    return Err(error(span, "`server.debug_exchange(raw_request)` 需要恰好 1 个原始请求 string 参数"));
                }
                self.reject_keyword_arg(&args[0], "debug_exchange")?;
                let actual = self.check_expr(&mut args[0], Some(&Type::String), false)?;
                if actual != Type::String {
                    return Err(error(args[0].span, format!("`server.debug_exchange` 的参数必须是 string，收到 {actual}")));
                }
                Ok(Type::String)
            }
            other => Err(error(
                span,
                format!("Server 没有方法 `{other}`；可用：route、listen、shutdown、reset、debug_exchange"),
            )),
        }
    }

    fn infer_tensor_literal_rows(
        &mut self,
        items: &mut [Expr],
        dtype: &TensorDtype,
    ) -> Result<Vec<usize>, String> {
        if items.is_empty() {
            return Ok(vec![0]);
        }
        let first_is_list = matches!(items[0].kind, ExprKind::TensorLiteral(_));
        if first_is_list {
            let mut child_shape: Option<Vec<usize>> = None;
            for item in items.iter_mut() {
                let ExprKind::TensorLiteral(children) = &mut item.kind else {
                    return Err(error(
                        item.span,
                        "Tensor 字面量每一行的嵌套深度必须一致，不能混合列表与标量",
                    ));
                };
                let shape = self.infer_tensor_literal_rows(children, dtype)?;
                if let Some(expected) = &child_shape {
                    if *expected != shape {
                        return Err(error(
                            item.span,
                            format!(
                                "Tensor 字面量各行形状必须一致：前一行形状为 ({}), 当前行形状为 ({})",
                                expected
                                    .iter()
                                    .map(ToString::to_string)
                                    .collect::<Vec<_>>()
                                    .join(", "),
                                shape
                                    .iter()
                                    .map(ToString::to_string)
                                    .collect::<Vec<_>>()
                                    .join(", ")
                            ),
                        ));
                    }
                } else {
                    child_shape = Some(shape.clone());
                }
                item.ty = Some(Type::Tensor {
                    dtype: dtype.clone(),
                    shape: shape::tensor_shape_from_static(shape),
                });
            }
            let mut outer = vec![items.len()];
            outer.extend(child_shape.unwrap_or_default());
            Ok(outer)
        } else {
            let scalar_type = scalar_type_for_dtype(dtype);
            for item in items.iter_mut() {
                if matches!(item.kind, ExprKind::TensorLiteral(_)) {
                    return Err(error(
                        item.span,
                        "Tensor 字面量每一行的嵌套深度必须一致，不能混合标量与列表",
                    ));
                }
                let actual = self.check_expr(item, Some(&scalar_type), false)?;
                if !actual.is_numeric() || !compatible(&scalar_type, &actual) {
                    return Err(error(
                        item.span,
                        format!(
                            "Tensor 字面量元素必须是可转换为 {scalar_type} 的数值，收到 {actual}"
                        ),
                    ));
                }
            }
            Ok(vec![items.len()])
        }
    }

    fn check_tensor_literal(
        &mut self,
        items: &mut [Expr],
        expected: Option<&Type>,
        span: Span,
    ) -> Result<Type, String> {
        let dtype = expected_tensor_dtype(expected).unwrap_or(TensorDtype::F32);
        let dims = self.infer_tensor_literal_rows(items, &dtype)?;
        let actual_shape = shape::tensor_shape_from_static(dims);
        if let Some(Type::Tensor {
            shape: expected_shape,
            ..
        }) = expected
        {
            if !shape::literal_matches_expected(expected_shape, &actual_shape) {
                return Err(error(
                    span,
                    format!("Tensor 字面量形状 {actual_shape} 与期望形状 {expected_shape} 不匹配"),
                ));
            }
        }
        Ok(Type::Tensor {
            dtype,
            shape: actual_shape,
        })
    }

    fn check_dim_arguments(
        &mut self,
        args: &mut [Expr],
        builtin: &str,
        span: Span,
    ) -> Result<TensorShape, String> {
        if args.is_empty() {
            return Err(error(span, format!("`{builtin}` 至少需要 1 个维度参数")));
        }
        let mut dims = Vec::with_capacity(args.len());
        for arg in args {
            let ty = self.check_expr(arg, Some(&Type::I64), false)?;
            if !compatible(&Type::I64, &ty) {
                return Err(error(
                    arg.span,
                    format!("`{builtin}` 的维度参数必须是可安全提升为 i64 的非负整数，收到 {ty}"),
                ));
            }
            let dim = match signed_integer_literal(arg) {
                Some(result) => {
                    let value = result?;
                    if value < 0 {
                        return Err(error(
                            arg.span,
                            format!("`{builtin}` 的维度不能为负数：{value}"),
                        ));
                    }
                    let value = usize::try_from(value).map_err(|_| {
                        error(arg.span, format!("维度 {value} 超出当前平台可表示范围"))
                    })?;
                    DimSpec::Static(value)
                }
                None => DimSpec::Dynamic,
            };
            dims.push(dim);
        }
        Ok(TensorShape::Known(dims))
    }

    fn check_tensor_builtin(
        &mut self,
        name: &str,
        args: &mut [Expr],
        span: Span,
        expected: Option<&Type>,
    ) -> Result<Type, String> {
        match name {
            "set_seed" => {
                if args.len() != 1 {
                    return Err(error(span, "`set_seed` 需要恰好 1 个整数种子"));
                }
                let arg_type = self.check_expr(&mut args[0], None, false)?;
                if !arg_type.is_integer() {
                    return Err(error(
                        args[0].span,
                        format!("`set_seed` 需要整数种子，收到 {arg_type}"),
                    ));
                }
                Ok(Type::Void)
            }
            "to_f32" | "to_f64" => {
                if args.len() != 1 {
                    return Err(error(
                        span,
                        format!("`{name}` 需要恰好 1 个数值或 Tensor 参数"),
                    ));
                }
                let target_dtype = if name == "to_f32" {
                    TensorDtype::F32
                } else {
                    TensorDtype::F64
                };
                let arg_type = self.check_expr(&mut args[0], None, false)?;
                match arg_type {
                    Type::Tensor { shape, .. } => Ok(Type::Tensor {
                        dtype: target_dtype,
                        shape,
                    }),
                    ty if ty.is_numeric() => Ok(scalar_type_for_dtype(&target_dtype)),
                    other => Err(error(
                        args[0].span,
                        format!("`{name}` 需要数值标量或 Tensor，收到 {other}"),
                    )),
                }
            }
            "zeros" | "ones" | "randn" => {
                if args.is_empty() {
                    return Err(error(span, format!("`{name}` 至少需要 1 个维度参数")));
                }
                let dtype = expected_tensor_dtype(expected).unwrap_or(TensorDtype::F32);
                let shape = self.check_dim_arguments(args, name, span)?;
                Ok(Type::Tensor { dtype, shape })
            }
            "full" => {
                if args.len() < 2 {
                    return Err(error(
                        span,
                        "`full` 需要至少 1 个维度参数和 1 个填充值，例如 `full(2, 3, 7.0)`",
                    ));
                }
                let split = args.len() - 1;
                let (dim_args, fill_args) = args.split_at_mut(split);
                let fill = &mut fill_args[0];
                let dtype = match expected_tensor_dtype(expected) {
                    Some(dtype) => dtype,
                    None => self.infer_fill_tensor_dtype(fill),
                };
                let shape = self.check_dim_arguments(dim_args, name, span)?;
                let scalar_type = scalar_type_for_dtype(&dtype);
                let actual = self.check_expr(fill, Some(&scalar_type), false)?;
                if !actual.is_numeric() || !compatible(&scalar_type, &actual) {
                    return Err(error(
                        fill.span,
                        format!("`full` 的填充值必须可转换为 {scalar_type}，收到 {actual}"),
                    ));
                }
                Ok(Type::Tensor { dtype, shape })
            }
            "reshape" => {
                if args.len() < 2 {
                    return Err(error(
                        span,
                        "`reshape` 需要 1 个 Tensor 和至少 1 个目标维度参数",
                    ));
                }
                let source_hint = tensor_dtype_hint(expected);
                let (source_expr, dim_args) = args.split_first_mut().unwrap();
                let source_type = self.check_expr(source_expr, source_hint.as_ref(), false)?;
                let Type::Tensor {
                    dtype,
                    shape: source_shape,
                } = source_type
                else {
                    return Err(error(
                        source_expr.span,
                        format!("`reshape` 的第一个参数必须是 Tensor，收到 {source_type}"),
                    ));
                };
                let target_shape = self.check_dim_arguments(dim_args, name, span)?;
                shape::validate_reshape(&source_shape, &target_shape)
                    .map_err(|err| error(span, err.to_string()))?;
                Ok(Type::Tensor {
                    dtype,
                    shape: target_shape,
                })
            }
            "sum" | "mean" => {
                if args.len() != 1 {
                    return Err(error(span, format!("`{name}` 需要恰好 1 个 Tensor 参数")));
                }
                let hint = match expected {
                    Some(Type::F32) => Some(Type::Tensor {
                        dtype: TensorDtype::F32,
                        shape: TensorShape::DynamicAny,
                    }),
                    Some(Type::F64) => Some(Type::Tensor {
                        dtype: TensorDtype::F64,
                        shape: TensorShape::DynamicAny,
                    }),
                    _ => None,
                };
                let arg_type = self.check_expr(&mut args[0], hint.as_ref(), false)?;
                let Type::Tensor { dtype, .. } = arg_type else {
                    return Err(error(
                        args[0].span,
                        format!("`{name}` 需要 Tensor 参数，收到 {arg_type}"),
                    ));
                };
                Ok(scalar_type_for_dtype(&dtype))
            }
            "relu" | "silu" | "softmax" | "abs" | "sqrt" | "exp" | "log" | "sigmoid" | "tanh" => {
                if args.len() != 1 {
                    return Err(error(span, format!("`{name}` 需要恰好 1 个 Tensor 参数")));
                }
                let hint = tensor_dtype_hint(expected);
                let arg_type = self.check_expr(&mut args[0], hint.as_ref(), false)?;
                let Type::Tensor { dtype, shape } = arg_type else {
                    return Err(error(
                        args[0].span,
                        format!("`{name}` 需要 Tensor 参数，收到 {arg_type}"),
                    ));
                };
                if name == "softmax" {
                    if let TensorShape::Known(dims) = &shape {
                        if dims.is_empty() {
                            return Err(error(args[0].span, "`softmax` 需要至少 1 维的 Tensor"));
                        }
                    }
                }
                Ok(Type::Tensor { dtype, shape })
            }
            _ => Err(error(span, format!("内部错误：未知 Tensor 内建 `{name}`"))),
        }
    }

    fn infer_fill_tensor_dtype(&self, fill: &Expr) -> TensorDtype {
        match &fill.kind {
            ExprKind::Name(name) => {
                if let Some(binding) = self.lookup(name) {
                    match binding.ty {
                        Type::F64 => return TensorDtype::F64,
                        Type::F32 => return TensorDtype::F32,
                        _ => {}
                    }
                }
            }
            ExprKind::Unary { value, .. } => return self.infer_fill_tensor_dtype(value),
            _ => {}
        }
        TensorDtype::F32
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
            let hint = tensor_matmul_dtype_hint(expected);
            let left_inferable = is_dtype_inferable_tensor_expr(left);
            let right_inferable = is_dtype_inferable_tensor_expr(right);
            let (left_type, right_type) = if left_inferable && !right_inferable {
                let right_type = self.check_expr(right, hint.as_ref(), false)?;
                let inferred = if right_type.is_tensor() {
                    tensor_dtype_hint(Some(&right_type))
                } else {
                    hint.clone()
                };
                let left_type = self.check_expr(left, inferred.as_ref(), false)?;
                (left_type, right_type)
            } else if !left_inferable && right_inferable {
                let left_type = self.check_expr(left, hint.as_ref(), false)?;
                let inferred = if left_type.is_tensor() {
                    tensor_dtype_hint(Some(&left_type))
                } else {
                    hint.clone()
                };
                let right_type = self.check_expr(right, inferred.as_ref(), false)?;
                (left_type, right_type)
            } else {
                let left_type = self.check_expr(left, hint.as_ref(), false)?;
                let right_type = self.check_expr(right, hint.as_ref(), false)?;
                (left_type, right_type)
            };
            return self.finish_tensor_matmul(&left_type, &right_type, span);
        }
        let left_literal = is_numeric_literal(left);
        let right_literal = is_numeric_literal(right);
        let left_inferable_tensor = is_dtype_inferable_tensor_expr(left);
        let right_inferable_tensor = is_dtype_inferable_tensor_expr(right);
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
            let right_type = self.check_expr(right, expected, false)?;
            let left_type = if right_type.is_numeric() {
                self.check_expr(left, Some(&right_type), false)?
            } else {
                self.check_expr(left, expected, false)?
            };
            (left_type, right_type)
        } else if right_literal {
            let left_type = self.check_expr(left, expected, false)?;
            let right_type = if left_type.is_numeric() {
                self.check_expr(right, Some(&left_type), false)?
            } else {
                self.check_expr(right, expected, false)?
            };
            (left_type, right_type)
        } else if left_inferable_tensor && !right_inferable_tensor {
            let right_type = self.check_expr(right, None, false)?;
            let hint = if right_type.is_tensor() {
                tensor_dtype_hint(Some(&right_type))
            } else {
                tensor_dtype_hint(expected)
            };
            let left_type = self.check_expr(left, hint.as_ref(), false)?;
            (left_type, right_type)
        } else if !left_inferable_tensor && right_inferable_tensor {
            let left_type = self.check_expr(left, None, false)?;
            let hint = if left_type.is_tensor() {
                tensor_dtype_hint(Some(&left_type))
            } else {
                tensor_dtype_hint(expected)
            };
            let right_type = self.check_expr(right, hint.as_ref(), false)?;
            (left_type, right_type)
        } else {
            let hint = tensor_dtype_hint(expected);
            let left_type = self.check_expr(left, hint.as_ref(), false)?;
            let right_type = self.check_expr(right, hint.as_ref(), false)?;
            (left_type, right_type)
        };

        if matches!(op, "==" | "!=" | "<" | "<=" | ">" | ">=") {
            return check_comparison(op, &left_type, &right_type, span);
        }
        if !matches!(op, "+" | "-" | "*" | "/" | "//" | "%") {
            return Err(error(span, format!("不支持的运算符 `{op}`")));
        }
        if left_type.is_tensor() || right_type.is_tensor() {
            if matches!(op, "//" | "%") {
                return Err(error(
                    span,
                    format!("Tensor 不支持 `{op}`；请使用逐元素 `+ - * /` 或矩阵乘 `@`"),
                ));
            }
            let (left_type, right_type) = if left_type.is_tensor() && !right_type.is_tensor() {
                let right_type = self.check_scalar_for_tensor(right, &left_type, span)?;
                (left_type, right_type)
            } else if right_type.is_tensor() && !left_type.is_tensor() {
                let left_type = self.check_scalar_for_tensor(left, &right_type, span)?;
                (left_type, right_type)
            } else {
                (left_type, right_type)
            };
            return self.finish_tensor_arithmetic(op, &left_type, &right_type, span);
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

    fn check_scalar_for_tensor(
        &mut self,
        expression: &mut Expr,
        tensor_type: &Type,
        span: Span,
    ) -> Result<Type, String> {
        let Type::Tensor { dtype, .. } = tensor_type else {
            return Err(error(span, "内部错误：expected Tensor type"));
        };
        let scalar_type = scalar_type_for_dtype(dtype);
        let actual = self.check_expr(expression, Some(&scalar_type), false)?;
        if actual.is_tensor() || !actual.is_numeric() || !compatible(&scalar_type, &actual) {
            return Err(error(
                expression.span,
                format!("Tensor 与标量运算要求标量可转换为 {scalar_type}，收到 {actual}"),
            ));
        }
        Ok(actual)
    }

    fn finish_tensor_arithmetic(
        &self,
        op: &str,
        left_type: &Type,
        right_type: &Type,
        span: Span,
    ) -> Result<Type, String> {
        match (left_type, right_type) {
            (
                Type::Tensor {
                    dtype: left_dtype,
                    shape: left_shape,
                },
                Type::Tensor {
                    dtype: right_dtype,
                    shape: right_shape,
                },
            ) => {
                if left_dtype != right_dtype {
                    return Err(error(
                        span,
                        format!(
                            "Tensor `{op}` 两侧元素类型必须一致：左侧为 {left_dtype}，右侧为 {right_dtype}"
                        ),
                    ));
                }
                let result_shape = shape::broadcast_shape(left_shape, right_shape)
                    .map_err(|err| error(span, format!("Tensor `{op}` 形状错误：{err}")))?;
                Ok(Type::Tensor {
                    dtype: left_dtype.clone(),
                    shape: result_shape,
                })
            }
            (Type::Tensor { dtype, shape }, scalar) if scalar.is_numeric() => {
                let scalar_type = scalar_type_for_dtype(dtype);
                if !compatible(&scalar_type, scalar) {
                    return Err(error(
                        span,
                        format!(
                            "Tensor `{op}` 的标量操作数需要可转换为 {scalar_type}，收到 {scalar}"
                        ),
                    ));
                }
                Ok(Type::Tensor {
                    dtype: dtype.clone(),
                    shape: shape.clone(),
                })
            }
            (scalar, Type::Tensor { dtype, shape }) if scalar.is_numeric() => {
                let scalar_type = scalar_type_for_dtype(dtype);
                if !compatible(&scalar_type, scalar) {
                    return Err(error(
                        span,
                        format!(
                            "Tensor `{op}` 的标量操作数需要可转换为 {scalar_type}，收到 {scalar}"
                        ),
                    ));
                }
                Ok(Type::Tensor {
                    dtype: dtype.clone(),
                    shape: shape.clone(),
                })
            }
            _ => Err(error(
                span,
                format!(
                    "运算符 `{op}` 不能用于 {left_type} 与 {right_type}；Tensor 运算要求两侧为同 dtype Tensor 或一侧为兼容数值标量"
                ),
            )),
        }
    }

    fn finish_tensor_matmul(
        &self,
        left_type: &Type,
        right_type: &Type,
        span: Span,
    ) -> Result<Type, String> {
        match (left_type, right_type) {
            (
                Type::Tensor {
                    dtype: left_dtype,
                    shape: left_shape,
                },
                Type::Tensor {
                    dtype: right_dtype,
                    shape: right_shape,
                },
            ) => {
                if left_dtype != right_dtype {
                    return Err(error(
                        span,
                        format!(
                            "矩阵乘法 `@` 两侧元素类型必须一致：左侧为 {left_dtype}，右侧为 {right_dtype}"
                        ),
                    ));
                }
                let result = shape::matmul_shape(left_shape, right_shape)
                    .map_err(|err| error(span, err.to_string()))?;
                Ok(match result {
                    shape::MatmulShape::Scalar => scalar_type_for_dtype(left_dtype),
                    shape::MatmulShape::Tensor(result_shape) => Type::Tensor {
                        dtype: left_dtype.clone(),
                        shape: result_shape,
                    },
                })
            }
            _ => Err(error(
                span,
                format!("矩阵乘法 `@` 需要两侧都是 Tensor，收到 {left_type} 与 {right_type}"),
            )),
        }
    }

    fn check_ref_argument(
        &mut self,
        argument: &mut Expr,
        param: &Type,
        function: &str,
        index: usize,
        shape_bindings: &mut HashMap<String, DimSpec>,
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
        let actual = self.check_expr(argument, None, true)?;
        let Type::Ref {
            mutable: actual_mutable,
            inner: actual_inner,
        } = &actual
        else {
            return Err(error(
                argument.span,
                format!(
                    "函数 `{function}` 的第 {} 个参数需要 {param}，收到 {actual}",
                    index + 1
                ),
            ));
        };
        if *param_mutable && !*actual_mutable {
            return Err(error(
                argument.span,
                format!(
                    "函数 `{function}` 的第 {} 个参数需要可变引用 {param}，收到共享引用 {actual}",
                    index + 1
                ),
            ));
        }
        match (param_inner.as_ref(), actual_inner.as_ref()) {
            (
                Type::Tensor {
                    dtype: param_dtype,
                    shape: param_shape,
                    ..
                },
                Type::Tensor {
                    dtype: actual_dtype,
                    shape: actual_shape,
                },
            ) => {
                if param_dtype != actual_dtype {
                    return Err(error(
                        argument.span,
                        format!(
                            "函数 `{function}` 的第 {} 个参数需要 {param}，但 Tensor 元素类型为 {actual_dtype}",
                            index + 1
                        ),
                    ));
                }
                shape::bind_signature_shape(param_shape, actual_shape, shape_bindings).map_err(
                    |err| {
                        error(
                            argument.span,
                            format!(
                                "函数 `{function}` 的第 {} 个参数 {param} 形状不匹配：{err}",
                                index + 1
                            ),
                        )
                    },
                )?;
            }
            (expected, received) if expected != received => {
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
            _ => {}
        }
        Ok(())
    }
}

pub fn is_tensor_builtin(name: &str) -> bool {
    matches!(
        name,
        "zeros"
            | "ones"
            | "randn"
            | "full"
            | "reshape"
            | "sum"
            | "mean"
            | "relu"
            | "silu"
            | "softmax"
            | "abs"
            | "sqrt"
            | "exp"
            | "log"
            | "sigmoid"
            | "tanh"
            | "to_f32"
            | "to_f64"
            | "set_seed"
    )
}

pub fn is_builtin_function(name: &str) -> bool {
    name == "print" || is_tensor_builtin(name)
}

fn is_dtype_inferable_tensor_expr(expression: &Expr) -> bool {
    match &expression.kind {
        ExprKind::TensorLiteral(_) | ExprKind::Transpose { .. } => true,
        ExprKind::Unary { value, .. } => is_dtype_inferable_tensor_expr(value),
        ExprKind::Call { name, .. } => matches!(
            name.as_str(),
            "zeros"
                | "ones"
                | "randn"
                | "full"
                | "reshape"
                | "relu"
                | "silu"
                | "softmax"
                | "abs"
                | "sqrt"
                | "exp"
                | "log"
                | "sigmoid"
                | "tanh"
        ),
        _ => false,
    }
}

fn expected_tensor_dtype(expected: Option<&Type>) -> Option<TensorDtype> {
    match expected {
        Some(Type::Tensor { dtype, .. }) => Some(dtype.clone()),
        _ => None,
    }
}

fn tensor_dtype_hint(expected: Option<&Type>) -> Option<Type> {
    expected_tensor_dtype(expected).map(|dtype| Type::Tensor {
        dtype,
        shape: TensorShape::DynamicAny,
    })
}

fn tensor_matmul_dtype_hint(expected: Option<&Type>) -> Option<Type> {
    let dtype = match expected {
        Some(Type::Tensor { dtype, .. }) => dtype.clone(),
        Some(Type::F32) => TensorDtype::F32,
        Some(Type::F64) => TensorDtype::F64,
        _ => return None,
    };
    Some(Type::Tensor {
        dtype,
        shape: TensorShape::DynamicAny,
    })
}

fn scalar_type_for_dtype(dtype: &TensorDtype) -> Type {
    match dtype {
        TensorDtype::F32 => Type::F32,
        TensorDtype::F64 => Type::F64,
    }
}

fn collect_type_symbols(ty: &Type, symbols: &mut HashSet<String>) {
    match ty {
        Type::Tensor { shape, .. } => shape::collect_shape_symbols(shape, symbols),
        Type::Ref { inner, .. } => collect_type_symbols(inner, symbols),
        _ => {}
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
        // An expression of type `never` (for example `raise("...")`) diverges:
        // every path through it leaves the function normally (by failing the
        // current task) instead of falling through without a return value.
        Stmt::Expr(expression) => expression.ty == Some(Type::Never),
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

/// Collects variable names referenced inside a `spawn(...)` expression.
fn collect_spawn_captures(expression: &Expr, out: &mut Vec<String>) {
    match &expression.kind {
        ExprKind::Name(name) => out.push(name.clone()),
        ExprKind::Unary { value, .. }
        | ExprKind::Ref { value, .. }
        | ExprKind::Deref { value }
        | ExprKind::Transpose { value }
        | ExprKind::Arg { value, .. }
        | ExprKind::Member { object: value, .. } => collect_spawn_captures(value, out),
        ExprKind::Binary { left, right, .. } => {
            collect_spawn_captures(left, out);
            collect_spawn_captures(right, out);
        }
        ExprKind::TensorLiteral(items) => {
            for item in items {
                collect_spawn_captures(item, out);
            }
        }
        ExprKind::MethodCall { object, args, .. } => {
            collect_spawn_captures(object, out);
            for arg in args {
                collect_spawn_captures(arg, out);
            }
        }
        ExprKind::FString(parts) => {
            for part in parts {
                if let FStringPart::Value(value) = part {
                    collect_spawn_captures(value, out);
                }
            }
        }
        ExprKind::Call { args, .. } => {
            for arg in args {
                collect_spawn_captures(arg, out);
            }
        }
        ExprKind::Int(_) | ExprKind::Float(_) | ExprKind::Bool(_) | ExprKind::String(_) => {}
    }
}

fn error(span: Span, message: impl AsRef<str>) -> String {
    format!("{}:{}: {}", span.line, span.column, message.as_ref())
}

/// Pre-scans top-level `sylva.http` imports. Functions are type-checked before
/// top-level statements execute, so names and aliases introduced by imports
/// must be known up front: `Request`/`Response`/`Server` type names, module
/// aliases from `import sylva.http as alias`, and `server` singleton aliases.
fn prescan_http_imports(
    statements: &[Stmt],
    signature_types: &mut HashSet<String>,
    module_aliases: &mut HashSet<String>,
    server_singletons: &mut HashSet<String>,
) {
    for statement in statements {
        let Stmt::Import { module, names, .. } = statement else {
            continue;
        };
        if module != "sylva.http" {
            continue;
        }
        if names.is_empty() {
            // Plain `import sylva.http`: brings the type names into scope.
            signature_types.extend(["Request", "Response", "Server"].map(str::to_string));
            continue;
        }
        if names.len() == 1 && names[0].0.starts_with("import:") {
            // `import sylva.http as alias`: the alias is a namespace, not a
            // value; its HTTP members are resolved syntactically. Registering
            // it up front lets function bodies (checked before top-level
            // statements) use `alias.Response`, `alias.server.route`, ... .
            if let Some(alias) = &names[0].1 {
                if !is_reserved_binding(alias) {
                    module_aliases.insert(alias.clone());
                    signature_types.extend(["Request", "Response", "Server"].map(str::to_string));
                }
            }
            continue;
        }
        for (name, alias) in names {
            let local = alias.clone().unwrap_or_else(|| name.clone());
            match name.as_str() {
                "Request" => {
                    signature_types.insert("Request".into());
                    if let Some(alias) = alias {
                        signature_types.insert(format!("Request as {alias}"));
                    }
                    let _ = local;
                }
                "Response" => {
                    signature_types.insert("Response".into());
                    if let Some(alias) = alias {
                        signature_types.insert(format!("Response as {alias}"));
                    }
                }
                "Server" => {
                    signature_types.insert("Server".into());
                    if let Some(alias) = alias {
                        signature_types.insert(format!("Server as {alias}"));
                    }
                }
                "server" => {
                    signature_types.insert("server".into());
                    signature_types.insert("Server".into());
                    server_singletons.insert(local);
                }
                _ => {}
            }
        }
    }
}

/// Matches an expression that is *syntactically* a module alias name
/// (`import sylva.http as http`), without consulting the lexical scope.
fn direct_module_alias(object: &Expr, module_aliases: &HashSet<String>) -> Option<String> {
    let ExprKind::Name(name) = &object.kind else {
        return None;
    };
    if module_aliases.contains(name) {
        Some(name.clone())
    } else {
        None
    }
}

/// Returns a targeted diagnostic for handle-like types that have no textual
/// representation and therefore cannot be passed to `print` or interpolated in
/// an f-string (which would otherwise fail in the generated Rust code).
fn unprintable_value_hint(ty: &Type) -> Option<String> {
    match ty {
        Type::Task { inner } => Some(format!(
            "print 不能输出任务句柄 Task[{inner}]；请先用 `await(task)` 取回结果再打印"
        )),
        Type::Request => Some(
            "print 不能输出 Request 对象；请打印它的字段或访问器（如 req.method、req.path、req.body）"
                .into(),
        ),
        Type::Response => Some(
            "print 不能输出 Response 对象；请打印它的字段（如 resp.status、resp.body、resp.body_hex）"
                .into(),
        ),
        Type::Server => Some(
            "print 不能输出 server 服务器对象；可打印 server.routes、server.max_body 等属性".into(),
        ),
        _ => None,
    }
}

fn is_reserved_binding(name: &str) -> bool {
    matches!(
        name,
        "def"
            | "return"
            | "let"
            | "mut"
            | "for"
            | "while"
            | "if"
            | "elif"
            | "else"
            | "break"
            | "continue"
            | "in"
            | "range"
            | "true"
            | "false"
            | "and"
            | "or"
            | "not"
            | "import"
            | "from"
            | "as"
            | "await"
            | "async"
            | "spawn"
            | "print"
    )
}

fn literal_string(expression: &Expr) -> Option<String> {
    if let ExprKind::String(value) = &expression.kind {
        return Some(value.clone());
    }
    None
}

fn literal_method(expression: &Expr) -> Option<String> {
    literal_string(expression).and_then(|text| http_method_constant(&text))
}

fn http_method_constant(name: &str) -> Option<String> {
    let upper = name.to_ascii_uppercase();
    if matches!(
        upper.as_str(),
        "GET" | "POST" | "PUT" | "DELETE" | "PATCH" | "HEAD" | "OPTIONS"
    ) && upper == name
    {
        Some(upper)
    } else {
        None
    }
}

fn method_key(method: &str) -> String {
    method.to_string()
}

/// Static validation for `server.listen("ip:port")` literals, mirroring the
/// runtime address parser so obvious mistakes are caught by `sylva check`.
fn validate_listen_address(address: &str) -> Result<(), String> {
    let Some((host, port_text)) = address.rsplit_once(':') else {
        return Err(format!(
            "监听地址 `{address}` 格式无效；应为 IPv4:端口，例如 127.0.0.1:8080"
        ));
    };
    if host.starts_with('[') || host.contains(':') {
        return Err(format!(
            "监听地址 `{address}` 使用 IPv6；v0.3 的 sylva.http 仅支持 IPv4 地址"
        ));
    }
    if host.is_empty() {
        return Err(format!("监听地址 `{address}` 缺少主机部分"));
    }
    if !host.eq_ignore_ascii_case("localhost") {
        let parts: Vec<&str> = host.split('.').collect();
        if parts.len() != 4 {
            return Err(format!(
                "监听地址 `{address}` 的主机 `{host}` 不是点分十进制 IPv4 地址"
            ));
        }
        for part in parts {
            if part.is_empty()
                || part.len() > 3
                || !part.bytes().all(|byte| byte.is_ascii_digit())
                || part.parse::<u16>().map_or(true, |value| value > 255)
            {
                return Err(format!("监听地址 `{address}` 的 IPv4 段 `{part}` 无效"));
            }
        }
    }
    if port_text.is_empty() || port_text.len() > 5 || !port_text.bytes().all(|b| b.is_ascii_digit())
    {
        return Err(format!("监听地址 `{address}` 的端口 `{port_text}` 无效"));
    }
    let port: u32 = port_text
        .parse()
        .map_err(|_| format!("监听地址 `{address}` 的端口无效"))?;
    if port == 0 || port > 65535 {
        return Err(format!("监听地址 `{address}` 的端口超出 1..65535"));
    }
    Ok(())
}
