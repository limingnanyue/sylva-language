use crate::ast::{
    AssignTarget, DimSpec, Expr, ExprKind, FStringPart, Function, Param, Program, Span, Stmt,
    TensorDtype, TensorShape, Type,
};
use crate::lexer::{lex, Token, TokenKind};

pub fn parse(source: &str) -> Result<Program, String> {
    Parser::new(lex(source)?).parse_program()
}

struct Parser {
    tokens: Vec<Token>,
    pos: usize,
    /// `from sylva.http import Response as R` style aliases: local name -> canonical
    /// HTTP type name. Aliases are scoped to the whole file and must be declared
    /// before the first use (imports are written at the top of a Sylva program).
    http_type_aliases: Vec<(String, String)>,
}

impl Parser {
    pub(crate) fn new(tokens: Vec<Token>) -> Self {
        Self {
            tokens,
            pos: 0,
            http_type_aliases: Vec::new(),
        }
    }

    fn resolve_http_type_name(&self, name: &str) -> String {
        for (local, canonical) in &self.http_type_aliases {
            if local == name {
                return canonical.clone();
            }
        }
        name.to_string()
    }

    pub(crate) fn parse_program(mut self) -> Result<Program, String> {
        let mut functions = Vec::new();
        let mut statements = Vec::new();
        self.skip_newlines();
        while !self.is_eof() {
            if self.at_name("def") {
                functions.push(self.parse_function()?);
            } else if self.at_name("import") || self.at_name("from") {
                statements.push(self.parse_import()?);
            } else {
                statements.push(self.parse_statement()?);
            }
            self.skip_newlines();
        }
        Ok(Program {
            functions,
            statements,
        })
    }

    fn parse_function(&mut self) -> Result<Function, String> {
        let start = self.expect_name("def")?.span;
        let (name, _) = self.take_binding_name("函数名")?;
        self.expect_symbol("(")?;
        let mut params = Vec::new();
        if !self.at_symbol(")") {
            loop {
                let (param_name, span) = self.take_binding_name("参数名")?;
                let ty = if self.consume_symbol(":") {
                    Some(self.parse_type()?)
                } else {
                    None
                };
                params.push(Param {
                    name: param_name,
                    ty,
                    span,
                    binding: 0,
                });
                if !self.consume_symbol(",") {
                    break;
                }
            }
        }
        self.expect_symbol(")")?;
        let return_type = if self.consume_symbol("->") {
            Some(self.parse_type()?)
        } else {
            None
        };
        self.expect_symbol(":")?;
        let body = self.parse_block()?;
        Ok(Function {
            name,
            params,
            return_type,
            body,
            span: start,
        })
    }

    fn parse_type(&mut self) -> Result<Type, String> {
        if self.consume_symbol("&") {
            let mutable = self.consume_name("mut");
            let inner = self.parse_type()?;
            if inner == Type::Void {
                return Err(self.error("不能创建指向 void 的引用"));
            }
            if inner.is_reference() {
                return Err(self.error("v0.1 不支持嵌套引用类型"));
            }
            return Ok(Type::Ref {
                mutable,
                inner: Box::new(inner),
            });
        }
        if self.at_name("Task")
            && matches!(self.peek_kind(1), Some(TokenKind::Symbol(s)) if s == "[")
        {
            let span = self.advance().span;
            self.expect_symbol("[")?;
            let inner = self.parse_type()?;
            self.expect_symbol("]")?;
            if inner.is_reference() {
                return Err(self.error_at(
                    span,
                    format!("Task 的结果类型必须是可存储的值类型，不能是引用 {inner}"),
                ));
            }
            return Ok(Type::Task {
                inner: Box::new(inner),
            });
        }
        let (name, span) = self.take_name("类型名")?;
        if name == "Tensor" {
            return self.parse_tensor_type(span);
        }
        let name = self.resolve_http_type_name(&name);
        match name.as_str() {
            // HTTP handle types are always recognised by the parser; semantic
            // analysis verifies that the corresponding `sylva.http` import is in scope.
            "Request" => return Ok(Type::Request),
            "Response" => return Ok(Type::Response),
            "Server" => return Ok(Type::Server),
            _ => {}
        }
        if self.consume_symbol(".") {
            // Module-qualified type: `http.Request`, `http.Response`, `http.Server`.
            let (member, member_span) = self.take_name("类型名")?;
            return match member.as_str() {
                "Request" => Ok(Type::Request),
                "Response" => Ok(Type::Response),
                "Server" => Ok(Type::Server),
                other => Err(self.error_at(
                    member_span,
                    format!("模块 `{name}` 没有可作为类型使用的成员 `{other}`"),
                )),
            };
        }
        Type::from_name(&name).ok_or_else(|| self.error_at(span, format!("未知类型 `{name}`")))
    }

    fn parse_tensor_type(&mut self, span: Span) -> Result<Type, String> {
        self.expect_symbol("[")?;
        let (dtype_name, dtype_span) = self.take_name("Tensor 元素类型")?;
        let dtype = TensorDtype::from_name(&dtype_name).ok_or_else(|| {
            self.error_at(
                dtype_span,
                format!("v0.2 Tensor 元素类型仅支持 f32 或 f64，收到 `{dtype_name}`"),
            )
        })?;
        self.expect_symbol(",")?;
        let shape = if self.consume_symbol("*") {
            TensorShape::DynamicAny
        } else {
            self.expect_symbol("(")?;
            let mut dims = Vec::new();
            if !self.at_symbol(")") {
                loop {
                    if self.at_symbol(")") {
                        break;
                    }
                    let token = self.advance();
                    let dim = match token.kind {
                        TokenKind::Number(text) => {
                            let value = crate::literal::parse_integer_text(&text)
                                .map_err(|message| self.error_at(token.span, message))?;
                            let value = usize::try_from(value).map_err(|_| {
                                self.error_at(
                                    token.span,
                                    format!("Tensor 静态维度超出可表示范围：{text}"),
                                )
                            })?;
                            DimSpec::Static(value)
                        }
                        TokenKind::Name(name) => DimSpec::Symbol(name),
                        TokenKind::Symbol(symbol) if symbol == "*" => DimSpec::Dynamic,
                        other => {
                            return Err(self.error_at(
                                token.span,
                                format!(
                                    "Tensor 形状维度必须是整数、符号名或 `*`，实际得到 {other:?}"
                                ),
                            ))
                        }
                    };
                    dims.push(dim);
                    if self.consume_symbol(",") {
                        if self.at_symbol(")") {
                            break;
                        }
                    } else {
                        break;
                    }
                }
            }
            self.expect_symbol(")")?;
            if dims.is_empty() {
                return Err(self.error_at(
                    span,
                    "Tensor 形状维度列表不能为空；完全动态形状请使用 `Tensor[dtype, *]`",
                ));
            }
            TensorShape::Known(dims)
        };
        self.expect_symbol("]")?;
        Ok(Type::Tensor { dtype, shape })
    }

    fn parse_block(&mut self) -> Result<Vec<Stmt>, String> {
        self.expect_kind(|k| matches!(k, TokenKind::Newline), "换行")?;
        self.skip_newlines();
        self.expect_kind(|k| matches!(k, TokenKind::Indent), "缩进代码块")?;
        let mut body = Vec::new();
        self.skip_newlines();
        while !self.at_kind(|k| matches!(k, TokenKind::Dedent | TokenKind::Eof)) {
            if self.at_name("import") || self.at_name("from") {
                return Err(self.error(
                    "`import`/`from ... import` 只能写在文件顶层的模块导入区，不能出现在函数或控制流代码块内",
                ));
            }
            body.push(self.parse_statement()?);
            self.skip_newlines();
        }
        self.expect_kind(|k| matches!(k, TokenKind::Dedent), "代码块结束")?;
        if body.is_empty() {
            return Err(self.error("代码块不能为空"));
        }
        Ok(body)
    }

    fn parse_statement(&mut self) -> Result<Stmt, String> {
        if self.at_name("import") || self.at_name("from") {
            return self.parse_import();
        }
        if self.at_name("let") {
            return self.parse_let();
        }
        if self.at_name("return") {
            return self.parse_return();
        }
        if self.at_name("if") {
            return self.parse_if();
        }
        if self.at_name("while") {
            return self.parse_while();
        }
        if self.at_name("for") {
            return self.parse_for();
        }
        if self.at_name("break") {
            let t = self.advance().span;
            return Ok(Stmt::Break(t));
        }
        if self.at_name("continue") {
            let t = self.advance().span;
            return Ok(Stmt::Continue(t));
        }

        if self.at_symbol("*")
            && matches!(self.peek_kind(1), Some(TokenKind::Name(_)))
            && matches!(
                self.peek_kind(2),
                Some(TokenKind::Symbol(op)) if is_assignment(op)
            )
        {
            let span = self.advance().span;
            let inner = self.parse_prefix()?;
            let op = match &self.advance().kind {
                TokenKind::Symbol(s) => s.clone(),
                _ => unreachable!(),
            };
            let value = self.parse_expression(0)?;
            return Ok(Stmt::Assign {
                target: AssignTarget::Deref(Box::new(inner)),
                op,
                value,
                span,
            });
        }

        if let TokenKind::Name(name) = &self.current().kind {
            if self
                .peek_kind(1)
                .is_some_and(|k| matches!(k, TokenKind::Symbol(op) if is_assignment(op)))
            {
                let name = name.clone();
                let span = self.advance().span;
                let op = match &self.advance().kind {
                    TokenKind::Symbol(s) => s.clone(),
                    _ => unreachable!(),
                };
                let value = self.parse_expression(0)?;
                return Ok(Stmt::Assign {
                    target: AssignTarget::Name { name, binding: 0 },
                    op,
                    value,
                    span,
                });
            }
            // Member assignment: `name.member = value`.
            if matches!(self.peek_kind(1), Some(TokenKind::Symbol(s)) if s == ".")
                && matches!(self.peek_kind(2), Some(TokenKind::Name(_)))
                && matches!(self.peek_kind(3), Some(TokenKind::Symbol(op)) if is_assignment(op))
            {
                let name = name.clone();
                let span = self.current().span;
                self.advance();
                self.advance();
                let member = match self.advance().kind {
                    TokenKind::Name(member) => member,
                    _ => unreachable!(),
                };
                let op = match self.advance().kind {
                    TokenKind::Symbol(op) => op,
                    _ => unreachable!(),
                };
                let value = self.parse_expression(0)?;
                let object = Expr::new(ExprKind::Name(name), span);
                return Ok(Stmt::Assign {
                    target: AssignTarget::Member {
                        object: Box::new(object),
                        name: member,
                    },
                    op,
                    value,
                    span,
                });
            }
        }
        Ok(Stmt::Expr(self.parse_expression(0)?))
    }

    fn parse_import(&mut self) -> Result<Stmt, String> {
        let next_is_newline = |parser: &Parser| {
            parser.at_kind(|k| matches!(k, TokenKind::Newline | TokenKind::Dedent | TokenKind::Eof))
        };
        if self.at_name("import") {
            let span = self.advance().span;
            let module = self.parse_module_path()?;
            let mut names = Vec::new();
            if self.at_name("as") && !next_is_newline(self) {
                self.advance();
                let (alias, _) = self.take_binding_name("模块别名")?;
                // Marker prefix distinguishes `import m as a` from `from m import m`.
                names.push((format!("import:{module}"), Some(alias)));
            }
            return Ok(Stmt::Import {
                module,
                names,
                span,
                bindings: Vec::new(),
            });
        }
        let span = self.expect_name("from")?.span;
        let module = self.parse_module_path()?;
        self.expect_name("import")?;
        let mut names = Vec::new();
        loop {
            let (name, _) = self.take_name("要导入的名称")?;
            let alias = if self.at_name("as") && !next_is_newline(self) {
                self.advance();
                Some(self.take_binding_name("导入别名")?.0)
            } else {
                None
            };
            if let Some(alias_name) = &alias {
                if module == "sylva.http"
                    && matches!(name.as_str(), "Request" | "Response" | "Server")
                {
                    self.http_type_aliases
                        .push((alias_name.clone(), name.clone()));
                }
            }
            names.push((name, alias));
            if !self.consume_symbol(",") {
                break;
            }
            if next_is_newline(self) {
                break;
            }
        }
        Ok(Stmt::Import {
            module,
            names,
            span,
            bindings: Vec::new(),
        })
    }
    fn parse_module_path(&mut self) -> Result<String, String> {
        let (mut path, _) = self.take_name("模块名")?;
        while self.at_symbol(".") && matches!(self.peek_kind(1), Some(TokenKind::Name(_))) {
            self.advance();
            let (part, _) = self.take_name("模块名")?;
            path.push('.');
            path.push_str(&part);
        }
        Ok(path)
    }

    /// Parses an argument list; the opening `(` has already been consumed and
    /// the closing `)` is consumed here.
    fn parse_arguments(&mut self) -> Result<Vec<Expr>, String> {
        let mut args = Vec::new();
        if !self.at_symbol(")") {
            loop {
                if let TokenKind::Name(name) = &self.current().kind {
                    if matches!(self.peek_kind(1), Some(TokenKind::Symbol(op)) if op == "=") {
                        let name = name.clone();
                        let span = self.current().span;
                        self.advance();
                        self.advance();
                        let value = self.parse_expression(0)?;
                        args.push(Expr::new(
                            ExprKind::Arg {
                                name: Some(name),
                                value: Box::new(value),
                            },
                            span,
                        ));
                        if self.consume_symbol(",") {
                            if self.at_symbol(")") {
                                break;
                            }
                            continue;
                        }
                        break;
                    }
                }
                // Positional arguments stay plain expressions so existing
                // builtin/codegen paths keep treating `args[i]` directly;
                // only `name=value` arguments are wrapped.
                let value = self.parse_expression(0)?;
                args.push(value);
                if !self.consume_symbol(",") {
                    break;
                }
                if self.at_symbol(")") {
                    break;
                }
            }
        }
        self.expect_symbol(")")?;
        Ok(args)
    }

    fn parse_let(&mut self) -> Result<Stmt, String> {
        let span = self.expect_name("let")?.span;
        self.consume_name("mut");
        let (name, _) = self.take_binding_name("变量名")?;
        let ty = if self.consume_symbol(":") {
            Some(self.parse_type()?)
        } else {
            None
        };
        self.expect_symbol("=")?;
        let value = self.parse_expression(0)?;
        Ok(Stmt::Let {
            name,
            ty,
            value,
            span,
            binding: 0,
        })
    }

    fn parse_return(&mut self) -> Result<Stmt, String> {
        let span = self.expect_name("return")?.span;
        let value = if self
            .at_kind(|k| matches!(k, TokenKind::Newline | TokenKind::Dedent | TokenKind::Eof))
        {
            None
        } else {
            Some(self.parse_expression(0)?)
        };
        Ok(Stmt::Return(value, span))
    }

    fn parse_if(&mut self) -> Result<Stmt, String> {
        self.expect_name("if")?;
        let condition = self.parse_expression(0)?;
        self.expect_symbol(":")?;
        let first = self.parse_block()?;
        let mut branches = vec![(condition, first)];
        while self.at_name("elif") {
            self.advance();
            let condition = self.parse_expression(0)?;
            self.expect_symbol(":")?;
            branches.push((condition, self.parse_block()?));
        }
        let otherwise = if self.consume_name("else") {
            self.expect_symbol(":")?;
            Some(self.parse_block()?)
        } else {
            None
        };
        Ok(Stmt::If {
            branches,
            otherwise,
        })
    }

    fn parse_while(&mut self) -> Result<Stmt, String> {
        self.expect_name("while")?;
        let condition = self.parse_expression(0)?;
        self.expect_symbol(":")?;
        let body = self.parse_block()?;
        Ok(Stmt::While { condition, body })
    }

    fn parse_for(&mut self) -> Result<Stmt, String> {
        let span = self.expect_name("for")?.span;
        let (name, _) = self.take_binding_name("循环变量名")?;
        self.expect_name("in")?;
        self.expect_name("range")?;
        self.expect_symbol("(")?;
        let first = self.parse_expression(0)?;
        let (start, end, step) = if self.consume_symbol(",") {
            let end = self.parse_expression(0)?;
            let step = if self.consume_symbol(",") {
                Some(self.parse_expression(0)?)
            } else {
                None
            };
            (first, end, step)
        } else {
            (
                Expr::new(ExprKind::Int("0".into()), first.span),
                first,
                None,
            )
        };
        self.expect_symbol(")")?;
        self.expect_symbol(":")?;
        let body = self.parse_block()?;
        Ok(Stmt::ForRange {
            name,
            start,
            end,
            step,
            body,
            span,
            binding: 0,
        })
    }

    pub(crate) fn parse_expression(&mut self, min_precedence: u8) -> Result<Expr, String> {
        let mut left = self.parse_prefix()?;
        loop {
            if !self.at_symbol(".") {
                break;
            }
            let dot_span = self.current().span;
            self.advance();
            let (member, _) = self.take_name("成员名")?;
            if self.consume_symbol("(") {
                let args = self.parse_arguments()?;
                left = Expr::new(
                    ExprKind::MethodCall {
                        object: Box::new(left),
                        name: member,
                        args,
                    },
                    dot_span,
                );
            } else if member == "T" {
                left = Expr::new(
                    ExprKind::Transpose {
                        value: Box::new(left),
                    },
                    dot_span,
                );
            } else {
                left = Expr::new(
                    ExprKind::Member {
                        object: Box::new(left),
                        name: member,
                    },
                    dot_span,
                );
            }
        }
        while let Some((op, precedence)) = self.current_binary_op() {
            if precedence < min_precedence {
                break;
            }
            self.advance();
            let right = self.parse_expression(precedence + 1)?;
            let span = left.span;
            left = Expr::new(
                ExprKind::Binary {
                    left: Box::new(left),
                    op,
                    right: Box::new(right),
                },
                span,
            );
        }
        Ok(left)
    }

    fn parse_prefix(&mut self) -> Result<Expr, String> {
        let span = self.current().span;
        if self.at_symbol("&") {
            self.advance();
            let mutable = self.consume_name("mut");
            let value = self.parse_expression(7)?;
            return Ok(Expr::new(
                ExprKind::Ref {
                    mutable,
                    value: Box::new(value),
                },
                span,
            ));
        }
        if self.at_symbol("*") {
            self.advance();
            let value = self.parse_expression(7)?;
            return Ok(Expr::new(
                ExprKind::Deref {
                    value: Box::new(value),
                },
                span,
            ));
        }
        if self.at_name("not") || self.at_symbol("-") || self.at_symbol("+") {
            let op = self.advance();
            let op_text = match op.kind {
                TokenKind::Name(s) | TokenKind::Symbol(s) => s,
                _ => unreachable!(),
            };
            let precedence = if op_text == "not" { 3 } else { 7 };
            let value = self.parse_expression(precedence)?;
            return Ok(Expr::new(
                ExprKind::Unary {
                    op: op_text,
                    value: Box::new(value),
                },
                span,
            ));
        }

        let token = self.advance();
        match token.kind {
            TokenKind::Number(value) => {
                let is_float = value.contains('.') || value.contains('e') || value.contains('E');
                Ok(Expr::new(
                    if is_float {
                        ExprKind::Float(value)
                    } else {
                        ExprKind::Int(value)
                    },
                    span,
                ))
            }
            TokenKind::String(value) => Ok(Expr::new(ExprKind::String(value), span)),
            TokenKind::FString(value) => self.parse_fstring(value, span),
            TokenKind::Name(name) if name == "true" => Ok(Expr::new(ExprKind::Bool(true), span)),
            TokenKind::Name(name) if name == "false" => Ok(Expr::new(ExprKind::Bool(false), span)),
            TokenKind::Name(name) => {
                let name = self.resolve_http_type_name(&name);
                if self.consume_symbol("(") {
                    let args = self.parse_arguments()?;
                    Ok(Expr::new(ExprKind::Call { name, args }, span))
                } else {
                    Ok(Expr::new(ExprKind::Name(name), span))
                }
            }
            TokenKind::Symbol(symbol) if symbol == "(" => {
                let expression = self.parse_expression(0)?;
                self.expect_symbol(")")?;
                Ok(expression)
            }
            TokenKind::Symbol(symbol) if symbol == "[" => self.parse_tensor_literal(span),
            other => Err(self.error_at(token.span, format!("这里需要表达式，实际得到 {other:?}"))),
        }
    }

    fn parse_tensor_literal(&mut self, span: Span) -> Result<Expr, String> {
        let mut items = Vec::new();
        if !self.at_symbol("]") {
            loop {
                items.push(self.parse_expression(0)?);
                if !self.consume_symbol(",") {
                    break;
                }
                if self.at_symbol("]") {
                    break;
                }
            }
        }
        self.expect_symbol("]")?;
        Ok(Expr::new(ExprKind::TensorLiteral(items), span))
    }

    fn parse_fstring(&self, source: String, span: Span) -> Result<Expr, String> {
        let chars: Vec<char> = source.chars().collect();
        let mut parts = Vec::new();
        let mut text = String::new();
        let mut pos = 0;
        while pos < chars.len() {
            if chars[pos] == '{' && chars.get(pos + 1) == Some(&'{') {
                text.push('{');
                pos += 2;
                continue;
            }
            if chars[pos] == '}' && chars.get(pos + 1) == Some(&'}') {
                text.push('}');
                pos += 2;
                continue;
            }
            if chars[pos] == '}' {
                return Err(self.error_at(span, "f-string 中 `}` 没有对应的 `{`"));
            }
            if chars[pos] == '{' {
                if !text.is_empty() {
                    parts.push(FStringPart::Text(std::mem::take(&mut text)));
                }
                pos += 1;
                let start = pos;
                let mut depth = 1usize;
                let mut quote: Option<char> = None;
                let mut escaped = false;
                while pos < chars.len() && depth > 0 {
                    let ch = chars[pos];
                    if let Some(active_quote) = quote {
                        if escaped {
                            escaped = false;
                        } else if ch == '\\' {
                            escaped = true;
                        } else if ch == active_quote {
                            quote = None;
                        }
                        pos += 1;
                        continue;
                    }
                    match ch {
                        '\'' | '"' => {
                            quote = Some(ch);
                            pos += 1;
                        }
                        '{' => {
                            depth += 1;
                            pos += 1;
                        }
                        '}' => {
                            depth -= 1;
                            if depth == 0 {
                                break;
                            }
                            pos += 1;
                        }
                        _ => pos += 1,
                    }
                }
                if depth != 0 {
                    return Err(self.error_at(span, "f-string 中 `{` 没有对应的 `}`"));
                }
                let fragment: String = chars[start..pos].iter().collect();
                if fragment.trim().is_empty() {
                    return Err(self.error_at(span, "f-string 插值不能为空"));
                }
                let mut nested = Parser::new(lex(&fragment)?);
                let mut expr = nested.parse_expression(0)?;
                if !nested.at_kind(|k| matches!(k, TokenKind::Newline | TokenKind::Eof)) {
                    return Err(self.error_at(span, "f-string 插值中包含多余内容"));
                }
                let mut base_line = span.line;
                let mut base_column = span.column + 2 + start;
                for (index, ch) in chars[..start].iter().enumerate() {
                    if *ch == '\n' {
                        base_line += 1;
                        base_column = start - index;
                    }
                }
                shift_expr_spans(&mut expr, base_line, base_column);
                parts.push(FStringPart::Value(expr));
                pos += 1;
            } else {
                text.push(chars[pos]);
                pos += 1;
            }
        }
        if !text.is_empty() {
            parts.push(FStringPart::Text(text));
        }
        Ok(Expr::new(ExprKind::FString(parts), span))
    }

    fn current_binary_op(&self) -> Option<(String, u8)> {
        match &self.current().kind {
            TokenKind::Symbol(op) => match op.as_str() {
                "==" | "!=" | "<" | "<=" | ">" | ">=" => Some((op.clone(), 3)),
                "+" | "-" => Some((op.clone(), 4)),
                "*" | "/" | "//" | "%" | "@" => Some((op.clone(), 5)),
                _ => None,
            },
            TokenKind::Name(op) if op == "or" => Some((op.clone(), 1)),
            TokenKind::Name(op) if op == "and" => Some((op.clone(), 2)),
            _ => None,
        }
    }

    fn skip_newlines(&mut self) {
        while self.at_kind(|k| matches!(k, TokenKind::Newline)) {
            self.advance();
        }
    }
    fn current(&self) -> &Token {
        self.tokens
            .get(self.pos)
            .unwrap_or_else(|| self.tokens.last().unwrap())
    }
    fn peek_kind(&self, n: usize) -> Option<&TokenKind> {
        self.tokens.get(self.pos + n).map(|t| &t.kind)
    }
    fn advance(&mut self) -> Token {
        let t = self.current().clone();
        if !matches!(t.kind, TokenKind::Eof) {
            self.pos += 1;
        }
        t
    }
    fn is_eof(&self) -> bool {
        self.at_kind(|k| matches!(k, TokenKind::Eof))
    }
    fn at_kind(&self, predicate: impl FnOnce(&TokenKind) -> bool) -> bool {
        predicate(&self.current().kind)
    }
    fn at_name(&self, name: &str) -> bool {
        matches!(&self.current().kind, TokenKind::Name(s) if s == name)
    }
    fn at_symbol(&self, symbol: &str) -> bool {
        matches!(&self.current().kind, TokenKind::Symbol(s) if s == symbol)
    }
    fn consume_symbol(&mut self, symbol: &str) -> bool {
        if self.at_symbol(symbol) {
            self.advance();
            true
        } else {
            false
        }
    }
    fn consume_name(&mut self, name: &str) -> bool {
        if self.at_name(name) {
            self.advance();
            true
        } else {
            false
        }
    }
    fn expect_symbol(&mut self, symbol: &str) -> Result<(), String> {
        if self.consume_symbol(symbol) {
            Ok(())
        } else {
            Err(self.error(format!("需要 `{symbol}`")))
        }
    }
    fn expect_name(&mut self, name: &str) -> Result<Token, String> {
        if self.at_name(name) {
            Ok(self.advance())
        } else {
            Err(self.error(format!("需要 `{name}`")))
        }
    }
    fn take_name(&mut self, what: &str) -> Result<(String, Span), String> {
        let token = self.advance();
        if let TokenKind::Name(name) = token.kind {
            Ok((name, token.span))
        } else {
            Err(self.error_at(token.span, format!("需要{what}")))
        }
    }
    fn take_binding_name(&mut self, what: &str) -> Result<(String, Span), String> {
        let (name, span) = self.take_name(what)?;
        if is_keyword(&name) {
            return Err(self.error_at(span, format!("`{name}` 是保留关键字，不能作为{what}")));
        }
        Ok((name, span))
    }
    fn expect_kind(
        &mut self,
        predicate: impl FnOnce(&TokenKind) -> bool,
        what: &str,
    ) -> Result<Token, String> {
        if predicate(&self.current().kind) {
            Ok(self.advance())
        } else {
            Err(self.error(format!("需要{what}")))
        }
    }
    fn error(&self, message: impl AsRef<str>) -> String {
        self.error_at(self.current().span, message)
    }
    fn error_at(&self, span: Span, message: impl AsRef<str>) -> String {
        format!("{}:{}: {}", span.line, span.column, message.as_ref())
    }
}

fn is_assignment(op: &str) -> bool {
    matches!(op, "=" | "+=" | "-=" | "*=" | "/=" | "%=" | "//=")
}

fn is_keyword(name: &str) -> bool {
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
            | "match"
            | "struct"
            | "enum"
            | "import"
            | "from"
            | "as"
            | "unsafe"
            | "own"
            | "await"
            | "async"
    )
}

fn shift_span(span: &mut Span, base_line: usize, base_column: usize) {
    if span.line == 1 {
        span.column = base_column + span.column - 1;
    }
    span.line = base_line + span.line - 1;
}

fn shift_expr_spans(expr: &mut Expr, base_line: usize, base_column: usize) {
    shift_span(&mut expr.span, base_line, base_column);
    match &mut expr.kind {
        ExprKind::Unary { value, .. }
        | ExprKind::Ref { value, .. }
        | ExprKind::Deref { value }
        | ExprKind::Transpose { value } => shift_expr_spans(value, base_line, base_column),
        ExprKind::Arg { value, .. } => shift_expr_spans(value, base_line, base_column),
        ExprKind::Member { object, .. } => shift_expr_spans(object, base_line, base_column),
        ExprKind::MethodCall { object, args, .. } => {
            shift_expr_spans(object, base_line, base_column);
            for arg in args {
                shift_expr_spans(arg, base_line, base_column);
            }
        }
        ExprKind::TensorLiteral(items) => {
            for item in items {
                shift_expr_spans(item, base_line, base_column);
            }
        }
        ExprKind::Binary { left, right, .. } => {
            shift_expr_spans(left, base_line, base_column);
            shift_expr_spans(right, base_line, base_column);
        }
        ExprKind::Call { args, .. } => {
            for arg in args {
                shift_expr_spans(arg, base_line, base_column);
            }
        }
        ExprKind::FString(parts) => {
            for part in parts {
                if let FStringPart::Value(value) = part {
                    shift_expr_spans(value, base_line, base_column);
                }
            }
        }
        ExprKind::Int(_)
        | ExprKind::Float(_)
        | ExprKind::Bool(_)
        | ExprKind::String(_)
        | ExprKind::Name(_) => {}
    }
}
