use crate::ast::{ActionExpr, Attr, Element, Expr, Node, Template};
use crate::error::{BladeError, Result, Span};
use crate::lexer::{Token, TokenKind, tokenize};
use crate::style::parse_classes;

pub fn parse_template(name: &str, source: &str) -> Result<Template> {
    let tokens = tokenize(name, source)?;
    let mut parser = Parser {
        file: name,
        tokens,
        idx: 0,
        extends: None,
        props: Vec::new(),
    };
    let nodes = parser.parse_nodes(&[])?;
    Ok(Template {
        name: name.to_string(),
        extends: parser.extends,
        props: parser.props,
        nodes,
    })
}

struct Parser<'a> {
    file: &'a str,
    tokens: Vec<Token>,
    idx: usize,
    extends: Option<String>,
    props: Vec<String>,
}

impl<'a> Parser<'a> {
    fn peek(&self) -> Option<&Token> {
        self.tokens.get(self.idx)
    }

    fn next(&mut self) -> Option<Token> {
        if self.idx < self.tokens.len() {
            let tok = self.tokens[self.idx].clone();
            self.idx += 1;
            Some(tok)
        } else {
            None
        }
    }

    fn err(&self, span: Span, msg: impl Into<String>) -> BladeError {
        BladeError::Syntax {
            file: self.file.to_string(),
            span,
            message: msg.into(),
        }
    }

    fn parse_nodes(&mut self, stop_directives: &[&str]) -> Result<Vec<Node>> {
        let mut nodes = Vec::new();
        while let Some(tok) = self.peek() {
            match &tok.kind {
                TokenKind::CloseTag(_) => break,
                TokenKind::Directive { name, .. } if stop_directives.iter().any(|s| s == name) => {
                    break;
                }
                _ => {}
            }

            let tok = self.next().unwrap();
            match tok.kind {
                TokenKind::Text(t) => {
                    if !t.trim().is_empty() {
                        nodes.push(Node::Text(normalize_text(&t)));
                    }
                }
                TokenKind::Echo(expr_str) => {
                    let expr = parse_expr(self.file, tok.span, &expr_str)?;
                    nodes.push(Node::Interpolation(expr));
                }
                TokenKind::OpenTag {
                    name,
                    raw_attrs,
                    self_closing,
                } => {
                    if name == "slot" {
                        let attrs = parse_attrs(self.file, tok.span, &raw_attrs)?;
                        let slot_name = attrs.iter().find_map(|a| match a {
                            Attr::Static { name, value } if name == "name" => Some(value.clone()),
                            _ => None,
                        });
                        if !self_closing {
                            self.expect_close_tag(&name, tok.span)?;
                        }
                        nodes.push(Node::Slot {
                            name: slot_name,
                            span: tok.span,
                        });
                        continue;
                    }

                    let attrs = parse_attrs(self.file, tok.span, &raw_attrs)?;
                    let class_str = attrs
                        .iter()
                        .find_map(|a| match a {
                            Attr::Static { name, value } if name == "class" => Some(value.as_str()),
                            _ => None,
                        })
                        .unwrap_or("");
                    let style = parse_classes(class_str);
                    let children = if self_closing {
                        Vec::new()
                    } else {
                        let inner = self.parse_nodes(&[])?;
                        self.expect_close_tag(&name, tok.span)?;
                        inner
                    };
                    let (tag, is_component) = if let Some(comp) = name.strip_prefix("x-") {
                        (comp.to_string(), true)
                    } else {
                        (name, false)
                    };
                    nodes.push(Node::Element(Element {
                        tag,
                        is_component,
                        attrs,
                        style,
                        children,
                        span: tok.span,
                    }));
                }
                TokenKind::Directive { name, args } => {
                    if let Some(node) = self.parse_directive(name, args, tok.span)? {
                        nodes.push(node);
                    }
                }
                TokenKind::CloseTag(tag) => {
                    return Err(self.err(tok.span, format!("Unexpected closing tag `</{tag}>`")));
                }
            }
        }
        Ok(nodes)
    }

    fn expect_close_tag(&mut self, expected: &str, open_span: Span) -> Result<()> {
        match self.next() {
            Some(Token {
                kind: TokenKind::CloseTag(actual),
                span,
            }) if actual == expected => {
                let _ = span;
                Ok(())
            }
            Some(Token {
                kind: TokenKind::CloseTag(actual),
                span,
            }) => Err(self.err(
                span,
                format!("Mismatched closing tag `</{actual}>`, expected `</{expected}>`"),
            )),
            _ => Err(self.err(open_span, format!("Unclosed element `<{expected}>`"))),
        }
    }

    fn parse_directive(
        &mut self,
        name: String,
        args: Option<String>,
        span: Span,
    ) -> Result<Option<Node>> {
        match name.as_str() {
            "extends" => {
                let raw =
                    args.ok_or_else(|| self.err(span, "`@extends` requires a layout name"))?;
                self.extends = Some(strip_quotes(&raw));
                Ok(None)
            }
            "props" => {
                let raw = args.ok_or_else(|| self.err(span, "`@props` requires a list"))?;
                let inner = raw.trim().trim_start_matches('[').trim_end_matches(']');
                for item in inner.split(',') {
                    let clean = strip_quotes(item.trim());
                    if !clean.is_empty() {
                        self.props.push(clean);
                    }
                }
                Ok(None)
            }
            "yield" => {
                let raw = args.ok_or_else(|| self.err(span, "`@yield` requires a section name"))?;
                let mut parts = raw.splitn(2, ',');
                let sec = strip_quotes(parts.next().unwrap_or("").trim());
                let default = parts.next().map(|s| strip_quotes(s.trim()));
                Ok(Some(Node::Yield {
                    name: sec,
                    default,
                    span,
                }))
            }
            "section" => {
                let raw =
                    args.ok_or_else(|| self.err(span, "`@section` requires a section name"))?;
                let sec_name = strip_quotes(&raw);
                let body = self.parse_nodes(&["endsection"])?;
                self.consume_directive("endsection", span)?;
                Ok(Some(Node::Section {
                    name: sec_name,
                    body,
                    span,
                }))
            }
            "if" => {
                let cond_str = args.ok_or_else(|| self.err(span, "`@if` requires a condition"))?;
                let cond = parse_expr(self.file, span, &cond_str)?;
                let mut branches = Vec::new();
                let first_body = self.parse_nodes(&["elseif", "else", "endif"])?;
                branches.push((cond, first_body));

                let mut else_branch = Vec::new();
                loop {
                    let next = self.next().ok_or_else(|| {
                        self.err(span, "Unclosed `@if` block (expected `@endif`)")
                    })?;
                    match next.kind {
                        TokenKind::Directive {
                            name: ref d,
                            args: ref a,
                        } if d == "elseif" => {
                            let c_str = a.as_deref().ok_or_else(|| {
                                self.err(next.span, "`@elseif` requires a condition")
                            })?;
                            let c = parse_expr(self.file, next.span, c_str)?;
                            let b = self.parse_nodes(&["elseif", "else", "endif"])?;
                            branches.push((c, b));
                        }
                        TokenKind::Directive { name: ref d, .. } if d == "else" => {
                            else_branch = self.parse_nodes(&["endif"])?;
                            self.consume_directive("endif", span)?;
                            break;
                        }
                        TokenKind::Directive { name: ref d, .. } if d == "endif" => break,
                        _ => {
                            return Err(self.err(next.span, "Unexpected token inside `@if` block"));
                        }
                    }
                }
                Ok(Some(Node::If {
                    branches,
                    else_branch,
                    span,
                }))
            }
            "foreach" => {
                let raw =
                    args.ok_or_else(|| self.err(span, "`@foreach` requires `($items as $item)`"))?;
                let (collection, index_var, item_var) =
                    parse_foreach_header(self.file, span, &raw)?;
                let body = self.parse_nodes(&["endforeach"])?;
                self.consume_directive("endforeach", span)?;
                Ok(Some(Node::ForEach {
                    collection,
                    item_var,
                    index_var,
                    body,
                    span,
                }))
            }
            "forelse" => {
                let raw =
                    args.ok_or_else(|| self.err(span, "`@forelse` requires `($items as $item)`"))?;
                let (collection, index_var, item_var) =
                    parse_foreach_header(self.file, span, &raw)?;
                let body = self.parse_nodes(&["empty", "endforelse"])?;
                let mut empty = Vec::new();
                let next = self.next().ok_or_else(|| {
                    self.err(span, "Unclosed `@forelse` block (expected `@endforelse`)")
                })?;
                match next.kind {
                    TokenKind::Directive { name: ref d, .. } if d == "empty" => {
                        empty = self.parse_nodes(&["endforelse"])?;
                        self.consume_directive("endforelse", span)?;
                    }
                    TokenKind::Directive { name: ref d, .. } if d == "endforelse" => {}
                    _ => {
                        return Err(self.err(next.span, "Expected `@empty` or `@endforelse`"));
                    }
                }
                Ok(Some(Node::ForElse {
                    collection,
                    item_var,
                    index_var,
                    body,
                    empty,
                    span,
                }))
            }
            other => Err(self.err(
                span,
                format!("Unknown or misplaced Blade directive `@{other}`"),
            )),
        }
    }

    fn consume_directive(&mut self, expected: &str, open_span: Span) -> Result<()> {
        match self.next() {
            Some(Token {
                kind: TokenKind::Directive { name, .. },
                ..
            }) if name == expected => Ok(()),
            _ => Err(self.err(open_span, format!("Expected `@{expected}`"))),
        }
    }
}

fn normalize_text(raw: &str) -> String {
    let mut out = String::new();
    let mut prev_ws = false;
    for ch in raw.trim().chars() {
        if ch.is_whitespace() {
            if !prev_ws {
                out.push(' ');
                prev_ws = true;
            }
        } else {
            out.push(ch);
            prev_ws = false;
        }
    }
    out
}

fn strip_quotes(s: &str) -> String {
    let t = s.trim();
    if (t.starts_with('\'') && t.ends_with('\'')) || (t.starts_with('"') && t.ends_with('"')) {
        t[1..t.len().saturating_sub(1)].to_string()
    } else {
        t.to_string()
    }
}

fn parse_foreach_header(
    file: &str,
    span: Span,
    raw: &str,
) -> Result<(Expr, Option<String>, String)> {
    let parts: Vec<&str> = raw.split(" as ").collect();
    if parts.len() != 2 {
        return Err(BladeError::Syntax {
            file: file.to_string(),
            span,
            message: format!("Invalid loop header `{raw}`, expected `$collection as $item`"),
        });
    }
    let collection = parse_expr(file, span, parts[0].trim())?;
    let rhs = parts[1].trim();
    if let Some((idx, item)) = rhs.split_once("=>") {
        let idx_name = idx.trim().trim_start_matches('$').to_string();
        let item_name = item.trim().trim_start_matches('$').to_string();
        Ok((collection, Some(idx_name), item_name))
    } else {
        let item_name = rhs.trim_start_matches('$').to_string();
        Ok((collection, None, item_name))
    }
}

fn parse_attrs(file: &str, span: Span, raw: &str) -> Result<Vec<Attr>> {
    let mut attrs = Vec::new();
    let bytes = raw.as_bytes();
    let mut i = 0;

    while i < bytes.len() {
        while i < bytes.len() && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        if i >= bytes.len() {
            break;
        }
        let name_start = i;
        while i < bytes.len() && !bytes[i].is_ascii_whitespace() && bytes[i] != b'=' {
            i += 1;
        }
        let raw_name = &raw[name_start..i];
        while i < bytes.len() && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        if i < bytes.len() && bytes[i] == b'=' {
            i += 1;
            while i < bytes.len() && bytes[i].is_ascii_whitespace() {
                i += 1;
            }
            let value = if i < bytes.len() && (bytes[i] == b'"' || bytes[i] == b'\'') {
                let quote = bytes[i];
                i += 1;
                let v_start = i;
                while i < bytes.len() && bytes[i] != quote {
                    if bytes[i] == b'\\' && i + 1 < bytes.len() {
                        i += 2;
                    } else {
                        i += 1;
                    }
                }
                let val = raw[v_start..i].to_string();
                if i < bytes.len() {
                    i += 1;
                }
                val
            } else {
                let v_start = i;
                while i < bytes.len() && !bytes[i].is_ascii_whitespace() {
                    i += 1;
                }
                raw[v_start..i].to_string()
            };

            if let Some(dyn_name) = raw_name.strip_prefix(':') {
                let expr = parse_expr(file, span, &value)?;
                attrs.push(Attr::Dynamic {
                    name: dyn_name.to_string(),
                    expr,
                });
            } else if let Some(evt_name) = raw_name.strip_prefix('@') {
                let action = parse_action(file, span, &value)?;
                attrs.push(Attr::Event {
                    name: evt_name.to_string(),
                    action,
                });
            } else {
                attrs.push(Attr::Static {
                    name: raw_name.to_string(),
                    value,
                });
            }
        } else {
            attrs.push(Attr::Flag {
                name: raw_name.to_string(),
            });
        }
    }

    Ok(attrs)
}

fn parse_action(file: &str, span: Span, raw: &str) -> Result<ActionExpr> {
    let expr = parse_expr(file, span, raw)?;
    match expr {
        Expr::Call { name, args } => Ok(ActionExpr { name, args }),
        Expr::Var(name) => Ok(ActionExpr {
            name,
            args: Vec::new(),
        }),
        _ => Err(BladeError::Syntax {
            file: file.to_string(),
            span,
            message: format!("Expected action call in event handler, got `{raw}`"),
        }),
    }
}

/// Recursive-descent parser for clean Blade expressions:
/// `$item.title`, `'hello ' . $name`, `$a == $b`, `!$loading`, `go('/movie/' . $item.id)`
pub fn parse_expr(file: &str, span: Span, input: &str) -> Result<Expr> {
    let mut p = ExprParser {
        file,
        span,
        src: input.trim(),
        pos: 0,
    };
    let expr = p.parse_equality()?;
    p.skip_ws();
    if p.pos < p.src.len() {
        return Err(BladeError::Syntax {
            file: file.to_string(),
            span,
            message: format!(
                "Unexpected trailing tokens `{}` in expression",
                &p.src[p.pos..]
            ),
        });
    }
    Ok(expr)
}

struct ExprParser<'a> {
    file: &'a str,
    span: Span,
    src: &'a str,
    pos: usize,
}

impl<'a> ExprParser<'a> {
    fn rest(&self) -> &'a str {
        &self.src[self.pos..]
    }

    fn skip_ws(&mut self) {
        while let Some(ch) = self.rest().chars().next() {
            if ch.is_whitespace() {
                self.pos += ch.len_utf8();
            } else {
                break;
            }
        }
    }

    fn err(&self, msg: impl Into<String>) -> BladeError {
        BladeError::Syntax {
            file: self.file.to_string(),
            span: self.span,
            message: msg.into(),
        }
    }

    fn parse_equality(&mut self) -> Result<Expr> {
        let mut left = self.parse_concat()?;
        loop {
            self.skip_ws();
            if self.rest().starts_with("==") {
                self.pos += 2;
                let right = self.parse_concat()?;
                left = Expr::Eq(Box::new(left), Box::new(right));
            } else if self.rest().starts_with("!=") {
                self.pos += 2;
                let right = self.parse_concat()?;
                left = Expr::Neq(Box::new(left), Box::new(right));
            } else {
                break;
            }
        }
        Ok(left)
    }

    fn parse_concat(&mut self) -> Result<Expr> {
        let mut left = self.parse_unary()?;
        loop {
            self.skip_ws();
            // PHP/Blade concat `.` (when followed by whitespace, quote, or `$`) or `+`
            if self.rest().starts_with('+') {
                self.pos += 1;
                let right = self.parse_unary()?;
                left = Expr::Concat(Box::new(left), Box::new(right));
            } else if self.rest().starts_with('.') {
                let next_ch = self.rest()[1..].chars().next();
                if matches!(next_ch, Some(c) if c.is_whitespace() || c == '\'' || c == '"' || c == '$')
                {
                    self.pos += 1;
                    let right = self.parse_unary()?;
                    left = Expr::Concat(Box::new(left), Box::new(right));
                } else {
                    break;
                }
            } else {
                break;
            }
        }
        Ok(left)
    }

    fn parse_unary(&mut self) -> Result<Expr> {
        self.skip_ws();
        if self.rest().starts_with('!') {
            self.pos += 1;
            let inner = self.parse_unary()?;
            return Ok(Expr::Not(Box::new(inner)));
        }
        self.parse_postfix()
    }

    fn parse_postfix(&mut self) -> Result<Expr> {
        let mut expr = self.parse_primary()?;
        loop {
            // Field access: `.field` or `->field` (tightly bound, no leading whitespace before `.`)
            if self.rest().starts_with('.')
                && self.rest()[1..]
                    .chars()
                    .next()
                    .is_some_and(|c| c.is_ascii_alphabetic() || c == '_')
            {
                self.pos += 1;
                let field = self.read_ident();
                expr = Expr::Field(Box::new(expr), field);
            } else if self.rest().starts_with("->") {
                self.pos += 2;
                let field = self.read_ident();
                expr = Expr::Field(Box::new(expr), field);
            } else {
                break;
            }
        }
        Ok(expr)
    }

    fn parse_primary(&mut self) -> Result<Expr> {
        self.skip_ws();
        let rest = self.rest();
        if rest.is_empty() {
            return Err(self.err("Unexpected end of expression"));
        }

        // Parenthesized expression
        if rest.starts_with('(') {
            self.pos += 1;
            let inner = self.parse_equality()?;
            self.skip_ws();
            if !self.rest().starts_with(')') {
                return Err(self.err("Expected `)` in expression"));
            }
            self.pos += 1;
            return Ok(inner);
        }

        // String literal
        if rest.starts_with('\'') || rest.starts_with('"') {
            let quote = rest.as_bytes()[0];
            self.pos += 1;
            let mut s = String::new();
            while self.pos < self.src.len() {
                let ch = self.rest().chars().next().unwrap();
                self.pos += ch.len_utf8();
                if ch == '\\' {
                    if let Some(esc) = self.rest().chars().next() {
                        self.pos += esc.len_utf8();
                        s.push(esc);
                    }
                } else if ch as u8 == quote {
                    return Ok(Expr::StringLit(s));
                } else {
                    s.push(ch);
                }
            }
            return Err(self.err("Unclosed string literal"));
        }

        // Variable `$foo`
        if rest.starts_with('$') {
            self.pos += 1;
            let name = self.read_ident();
            if name.is_empty() {
                return Err(self.err("Expected variable name after `$`"));
            }
            return Ok(Expr::Var(name));
        }

        // Number literal
        if rest
            .chars()
            .next()
            .is_some_and(|c| c.is_ascii_digit() || c == '-')
        {
            let start = self.pos;
            if self.rest().starts_with('-') {
                self.pos += 1;
            }
            while self
                .rest()
                .chars()
                .next()
                .is_some_and(|c| c.is_ascii_digit() || c == '.')
            {
                self.pos += 1;
            }
            let num_str = &self.src[start..self.pos];
            let n = num_str
                .parse::<f64>()
                .map_err(|_| self.err(format!("Invalid number `{num_str}`")))?;
            return Ok(Expr::NumberLit(n));
        }

        // Identifier / keyword / function call
        let ident = self.read_ident();
        if ident.is_empty() {
            return Err(self.err(format!("Unexpected token `{rest}`")));
        }
        match ident.as_str() {
            "true" => return Ok(Expr::BoolLit(true)),
            "false" => return Ok(Expr::BoolLit(false)),
            "null" | "nil" => return Ok(Expr::Null),
            _ => {}
        }

        self.skip_ws();
        if self.rest().starts_with('(') {
            self.pos += 1;
            let mut args = Vec::new();
            loop {
                self.skip_ws();
                if self.rest().starts_with(')') {
                    self.pos += 1;
                    break;
                }
                args.push(self.parse_equality()?);
                self.skip_ws();
                if self.rest().starts_with(',') {
                    self.pos += 1;
                } else if self.rest().starts_with(')') {
                    self.pos += 1;
                    break;
                } else {
                    return Err(self.err(format!("Expected `,` or `)` in call `{ident}(...)`")));
                }
            }
            Ok(Expr::Call { name: ident, args })
        } else {
            Ok(Expr::Var(ident))
        }
    }

    fn read_ident(&mut self) -> String {
        let start = self.pos;
        while let Some(ch) = self.rest().chars().next() {
            if ch.is_ascii_alphanumeric() || ch == '_' {
                self.pos += ch.len_utf8();
            } else {
                break;
            }
        }
        self.src[start..self.pos].to_string()
    }
}
