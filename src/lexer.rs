use crate::ast::Span;

#[derive(Clone, Debug, PartialEq)]
pub enum TokenKind {
    Name(String),
    Number(String),
    String(String),
    FString(String),
    Newline,
    Indent,
    Dedent,
    Symbol(String),
    Eof,
}

#[derive(Clone, Debug)]
pub struct Token {
    pub kind: TokenKind,
    pub span: Span,
}

pub fn lex(source: &str) -> Result<Vec<Token>, String> {
    let mut lexer = Lexer::new(source);
    lexer.scan()
}

struct Lexer<'a> {
    source: &'a str,
    chars: Vec<char>,
    pos: usize,
    line: usize,
    column: usize,
    at_line_start: bool,
    indent_stack: Vec<usize>,
    tokens: Vec<Token>,
}

impl<'a> Lexer<'a> {
    fn new(source: &'a str) -> Self {
        let source = source.strip_prefix('\u{feff}').unwrap_or(source);
        Self {
            source,
            chars: source.chars().collect(),
            pos: 0,
            line: 1,
            column: 1,
            at_line_start: true,
            indent_stack: vec![0],
            tokens: Vec::new(),
        }
    }

    fn scan(&mut self) -> Result<Vec<Token>, String> {
        while self.pos < self.chars.len() {
            if self.at_line_start {
                self.scan_indentation()?;
                if self.pos >= self.chars.len() {
                    break;
                }
                if self.peek() == Some('\n') || self.peek() == Some('\r') {
                    self.scan_newline();
                    continue;
                }
                if self.starts_with("#") {
                    self.skip_line_comment();
                    continue;
                }
                if self.starts_with("/*") {
                    self.skip_block_comment()?;
                    continue;
                }
            }

            let ch = self.peek().unwrap();
            if ch == ' ' || ch == '\t' || ch == '\r' {
                self.advance();
                continue;
            }
            if ch == '\n' {
                self.scan_newline();
                continue;
            }
            if ch == '#' {
                self.skip_line_comment();
                continue;
            }
            if self.starts_with("/*") {
                self.skip_block_comment()?;
                continue;
            }

            let span = self.span();
            if (ch == 'r' || ch == 'R') && self.is_raw_string_start() {
                let value = self.scan_raw_string(span)?;
                self.push(TokenKind::String(value), span);
                continue;
            }
            if (ch == 'f' || ch == 'F') && matches!(self.peek_n(1), Some('\'') | Some('"')) {
                self.advance();
                let quote = self.advance().unwrap();
                let value = self.read_string(quote, span)?;
                self.push(TokenKind::FString(value), span);
                continue;
            }
            if ch == '\'' || ch == '"' {
                self.advance();
                let value = self.read_string(ch, span)?;
                self.push(TokenKind::String(value), span);
                continue;
            }
            if ch.is_ascii_digit() {
                self.scan_number(span)?;
                continue;
            }
            if is_ident_start(ch) {
                self.scan_name(span);
                continue;
            }

            let matched = [
                "//=", "+=", "-=", "*=", "/=", "%=", "==", "!=", "<=", ">=", "->", "//",
            ]
            .into_iter()
            .find(|op| self.starts_with(op));
            if let Some(op) = matched {
                for _ in op.chars() {
                    self.advance();
                }
                self.push(TokenKind::Symbol(op.to_string()), span);
            } else if "+-*/%@.=<>():,[]&{};".contains(ch) {
                self.advance();
                self.push(TokenKind::Symbol(ch.to_string()), span);
            } else {
                return Err(format!(
                    "{}:{}: 无法识别字符 `{ch}`",
                    span.line, span.column
                ));
            }
        }

        if !self.tokens.is_empty()
            && !matches!(self.tokens.last().unwrap().kind, TokenKind::Newline)
        {
            self.push(TokenKind::Newline, self.span());
        }
        while self.indent_stack.len() > 1 {
            self.indent_stack.pop();
            self.push(TokenKind::Dedent, self.span());
        }
        self.push(TokenKind::Eof, self.span());
        let _ = self.source;
        Ok(std::mem::take(&mut self.tokens))
    }

    fn scan_indentation(&mut self) -> Result<(), String> {
        let start = self.span();
        let mut width = 0usize;
        while let Some(ch) = self.peek() {
            match ch {
                ' ' => {
                    width += 1;
                    self.advance();
                }
                '\t' => {
                    return Err(format!(
                        "{}:{}: 缩进请使用空格，不支持制表符",
                        self.line, self.column
                    ))
                }
                '\r' => {
                    self.advance();
                }
                _ => break,
            }
        }
        self.at_line_start = false;
        if matches!(self.peek(), None | Some('\n'))
            || self.starts_with("#")
            || self.starts_with("/*")
        {
            let _ = start;
            return Ok(());
        }
        let current = *self.indent_stack.last().unwrap();
        if width > current {
            self.indent_stack.push(width);
            self.push(TokenKind::Indent, start);
        } else if width < current {
            while width < *self.indent_stack.last().unwrap() {
                self.indent_stack.pop();
                self.push(TokenKind::Dedent, start);
            }
            if width != *self.indent_stack.last().unwrap() {
                return Err(format!(
                    "{}:{}: 缩进层级与前文不一致",
                    start.line, start.column
                ));
            }
        }
        Ok(())
    }

    fn scan_newline(&mut self) {
        let span = self.span();
        if self.peek() == Some('\r') {
            self.advance();
        }
        if self.peek() == Some('\n') {
            self.advance();
        }
        self.at_line_start = true;
        if !matches!(
            self.tokens.last().map(|t| &t.kind),
            Some(TokenKind::Newline) | None
        ) {
            self.push(TokenKind::Newline, span);
        }
    }

    fn scan_name(&mut self, span: Span) {
        let start = self.pos;
        self.advance();
        while self.peek().is_some_and(is_ident_continue) {
            self.advance();
        }
        self.push(
            TokenKind::Name(self.chars[start..self.pos].iter().collect()),
            span,
        );
    }

    fn scan_number(&mut self, span: Span) -> Result<(), String> {
        let start = self.pos;
        let base = if self.starts_with("0x") || self.starts_with("0X") {
            16
        } else if self.starts_with("0o") || self.starts_with("0O") {
            8
        } else if self.starts_with("0b") || self.starts_with("0B") {
            2
        } else {
            10
        };
        if base != 10 {
            self.advance();
            self.advance();
            while self
                .peek()
                .is_some_and(|c| c.is_ascii_alphanumeric() || c == '_')
            {
                self.advance();
            }
            let raw: String = self.chars[start..self.pos].iter().collect();
            validate_integer_literal(&raw, base, span)?;
            self.push(TokenKind::Number(raw), span);
            return Ok(());
        } else {
            while self.peek().is_some_and(|c| c.is_ascii_digit() || c == '_') {
                self.advance();
            }
            if self.peek() == Some('.') && self.peek_n(1).is_some_and(|c| c.is_ascii_digit()) {
                self.advance();
                while self.peek().is_some_and(|c| c.is_ascii_digit() || c == '_') {
                    self.advance();
                }
            }
            if self.peek().is_some_and(|c| c == 'e' || c == 'E') {
                self.advance();
                if self.peek().is_some_and(|c| c == '+' || c == '-') {
                    self.advance();
                }
                while self.peek().is_some_and(|c| c.is_ascii_digit() || c == '_') {
                    self.advance();
                }
            }
        }
        if self.peek().is_some_and(is_ident_start) {
            while self.peek().is_some_and(is_ident_continue) {
                self.advance();
            }
            let raw: String = self.chars[start..self.pos].iter().collect();
            return Err(format!(
                "{}:{}: 无效的数字字面量 `{raw}`",
                span.line, span.column
            ));
        }
        let raw: String = self.chars[start..self.pos].iter().collect();
        validate_decimal_literal(&raw, span)?;
        self.push(TokenKind::Number(raw), span);
        Ok(())
    }

    fn read_string(&mut self, quote: char, span: Span) -> Result<String, String> {
        let mut out = String::new();
        while let Some(ch) = self.advance() {
            if ch == quote {
                return Ok(out);
            }
            if ch == '\n' || ch == '\r' {
                return Err(format!("{}:{}: 字符串没有闭合", span.line, span.column));
            }
            if ch == '\\' {
                let escaped = self
                    .advance()
                    .ok_or_else(|| format!("{}:{}: 字符串转义不完整", span.line, span.column))?;
                match escaped {
                    'n' => out.push('\n'),
                    'r' => out.push('\r'),
                    't' => out.push('\t'),
                    '0' => out.push('\0'),
                    '\\' => out.push('\\'),
                    '\'' => out.push('\''),
                    '"' => out.push('"'),
                    'x' => {
                        let value = self.read_hex_digits(2, span)?;
                        out.push(char::from_u32(value).ok_or_else(|| {
                            format!("{}:{}: 无效的 \\x 转义", span.line, span.column)
                        })?);
                    }
                    'u' => {
                        if self.advance() != Some('{') {
                            return Err(format!(
                                "{}:{}: Unicode 转义格式应为 \\u{{...}}",
                                span.line, span.column
                            ));
                        }
                        let mut digits = String::new();
                        loop {
                            match self.advance() {
                                Some('}') => break,
                                Some(digit) if digit.is_ascii_hexdigit() && digits.len() < 6 => {
                                    digits.push(digit)
                                }
                                _ => {
                                    return Err(format!(
                                        "{}:{}: 无效的 Unicode 转义",
                                        span.line, span.column
                                    ))
                                }
                            }
                        }
                        if digits.is_empty() {
                            return Err(format!(
                                "{}:{}: Unicode 转义不能为空",
                                span.line, span.column
                            ));
                        }
                        let value = u32::from_str_radix(&digits, 16).map_err(|_| {
                            format!("{}:{}: 无效的 Unicode 转义", span.line, span.column)
                        })?;
                        out.push(char::from_u32(value).ok_or_else(|| {
                            format!(
                                "{}:{}: Unicode 码点无效：{value:#x}",
                                span.line, span.column
                            )
                        })?);
                    }
                    other => {
                        return Err(format!(
                            "{}:{}: 未知转义序列 `\\{other}`",
                            span.line, span.column
                        ))
                    }
                }
            } else {
                out.push(ch);
            }
        }
        Err(format!("{}:{}: 字符串没有闭合", span.line, span.column))
    }

    fn read_hex_digits(&mut self, count: usize, span: Span) -> Result<u32, String> {
        let mut value = 0u32;
        for _ in 0..count {
            let ch = self
                .advance()
                .ok_or_else(|| format!("{}:{}: 十六进制转义不完整", span.line, span.column))?;
            let digit = ch
                .to_digit(16)
                .ok_or_else(|| format!("{}:{}: 无效的十六进制转义", span.line, span.column))?;
            value = value * 16 + digit;
        }
        Ok(value)
    }

    fn is_raw_string_start(&self) -> bool {
        let mut offset = 1usize;
        while self.peek_n(offset) == Some('#') {
            offset += 1;
        }
        matches!(self.peek_n(offset), Some('\'') | Some('"'))
            && (offset > 1 || matches!(self.peek_n(1), Some('\'') | Some('"')))
    }

    fn scan_raw_string(&mut self, span: Span) -> Result<String, String> {
        self.advance();
        let mut hashes = 0usize;
        while self.peek() == Some('#') {
            hashes += 1;
            self.advance();
        }
        let quote = self
            .advance()
            .ok_or_else(|| format!("{}:{}: 原始字符串缺少引号", span.line, span.column))?;
        let mut out = String::new();
        while let Some(ch) = self.advance() {
            if ch == quote {
                let mut matched = 0usize;
                while matched < hashes && self.peek_n(matched) == Some('#') {
                    matched += 1;
                }
                if matched == hashes {
                    for _ in 0..hashes {
                        self.advance();
                    }
                    return Ok(out);
                }
                out.push(ch);
                for _ in 0..matched {
                    out.push('#');
                    self.advance();
                }
            } else {
                out.push(ch);
            }
        }
        Err(format!("{}:{}: 原始字符串没有闭合", span.line, span.column))
    }

    fn skip_line_comment(&mut self) {
        while self.peek().is_some_and(|c| c != '\n') {
            self.advance();
        }
    }

    fn skip_block_comment(&mut self) -> Result<(), String> {
        let start = self.span();
        self.advance();
        self.advance();
        let mut depth = 1usize;
        while self.pos < self.chars.len() {
            if self.starts_with("/*") {
                self.advance();
                self.advance();
                depth += 1;
            } else if self.starts_with("*/") {
                self.advance();
                self.advance();
                depth -= 1;
                if depth == 0 {
                    return Ok(());
                }
            } else if self.peek() == Some('\n') {
                self.scan_newline();
            } else {
                self.advance();
            }
        }
        Err(format!("{}:{}: 多行注释没有闭合", start.line, start.column))
    }

    fn starts_with(&self, text: &str) -> bool {
        let chars: Vec<char> = text.chars().collect();
        self.chars
            .get(self.pos..self.pos + chars.len())
            .is_some_and(|s| s == chars)
    }
    fn peek(&self) -> Option<char> {
        self.chars.get(self.pos).copied()
    }
    fn peek_n(&self, n: usize) -> Option<char> {
        self.chars.get(self.pos + n).copied()
    }
    fn span(&self) -> Span {
        Span {
            line: self.line,
            column: self.column,
        }
    }
    fn advance(&mut self) -> Option<char> {
        let ch = self.peek()?;
        self.pos += 1;
        if ch == '\n' {
            self.line += 1;
            self.column = 1;
        } else {
            self.column += 1;
        }
        Some(ch)
    }
    fn push(&mut self, kind: TokenKind, span: Span) {
        self.tokens.push(Token { kind, span });
    }
}

fn is_ident_start(ch: char) -> bool {
    ch == '_' || ch.is_alphabetic()
}
fn is_ident_continue(ch: char) -> bool {
    ch == '_' || ch.is_alphanumeric()
}

fn validate_integer_literal(raw: &str, base: u32, span: Span) -> Result<(), String> {
    let digits: Vec<char> = raw.chars().skip(2).collect();
    if digits.is_empty() {
        return Err(format!(
            "{}:{}: {base} 进制整数缺少数字：`{raw}`",
            span.line, span.column
        ));
    }
    for (index, ch) in digits.iter().copied().enumerate() {
        if ch == '_' {
            let prev_ok = index > 0 && digits[index - 1].is_digit(base);
            let next_ok = index + 1 < digits.len() && digits[index + 1].is_digit(base);
            if !prev_ok || !next_ok {
                return Err(format!(
                    "{}:{}: 数字字面量 `{raw}` 中下划线位置无效",
                    span.line, span.column
                ));
            }
        } else if !ch.is_digit(base) {
            return Err(format!(
                "{}:{}: `{raw}` 不是有效的 {base} 进制整数",
                span.line, span.column
            ));
        }
    }
    Ok(())
}

fn validate_decimal_literal(raw: &str, span: Span) -> Result<(), String> {
    let chars: Vec<char> = raw.chars().collect();
    for (index, ch) in chars.iter().copied().enumerate() {
        if ch == '_' {
            let prev_ok = index > 0 && chars[index - 1].is_ascii_digit();
            let next_ok = index + 1 < chars.len() && chars[index + 1].is_ascii_digit();
            if !prev_ok || !next_ok {
                return Err(format!(
                    "{}:{}: 数字字面量 `{raw}` 中下划线位置无效",
                    span.line, span.column
                ));
            }
        }
    }
    if let Some(exponent) = chars.iter().position(|c| *c == 'e' || *c == 'E') {
        if chars[exponent + 1..].iter().any(|c| *c == 'e' || *c == 'E') {
            return Err(format!(
                "{}:{}: 浮点指数格式无效：`{raw}`",
                span.line, span.column
            ));
        }
        let mut start = exponent + 1;
        if matches!(chars.get(start), Some('+') | Some('-')) {
            start += 1;
        }
        if start >= chars.len() || !chars[start..].iter().any(|c| c.is_ascii_digit()) {
            return Err(format!(
                "{}:{}: 浮点指数缺少数字：`{raw}`",
                span.line, span.column
            ));
        }
    }
    Ok(())
}
