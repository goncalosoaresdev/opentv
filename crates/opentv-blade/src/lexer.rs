use crate::error::{BladeError, Result, Span};

#[derive(Debug, Clone, PartialEq)]
pub enum TokenKind {
    /// Raw text between tags/directives.
    Text(String),
    /// `{{ expr }}`
    Echo(String),
    /// `@directive` with optional parenthesized arguments `@if(...)`.
    Directive { name: String, args: Option<String> },
    /// `<tag attr="val" ...>` or `<tag ... />`
    OpenTag {
        name: String,
        raw_attrs: String,
        self_closing: bool,
    },
    /// `</tag>`
    CloseTag(String),
}

#[derive(Debug, Clone)]
pub struct Token {
    pub kind: TokenKind,
    pub span: Span,
}

pub fn tokenize(file: &str, input: &str) -> Result<Vec<Token>> {
    let mut lexer = Lexer {
        file,
        src: input,
        bytes: input.as_bytes(),
        pos: 0,
        line: 1,
        col: 1,
    };
    lexer.run()
}

struct Lexer<'a> {
    file: &'a str,
    src: &'a str,
    bytes: &'a [u8],
    pos: usize,
    line: usize,
    col: usize,
}

impl<'a> Lexer<'a> {
    fn span(&self) -> Span {
        Span {
            line: self.line,
            col: self.col,
        }
    }

    fn err(&self, span: Span, msg: impl Into<String>) -> BladeError {
        BladeError::Syntax {
            file: self.file.to_string(),
            span,
            message: msg.into(),
        }
    }

    fn peek(&self) -> Option<u8> {
        self.bytes.get(self.pos).copied()
    }

    fn starts_with(&self, s: &str) -> bool {
        self.src[self.pos..].starts_with(s)
    }

    fn bump(&mut self) -> Option<char> {
        let ch = self.src[self.pos..].chars().next()?;
        self.pos += ch.len_utf8();
        if ch == '\n' {
            self.line += 1;
            self.col = 1;
        } else {
            self.col += 1;
        }
        Some(ch)
    }

    fn advance_str(&mut self, s: &str) {
        for _ in s.chars() {
            self.bump();
        }
    }

    fn run(&mut self) -> Result<Vec<Token>> {
        let mut tokens = Vec::new();
        let mut text_buf = String::new();
        let mut text_span = self.span();

        let flush_text = |buf: &mut String, span: Span, out: &mut Vec<Token>| {
            if !buf.is_empty() {
                out.push(Token {
                    kind: TokenKind::Text(std::mem::take(buf)),
                    span,
                });
            }
        };

        while self.pos < self.bytes.len() {
            // Blade comment: {{-- ... --}}
            if self.starts_with("{{--") {
                flush_text(&mut text_buf, text_span, &mut tokens);
                let start = self.span();
                self.advance_str("{{--");
                let mut closed = false;
                while self.pos < self.bytes.len() {
                    if self.starts_with("--}}") {
                        self.advance_str("--}}");
                        closed = true;
                        break;
                    }
                    self.bump();
                }
                if !closed {
                    return Err(self.err(start, "Unclosed Blade comment `{{--`"));
                }
                text_span = self.span();
                continue;
            }

            // Echo interpolation: {{ expr }}
            if self.starts_with("{{") {
                flush_text(&mut text_buf, text_span, &mut tokens);
                let start = self.span();
                self.advance_str("{{");
                let content_start = self.pos;
                let mut closed = false;
                while self.pos < self.bytes.len() {
                    if self.starts_with("}}") {
                        let expr = self.src[content_start..self.pos].trim().to_string();
                        self.advance_str("}}");
                        tokens.push(Token {
                            kind: TokenKind::Echo(expr),
                            span: start,
                        });
                        closed = true;
                        break;
                    }
                    self.bump();
                }
                if !closed {
                    return Err(self.err(start, "Unclosed Blade echo `{{`"));
                }
                text_span = self.span();
                continue;
            }

            // Directive: @name or @name(...)
            if self.peek() == Some(b'@') && self.is_directive_start() {
                flush_text(&mut text_buf, text_span, &mut tokens);
                let tok = self.lex_directive()?;
                tokens.push(tok);
                text_span = self.span();
                continue;
            }

            // Closing tag: </name>
            if self.starts_with("</") {
                flush_text(&mut text_buf, text_span, &mut tokens);
                let tok = self.lex_close_tag()?;
                tokens.push(tok);
                text_span = self.span();
                continue;
            }

            // Opening tag: <name ...>
            if self.peek() == Some(b'<') && self.is_tag_start() {
                flush_text(&mut text_buf, text_span, &mut tokens);
                let tok = self.lex_open_tag()?;
                tokens.push(tok);
                text_span = self.span();
                continue;
            }

            if text_buf.is_empty() {
                text_span = self.span();
            }
            if let Some(ch) = self.bump() {
                text_buf.push(ch);
            }
        }

        flush_text(&mut text_buf, text_span, &mut tokens);
        Ok(tokens)
    }

    fn is_directive_start(&self) -> bool {
        let rest = &self.src[self.pos + 1..];
        rest.chars().next().is_some_and(|c| c.is_ascii_alphabetic())
    }

    fn is_tag_start(&self) -> bool {
        let rest = &self.src[self.pos + 1..];
        rest.chars().next().is_some_and(|c| c.is_ascii_alphabetic())
    }

    fn lex_directive(&mut self) -> Result<Token> {
        let start = self.span();
        self.bump(); // '@'
        let name_start = self.pos;
        while let Some(b) = self.peek() {
            if b.is_ascii_alphanumeric() || b == b'_' {
                self.bump();
            } else {
                break;
            }
        }
        let name = self.src[name_start..self.pos].to_string();

        // Directives that take parenthesized args may have optional spaces before `(`
        let saved_pos = self.pos;
        let saved_line = self.line;
        let saved_col = self.col;
        while let Some(b) = self.peek() {
            if b == b' ' || b == b'\t' {
                self.bump();
            } else {
                break;
            }
        }

        let args = if self.peek() == Some(b'(') {
            self.bump(); // '('
            let arg_start = self.pos;
            let mut depth = 1usize;
            let mut in_quote: Option<u8> = None;
            while self.pos < self.bytes.len() && depth > 0 {
                let b = self.bytes[self.pos];
                if let Some(q) = in_quote {
                    if b == b'\\' {
                        self.bump();
                        self.bump();
                        continue;
                    }
                    if b == q {
                        in_quote = None;
                    }
                    self.bump();
                } else {
                    match b {
                        b'\'' | b'"' => {
                            in_quote = Some(b);
                            self.bump();
                        }
                        b'(' => {
                            depth += 1;
                            self.bump();
                        }
                        b')' => {
                            depth -= 1;
                            if depth == 0 {
                                let inner = self.src[arg_start..self.pos].trim().to_string();
                                self.bump(); // ')'
                                return Ok(Token {
                                    kind: TokenKind::Directive {
                                        name,
                                        args: Some(inner),
                                    },
                                    span: start,
                                });
                            }
                            self.bump();
                        }
                        _ => {
                            self.bump();
                        }
                    }
                }
            }
            return Err(self.err(start, format!("Unclosed parentheses in `@{name}(...)`")));
        } else {
            // Rewind whitespace if no `(` followed
            self.pos = saved_pos;
            self.line = saved_line;
            self.col = saved_col;
            None
        };

        Ok(Token {
            kind: TokenKind::Directive { name, args },
            span: start,
        })
    }

    fn lex_close_tag(&mut self) -> Result<Token> {
        let start = self.span();
        self.advance_str("</");
        let name_start = self.pos;
        while let Some(b) = self.peek() {
            if b.is_ascii_alphanumeric() || b == b'-' || b == b'_' || b == b'.' {
                self.bump();
            } else {
                break;
            }
        }
        let name = self.src[name_start..self.pos].to_string();
        while let Some(b) = self.peek() {
            if b.is_ascii_whitespace() {
                self.bump();
            } else {
                break;
            }
        }
        if self.peek() != Some(b'>') {
            return Err(self.err(start, format!("Expected `>` to close `</{name}`")));
        }
        self.bump();
        Ok(Token {
            kind: TokenKind::CloseTag(name),
            span: start,
        })
    }

    fn lex_open_tag(&mut self) -> Result<Token> {
        let start = self.span();
        self.bump(); // '<'
        let name_start = self.pos;
        while let Some(b) = self.peek() {
            if b.is_ascii_alphanumeric() || b == b'-' || b == b'_' || b == b'.' {
                self.bump();
            } else {
                break;
            }
        }
        let name = self.src[name_start..self.pos].to_string();

        let attrs_start = self.pos;
        let mut in_quote: Option<u8> = None;
        while self.pos < self.bytes.len() {
            let b = self.bytes[self.pos];
            if let Some(q) = in_quote {
                if b == b'\\' {
                    self.bump();
                    self.bump();
                    continue;
                }
                if b == q {
                    in_quote = None;
                }
                self.bump();
            } else {
                match b {
                    b'\'' | b'"' => {
                        in_quote = Some(b);
                        self.bump();
                    }
                    b'>' => {
                        let raw = self.src[attrs_start..self.pos].trim();
                        let (raw_attrs, self_closing) =
                            if let Some(stripped) = raw.strip_suffix('/') {
                                (stripped.trim().to_string(), true)
                            } else {
                                (raw.to_string(), false)
                            };
                        self.bump(); // '>'
                        return Ok(Token {
                            kind: TokenKind::OpenTag {
                                name,
                                raw_attrs,
                                self_closing,
                            },
                            span: start,
                        });
                    }
                    _ => {
                        self.bump();
                    }
                }
            }
        }
        Err(self.err(start, format!("Unclosed tag `<{name}`")))
    }
}
