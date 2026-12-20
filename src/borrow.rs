use crate::ast::{AssignTarget, Expr, ExprKind, FStringPart, Span, Stmt, Type, VarId};
use crate::semantic::CheckedProgram;
use std::collections::{HashMap, HashSet};

type NodeId = usize;

#[derive(Default)]
struct FlowNode {
    uses: HashSet<VarId>,
    defs: HashSet<VarId>,
    succ: Vec<NodeId>,
}

struct FlowGraph {
    nodes: Vec<FlowNode>,
    stmt_nodes: HashMap<usize, NodeId>,
    live_in: Vec<HashSet<VarId>>,
}

#[derive(Clone, Copy)]
struct LoopTargets {
    break_to: NodeId,
    continue_to: NodeId,
}

pub fn check(checked: &CheckedProgram) -> Result<(), String> {
    let ref_ids: HashSet<VarId> = checked
        .bindings
        .iter()
        .filter(|(_, info)| info.ty.is_reference())
        .map(|(id, _)| *id)
        .collect();
    for function in &checked.program.functions {
        check_region(checked, &ref_ids, &function.body, &function.params)?;
    }
    check_region(checked, &ref_ids, &checked.program.statements, &[])?;
    Ok(())
}

fn check_region(
    checked: &CheckedProgram,
    ref_ids: &HashSet<VarId>,
    statements: &[Stmt],
    params: &[crate::ast::Param],
) -> Result<(), String> {
    let graph = FlowGraph::build(statements, ref_ids);
    let mut checker = BorrowChecker::new(checked, params);
    checker.check_sequence(statements, &graph)
}

impl FlowGraph {
    fn build(statements: &[Stmt], ref_ids: &HashSet<VarId>) -> Self {
        let mut builder = FlowBuilder {
            nodes: vec![FlowNode::default()],
            stmt_nodes: HashMap::new(),
            ref_ids,
        };
        let _entry = builder.build_sequence(statements, 0, None);
        let mut graph = FlowGraph {
            nodes: builder.nodes,
            stmt_nodes: builder.stmt_nodes,
            live_in: Vec::new(),
        };
        graph.compute_liveness();
        graph
    }

    fn compute_liveness(&mut self) {
        let count = self.nodes.len();
        let mut live_in = vec![HashSet::new(); count];
        loop {
            let mut changed = false;
            for node_id in 0..count {
                let mut live_out = HashSet::new();
                for successor in &self.nodes[node_id].succ {
                    live_out.extend(live_in[*successor].iter().copied());
                }
                let mut input = live_out;
                for def in &self.nodes[node_id].defs {
                    input.remove(def);
                }
                input.extend(self.nodes[node_id].uses.iter().copied());
                if input != live_in[node_id] {
                    live_in[node_id] = input;
                    changed = true;
                }
            }
            if !changed {
                break;
            }
        }
        self.live_in = live_in;
    }
}

struct FlowBuilder<'a> {
    nodes: Vec<FlowNode>,
    stmt_nodes: HashMap<usize, NodeId>,
    ref_ids: &'a HashSet<VarId>,
}

impl FlowBuilder<'_> {
    fn build_sequence(
        &mut self,
        statements: &[Stmt],
        continuation: NodeId,
        loops: Option<LoopTargets>,
    ) -> NodeId {
        let mut next = continuation;
        for statement in statements.iter().rev() {
            next = self.build_statement(statement, next, loops);
        }
        next
    }

    fn build_statement(
        &mut self,
        statement: &Stmt,
        after: NodeId,
        loops: Option<LoopTargets>,
    ) -> NodeId {
        let key = statement as *const Stmt as usize;
        match statement {
            Stmt::Let { value, binding, .. } => {
                let mut uses = HashSet::new();
                collect_expr_uses(value, self.ref_ids, &mut uses);
                let mut defs = HashSet::new();
                if self.ref_ids.contains(binding) {
                    defs.insert(*binding);
                }
                let id = self.push_node(FlowNode {
                    uses,
                    defs,
                    succ: vec![after],
                });
                self.stmt_nodes.insert(key, id);
                id
            }
            Stmt::Assign { target, value, .. } => {
                let mut uses = HashSet::new();
                collect_expr_uses(value, self.ref_ids, &mut uses);
                if let AssignTarget::Deref(inner) = target {
                    collect_expr_uses(inner, self.ref_ids, &mut uses);
                }
                let id = self.push_node(FlowNode {
                    uses,
                    succ: vec![after],
                    ..FlowNode::default()
                });
                self.stmt_nodes.insert(key, id);
                id
            }
            Stmt::Expr(expr) => {
                let mut uses = HashSet::new();
                collect_expr_uses(expr, self.ref_ids, &mut uses);
                let id = self.push_node(FlowNode {
                    uses,
                    succ: vec![after],
                    ..FlowNode::default()
                });
                self.stmt_nodes.insert(key, id);
                id
            }
            Stmt::Return(value, _) => {
                let mut uses = HashSet::new();
                if let Some(value) = value {
                    collect_expr_uses(value, self.ref_ids, &mut uses);
                }
                let id = self.push_node(FlowNode {
                    uses,
                    succ: Vec::new(),
                    ..FlowNode::default()
                });
                self.stmt_nodes.insert(key, id);
                id
            }
            Stmt::If {
                branches,
                otherwise,
            } => {
                let mut uses = HashSet::new();
                for (condition, _) in branches {
                    collect_expr_uses(condition, self.ref_ids, &mut uses);
                }
                let id = self.push_node(FlowNode {
                    uses,
                    succ: Vec::new(),
                    ..FlowNode::default()
                });
                self.stmt_nodes.insert(key, id);
                let mut entries = Vec::new();
                for (_, body) in branches {
                    entries.push(self.build_sequence(body, after, loops));
                }
                if let Some(body) = otherwise {
                    entries.push(self.build_sequence(body, after, loops));
                } else {
                    entries.push(after);
                }
                self.nodes[id].succ = entries;
                id
            }
            Stmt::While { condition, body } => {
                let mut uses = HashSet::new();
                collect_expr_uses(condition, self.ref_ids, &mut uses);
                let id = self.push_node(FlowNode {
                    uses,
                    succ: Vec::new(),
                    ..FlowNode::default()
                });
                self.stmt_nodes.insert(key, id);
                let targets = LoopTargets {
                    break_to: after,
                    continue_to: id,
                };
                let body_entry = self.build_sequence(body, id, Some(targets));
                self.nodes[id].succ = vec![body_entry, after];
                id
            }
            Stmt::ForRange {
                start,
                end,
                step,
                body,
                ..
            } => {
                let mut uses = HashSet::new();
                collect_expr_uses(start, self.ref_ids, &mut uses);
                collect_expr_uses(end, self.ref_ids, &mut uses);
                if let Some(step) = step {
                    collect_expr_uses(step, self.ref_ids, &mut uses);
                }
                let id = self.push_node(FlowNode {
                    uses,
                    succ: Vec::new(),
                    ..FlowNode::default()
                });
                self.stmt_nodes.insert(key, id);
                let targets = LoopTargets {
                    break_to: after,
                    continue_to: id,
                };
                let body_entry = self.build_sequence(body, id, Some(targets));
                self.nodes[id].succ = vec![body_entry, after];
                id
            }
            Stmt::Import { .. } => {
                let id = self.push_node(FlowNode {
                    succ: vec![after],
                    ..FlowNode::default()
                });
                self.stmt_nodes.insert(key, id);
                id
            }
            Stmt::Break(_) => {
                let id = self.push_node(FlowNode {
                    succ: loops
                        .map(|targets| vec![targets.break_to])
                        .unwrap_or_default(),
                    ..FlowNode::default()
                });
                self.stmt_nodes.insert(key, id);
                id
            }
            Stmt::Continue(_) => {
                let id = self.push_node(FlowNode {
                    succ: loops
                        .map(|targets| vec![targets.continue_to])
                        .unwrap_or_default(),
                    ..FlowNode::default()
                });
                self.stmt_nodes.insert(key, id);
                id
            }
        }
    }

    fn push_node(&mut self, node: FlowNode) -> NodeId {
        let id = self.nodes.len();
        self.nodes.push(node);
        id
    }
}

fn collect_expr_uses(expression: &Expr, ref_ids: &HashSet<VarId>, uses: &mut HashSet<VarId>) {
    match &expression.kind {
        ExprKind::Name(_) => {
            if let Some(binding) = expression.binding {
                if ref_ids.contains(&binding) {
                    uses.insert(binding);
                }
            }
        }
        ExprKind::Unary { value, .. }
        | ExprKind::Ref { value, .. }
        | ExprKind::Deref { value }
        | ExprKind::Transpose { value } => collect_expr_uses(value, ref_ids, uses),
        ExprKind::TensorLiteral(items) => {
            for item in items {
                collect_expr_uses(item, ref_ids, uses);
            }
        }
        ExprKind::Binary { left, right, .. } => {
            collect_expr_uses(left, ref_ids, uses);
            collect_expr_uses(right, ref_ids, uses);
        }
        ExprKind::Call { args, .. } => {
            for arg in args {
                collect_expr_uses(arg, ref_ids, uses);
            }
        }
        ExprKind::FString(parts) => {
            for part in parts {
                if let FStringPart::Value(value) = part {
                    collect_expr_uses(value, ref_ids, uses);
                }
            }
        }
        ExprKind::Arg { value, .. } => collect_expr_uses(value, ref_ids, uses),
        ExprKind::Member { object, .. } => collect_expr_uses(object, ref_ids, uses),
        ExprKind::MethodCall { object, args, .. } => {
            collect_expr_uses(object, ref_ids, uses);
            for arg in args {
                collect_expr_uses(arg, ref_ids, uses);
            }
        }
        ExprKind::Int(_) | ExprKind::Float(_) | ExprKind::Bool(_) | ExprKind::String(_) => {}
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Place {
    Local(VarId),
    External(VarId),
}

impl Place {
    fn binding(self) -> VarId {
        match self {
            Self::Local(id) | Self::External(id) => id,
        }
    }
}

#[derive(Clone)]
struct Origin {
    place: Place,
    mutable: bool,
    span: Span,
}

#[derive(Clone)]
struct Borrow {
    place: Place,
    mutable: bool,
    owner: Option<VarId>,
    span: Span,
}

#[derive(Clone, Copy)]
enum Access {
    Read,
    Write,
    BorrowShared,
    BorrowMut,
}

impl Access {
    fn verb(self) -> &'static str {
        match self {
            Self::Read => "读取",
            Self::Write => "修改",
            Self::BorrowShared => "共享借用",
            Self::BorrowMut => "再次可变借用",
        }
    }
}

struct BorrowChecker<'a> {
    checked: &'a CheckedProgram,
    origins: HashMap<VarId, Origin>,
}

impl<'a> BorrowChecker<'a> {
    fn new(checked: &'a CheckedProgram, params: &[crate::ast::Param]) -> Self {
        let mut origins = HashMap::new();
        for param in params {
            let Some(info) = checked.bindings.get(&param.binding) else {
                continue;
            };
            if let Type::Ref { mutable, .. } = &info.ty {
                origins.insert(
                    param.binding,
                    Origin {
                        place: Place::External(param.binding),
                        mutable: *mutable,
                        span: param.span,
                    },
                );
            }
        }
        Self { checked, origins }
    }

    fn check_sequence(&mut self, statements: &[Stmt], graph: &FlowGraph) -> Result<(), String> {
        for statement in statements {
            self.check_statement(statement, graph)?;
        }
        Ok(())
    }

    fn node_for(&self, statement: &Stmt, graph: &FlowGraph) -> Result<NodeId, String> {
        let key = statement as *const Stmt as usize;
        graph
            .stmt_nodes
            .get(&key)
            .copied()
            .ok_or_else(|| "内部错误：借用分析找不到语句控制流节点".to_string())
    }

    fn active_for(&self, node: NodeId, graph: &FlowGraph) -> Vec<Borrow> {
        let mut active = Vec::new();
        for id in &graph.live_in[node] {
            if let Some(origin) = self.origins.get(id) {
                active.push(Borrow {
                    place: origin.place,
                    mutable: origin.mutable,
                    owner: Some(*id),
                    span: origin.span,
                });
            }
        }
        active
    }

    fn check_statement(&mut self, statement: &Stmt, graph: &FlowGraph) -> Result<(), String> {
        let node = self.node_for(statement, graph)?;
        let active = self.active_for(node, graph);
        match statement {
            Stmt::Let {
                binding,
                value,
                span,
                ..
            } => {
                if let ExprKind::Ref { value: operand, .. } = &value.kind {
                    let Some(Type::Ref { mutable, .. }) = &value.ty else {
                        return Err(error(*span, "内部错误：引用初始化缺少引用类型"));
                    };
                    let effective_mutable = *mutable;
                    let Some(target_id) = operand.binding else {
                        return Err(error(*span, "内部错误：借用目标没有绑定标识"));
                    };
                    let access = if effective_mutable {
                        Access::BorrowMut
                    } else {
                        Access::BorrowShared
                    };
                    let temps = Vec::new();
                    self.check_access(
                        Place::Local(target_id),
                        access,
                        None,
                        &active,
                        &temps,
                        *span,
                    )?;
                    self.origins.insert(
                        *binding,
                        Origin {
                            place: Place::Local(target_id),
                            mutable: effective_mutable,
                            span: *span,
                        },
                    );
                } else {
                    let mut temps = Vec::new();
                    self.check_expr(value, &active, &mut temps)?;
                }
            }
            Stmt::Assign {
                target,
                value,
                span,
                ..
            } => {
                let mut temps = Vec::new();
                self.check_expr(value, &active, &mut temps)?;
                match target {
                    AssignTarget::Name { binding, .. } => {
                        self.check_access(
                            Place::Local(*binding),
                            Access::Write,
                            None,
                            &active,
                            &temps,
                            *span,
                        )?;
                    }
                    AssignTarget::Member { object, .. } => {
                        self.check_expr(object, &active, &mut temps)?;
                    }
                    AssignTarget::Deref(inner) => {
                        let ExprKind::Name(_) = &inner.kind else {
                            return Err(error(*span, "内部错误：解引用目标不是变量"));
                        };
                        let Some(ref_id) = inner.binding else {
                            return Err(error(*span, "内部错误：解引用变量没有绑定标识"));
                        };
                        let origin =
                            self.origins.get(&ref_id).cloned().ok_or_else(|| {
                                error(*span, "内部错误：找不到解引用变量的借用来源")
                            })?;
                        self.check_access(
                            origin.place,
                            Access::Write,
                            Some(ref_id),
                            &active,
                            &temps,
                            *span,
                        )?;
                    }
                }
            }
            Stmt::Expr(expression) => {
                let mut temps = Vec::new();
                self.check_expr(expression, &active, &mut temps)?;
            }
            Stmt::Import { .. } => {}
            Stmt::Return(value, _) => {
                if let Some(value) = value {
                    let mut temps = Vec::new();
                    self.check_expr(value, &active, &mut temps)?;
                }
            }
            Stmt::If {
                branches,
                otherwise,
            } => {
                for (condition, _) in branches {
                    let mut temps = Vec::new();
                    self.check_expr(condition, &active, &mut temps)?;
                }
                for (_, body) in branches {
                    self.check_sequence(body, graph)?;
                }
                if let Some(body) = otherwise {
                    self.check_sequence(body, graph)?;
                }
            }
            Stmt::While { condition, body } => {
                let mut temps = Vec::new();
                self.check_expr(condition, &active, &mut temps)?;
                self.check_sequence(body, graph)?;
            }
            Stmt::ForRange {
                start,
                end,
                step,
                body,
                ..
            } => {
                for expression in std::iter::once(start)
                    .chain(std::iter::once(end))
                    .chain(step.iter())
                {
                    let mut temps = Vec::new();
                    self.check_expr(expression, &active, &mut temps)?;
                }
                self.check_sequence(body, graph)?;
            }
            Stmt::Break(_) | Stmt::Continue(_) => {}
        }
        Ok(())
    }

    fn check_expr(
        &self,
        expression: &Expr,
        active: &[Borrow],
        temps: &mut Vec<Borrow>,
    ) -> Result<(), String> {
        match &expression.kind {
            ExprKind::Int(_) | ExprKind::Float(_) | ExprKind::Bool(_) | ExprKind::String(_) => {
                Ok(())
            }
            ExprKind::FString(parts) => {
                for part in parts {
                    if let FStringPart::Value(value) = part {
                        self.check_expr(value, active, temps)?;
                    }
                }
                Ok(())
            }
            ExprKind::Name(_) => {
                let Some(binding) = expression.binding else {
                    // Names without a lexical binding: the module-level `server`
                    // singleton, route handler function names and imported HTTP
                    // type aliases. They never own borrowed state; only
                    // reference bindings can hold a borrow and references cannot
                    // be aliased or exported, so skipping them is sound.
                    return Ok(());
                };
                let info = self
                    .checked
                    .bindings
                    .get(&binding)
                    .ok_or_else(|| error(expression.span, "内部错误：变量绑定信息缺失"))?;
                if info.ty.is_reference() {
                    return Ok(());
                }
                self.check_access(
                    Place::Local(binding),
                    Access::Read,
                    None,
                    active,
                    temps,
                    expression.span,
                )
            }
            ExprKind::Unary { value, .. } => self.check_expr(value, active, temps),
            ExprKind::Transpose { value } => self.check_expr(value, active, temps),
            ExprKind::Arg { value, .. } => self.check_expr(value, active, temps),
            ExprKind::Member { object, .. } => {
                // The module alias `sylva.http` / `http` has no binding; it is
                // only a namespace for `server` and the HTTP types. Its nested
                // member (`http.server`) is likewise a pure namespace access.
                if is_namespace_expr(object) {
                    return Ok(());
                }
                self.check_expr(object, active, temps)
            }
            ExprKind::MethodCall { object, args, .. } => {
                // Type-constructor style calls on a module alias (`http.Response(...)`)
                // have no receiver value to check.
                if is_namespace_expr(object) {
                    for arg in args {
                        self.check_expr(arg, active, temps)?;
                    }
                    return Ok(());
                }
                self.check_expr(object, active, temps)?;
                for arg in args {
                    self.check_expr(arg, active, temps)?;
                }
                Ok(())
            }
            ExprKind::TensorLiteral(items) => {
                for item in items {
                    self.check_expr(item, active, temps)?;
                }
                Ok(())
            }
            ExprKind::Binary { left, right, .. } => {
                self.check_expr(left, active, temps)?;
                self.check_expr(right, active, temps)
            }
            ExprKind::Ref { .. } => Err(error(
                expression.span,
                "内部错误：引用表达式出现在不允许的上下文",
            )),
            ExprKind::Deref { value } => {
                let ExprKind::Name(_) = &value.kind else {
                    return Err(error(expression.span, "内部错误：解引用目标不是变量"));
                };
                let Some(ref_id) = value.binding else {
                    return Err(error(expression.span, "内部错误：解引用变量没有绑定标识"));
                };
                let origin =
                    self.origins.get(&ref_id).cloned().ok_or_else(|| {
                        error(expression.span, "内部错误：找不到引用变量的借用来源")
                    })?;
                self.check_access(
                    origin.place,
                    Access::Read,
                    Some(ref_id),
                    active,
                    temps,
                    expression.span,
                )
            }
            ExprKind::Call { name, args }
                if name == "print" || crate::semantic::is_tensor_builtin(name) =>
            {
                for arg in args {
                    self.check_expr(arg, active, temps)?;
                }
                Ok(())
            }
            ExprKind::Call { name, args } if crate::semantic::is_task_builtin(name) => {
                // Task boundaries capture by value only. `spawn(expr)` must not
                // capture any reference: reject both direct `&x` / `&mut x`
                // arguments and propagation of an existing reference variable
                // into the spawned computation. `await`, `raise`, `sleep_ms`
                // and `yield_now` evaluate their arguments in the current task.
                if name == "spawn" {
                    if let Some(arg) = args.first() {
                        self.reject_task_escapes(arg)?;
                    }
                }
                for arg in args {
                    self.check_expr(arg, active, temps)?;
                }
                Ok(())
            }
            ExprKind::Call { name, args }
                if self.checked.uses_http
                    && (matches!(name.as_str(), "Response" | "Request" | "Server")
                        || !self.checked.function_types.contains_key(name)) =>
            {
                // HTTP constructors and module helpers take values, never borrows.
                for arg in args {
                    self.check_expr(arg, active, temps)?;
                }
                Ok(())
            }
            ExprKind::Call { name, args } => {
                let params = self
                    .checked
                    .function_types
                    .get(name)
                    .map(|(params, _)| params.clone())
                    .ok_or_else(|| {
                        error(expression.span, format!("内部错误：找不到函数 `{name}`"))
                    })?;
                let saved = temps.len();
                for (param, arg) in params.iter().zip(args.iter()) {
                    if let Type::Ref { mutable, .. } = param {
                        let access = if *mutable {
                            Access::BorrowMut
                        } else {
                            Access::BorrowShared
                        };
                        match &arg.kind {
                            ExprKind::Ref { value, .. } => {
                                let Some(operand_id) = value.binding else {
                                    return Err(error(arg.span, "内部错误：借用参数没有绑定标识"));
                                };
                                self.check_access(
                                    Place::Local(operand_id),
                                    access,
                                    None,
                                    active,
                                    temps,
                                    arg.span,
                                )?;
                                temps.push(Borrow {
                                    place: Place::Local(operand_id),
                                    mutable: *mutable,
                                    owner: None,
                                    span: arg.span,
                                });
                            }
                            ExprKind::Name(_) => {
                                let Some(ref_id) = arg.binding else {
                                    return Err(error(arg.span, "内部错误：引用参数没有绑定标识"));
                                };
                                let origin =
                                    self.origins.get(&ref_id).cloned().ok_or_else(|| {
                                        error(arg.span, "内部错误：找不到引用参数的借用来源")
                                    })?;
                                self.check_access(
                                    origin.place,
                                    access,
                                    Some(ref_id),
                                    active,
                                    temps,
                                    arg.span,
                                )?;
                                temps.push(Borrow {
                                    place: origin.place,
                                    mutable: *mutable,
                                    owner: None,
                                    span: arg.span,
                                });
                            }
                            _ => return Err(error(arg.span, "内部错误：引用参数表达式形态无效")),
                        }
                    } else {
                        self.check_expr(arg, active, temps)?;
                    }
                }
                temps.truncate(saved);
                Ok(())
            }
        }
    }

    /// Rejects reference capture across a `spawn(...)` boundary.
    fn reject_task_escapes(&self, expression: &Expr) -> Result<(), String> {
        match &expression.kind {
            ExprKind::Ref { .. } => {
                return Err(error(
                    expression.span,
                    "任务边界只能按值捕获；`spawn(...)` 中不能借用 `&变量`/`&mut 变量`，引用生命周期不能逃逸到任务中",
                ));
            }
            ExprKind::Name(_) => {
                if let Some(binding) = expression.binding {
                    if self
                        .checked
                        .bindings
                        .get(&binding)
                        .is_some_and(|info| info.ty.contains_reference())
                    {
                        return Err(error(
                            expression.span,
                            "任务边界只能按值捕获；不能把引用变量传入 `spawn(...)` 的表达式",
                        ));
                    }
                }
            }
            ExprKind::Deref { .. } => {
                return Err(error(
                    expression.span,
                    "任务边界只能按值捕获；`spawn(...)` 中不能解引用引用变量",
                ));
            }
            ExprKind::Unary { value, .. }
            | ExprKind::Transpose { value }
            | ExprKind::Arg { value, .. }
            | ExprKind::Member { object: value, .. } => self.reject_task_escapes(value)?,
            ExprKind::Binary { left, right, .. } => {
                self.reject_task_escapes(left)?;
                self.reject_task_escapes(right)?;
            }
            ExprKind::TensorLiteral(items) => {
                for item in items {
                    self.reject_task_escapes(item)?;
                }
            }
            ExprKind::FString(parts) => {
                for part in parts {
                    if let FStringPart::Value(value) = part {
                        self.reject_task_escapes(value)?;
                    }
                }
            }
            ExprKind::MethodCall { object, args, .. } => {
                self.reject_task_escapes(object)?;
                for arg in args {
                    self.reject_task_escapes(arg)?;
                }
            }
            ExprKind::Call { name, args } => {
                let expects_reference_param = |index: usize| -> bool {
                    self.checked
                        .function_types
                        .get(name)
                        .and_then(|(params, _)| params.get(index))
                        .is_some_and(|param| param.is_reference())
                };
                for (index, arg) in args.iter().enumerate() {
                    if expects_reference_param(index) {
                        return Err(error(
                            arg.span,
                            format!("任务边界只能按值捕获；`spawn(...)` 中不能调用需要引用参数的函数 `{name}`"),
                        ));
                    }
                    self.reject_task_escapes(arg)?;
                }
            }
            ExprKind::Int(_) | ExprKind::Float(_) | ExprKind::Bool(_) | ExprKind::String(_) => {}
        }
        Ok(())
    }

    fn check_access(
        &self,
        place: Place,
        access: Access,
        ignore_owner: Option<VarId>,
        active: &[Borrow],
        temps: &[Borrow],
        span: Span,
    ) -> Result<(), String> {
        for existing in active.iter().chain(temps.iter()) {
            if ignore_owner.is_some() && existing.owner == ignore_owner {
                continue;
            }
            if existing.place != place {
                continue;
            }
            let conflict = match access {
                Access::Read => existing.mutable,
                Access::Write => true,
                Access::BorrowShared => existing.mutable,
                Access::BorrowMut => true,
            };
            if conflict {
                let name = self
                    .checked
                    .bindings
                    .get(&place.binding())
                    .map(|info| info.name.as_str())
                    .unwrap_or("<未知>");
                let existing_kind = if existing.mutable {
                    "可变借用"
                } else {
                    "共享借用"
                };
                return Err(error(
                    span,
                    format!(
                        "变量 `{name}` 当前存在活跃的{existing_kind}（始于 {}:{}），不能{}",
                        existing.span.line,
                        existing.span.column,
                        access.verb()
                    ),
                ));
            }
        }
        Ok(())
    }
}

fn error(span: Span, message: impl AsRef<str>) -> String {
    format!("{}:{}: {}", span.line, span.column, message.as_ref())
}

/// True when `expression` denotes a compile-time namespace (a module alias or a
/// member of one) rather than a runtime value.
fn is_namespace_expr(expression: &Expr) -> bool {
    match &expression.kind {
        ExprKind::Name(_) => expression.binding.is_none(),
        ExprKind::Member { object, .. } => object.binding.is_none() && is_namespace_expr(object),
        _ => false,
    }
}
