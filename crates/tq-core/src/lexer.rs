//! UTF-8 jq-token lexer with stable spans and deferred-family recognition.

use std::{ops::Range, sync::Arc};

use crate::{Diagnostic, DiagnosticClass, SourceFile, Span};

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct Token {
    pub(crate) kind: TokenKind,
    pub(crate) span: Span,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) enum TokenKind {
    Dot,
    DotDot,
    Question,
    LeftParen,
    RightParen,
    LeftBracket,
    RightBracket,
    LeftBrace,
    RightBrace,
    Colon,
    Semicolon,
    Comma,
    Pipe,
    Assign,
    Update,
    AddUpdate,
    SubtractUpdate,
    MultiplyUpdate,
    DivideUpdate,
    AlternativeUpdate,
    Alternative,
    Plus,
    Minus,
    Star,
    Slash,
    Percent,
    Equal,
    NotEqual,
    Less,
    LessEqual,
    Greater,
    GreaterEqual,
    If,
    Then,
    Elif,
    Else,
    End,
    And,
    Or,
    Not,
    As,
    Try,
    Catch,
    Reduce,
    Foreach,
    Label,
    Break,
    Def,
    Include,
    Import,
    Module,
    True,
    False,
    Null,
    Identifier(Arc<str>),
    Variable(Arc<str>),
    String(Arc<str>),
    StringStart,
    StringFragment(Arc<str>),
    StringEnd,
    InterpolationStart,
    InterpolationEnd,
    Number(Arc<str>),
    Format(Arc<str>),
    EndOfInput,
}

pub(crate) fn lex(source: &SourceFile) -> Result<Vec<Token>, Box<Diagnostic>> {
    Lexer {
        source,
        bytes: source.text().as_bytes(),
        index: 0,
        tokens: Vec::new(),
    }
    .run()
}

pub(crate) fn validate_utf8<'a>(
    bytes: &'a [u8],
    source_name: &str,
) -> Result<&'a str, Box<Diagnostic>> {
    std::str::from_utf8(bytes).map_err(|error| {
        let source = crate::SourceId::new(0);
        Box::new(
            Diagnostic::new(
                "TQ-LEX-UTF8-001",
                DiagnosticClass::Compile,
                format!("query {source_name:?} is not valid UTF-8"),
            )
            .at(
                Span::new(
                    source,
                    crate::offset_u64(error.valid_up_to()),
                    crate::offset_u64(error.valid_up_to().saturating_add(1)),
                ),
                "invalid UTF-8 byte",
            ),
        )
    })
}

struct Lexer<'a> {
    source: &'a SourceFile,
    bytes: &'a [u8],
    index: usize,
    tokens: Vec<Token>,
}

impl Lexer<'_> {
    fn run(mut self) -> Result<Vec<Token>, Box<Diagnostic>> {
        while self.index < self.bytes.len() {
            self.next_token()?;
        }
        let offset = crate::offset_u64(self.index);
        self.tokens.push(Token {
            kind: TokenKind::EndOfInput,
            span: Span::new(self.source.id(), offset, offset),
        });
        Ok(self.tokens)
    }

    #[allow(
        clippy::arithmetic_side_effects,
        reason = "Only matched bytes advance the cursor, bounded by the source slice length."
    )]
    fn advance(&mut self, count: usize) {
        debug_assert!(
            self.bytes
                .get(self.index..)
                .is_some_and(|tail| tail.len() >= count)
        );
        self.index += count;
    }

    #[allow(
        clippy::indexing_slicing,
        clippy::string_slice,
        reason = "Token endpoints are ordered ASCII delimiters or EOF in the same UTF-8 source."
    )]
    fn token_text(&self, start: usize, end: usize) -> &str {
        &self.source.text()[start..end]
    }

    fn next_token(&mut self) -> Result<(), Box<Diagnostic>> {
        let Some(&byte) = self.bytes.get(self.index) else {
            return Err(self.error("TQ-LEX-TOKEN-001", "unexpected end of query"));
        };
        match byte {
            byte if byte.is_ascii_whitespace() => self.advance(1),
            b'#' => self.comment(),
            b'.' => self.dot(),
            b'?' => self.single(TokenKind::Question),
            b'(' => self.single(TokenKind::LeftParen),
            b')' => self.single(TokenKind::RightParen),
            b'[' => self.single(TokenKind::LeftBracket),
            b']' => self.single(TokenKind::RightBracket),
            b'{' => self.single(TokenKind::LeftBrace),
            b'}' => self.single(TokenKind::RightBrace),
            b':' => self.single(TokenKind::Colon),
            b';' => self.single(TokenKind::Semicolon),
            b',' => self.single(TokenKind::Comma),
            b'|' => self.operator(b'=', TokenKind::Update, TokenKind::Pipe),
            b'+' => self.operator(b'=', TokenKind::AddUpdate, TokenKind::Plus),
            b'-' => self.operator(b'=', TokenKind::SubtractUpdate, TokenKind::Minus),
            b'*' => self.operator(b'=', TokenKind::MultiplyUpdate, TokenKind::Star),
            b'/' => self.slash(),
            b'%' => self.single(TokenKind::Percent),
            b'=' => self.operator(b'=', TokenKind::Equal, TokenKind::Assign),
            b'!' => self.required_operator(b'=', TokenKind::NotEqual)?,
            b'<' => self.operator(b'=', TokenKind::LessEqual, TokenKind::Less),
            b'>' => self.operator(b'=', TokenKind::GreaterEqual, TokenKind::Greater),
            b'"' => self.string()?,
            b'$' => self.variable()?,
            b'@' => self.format_string()?,
            byte if byte.is_ascii_digit() => self.number()?,
            byte if identifier_start(byte) => self.identifier()?,
            _ => return Err(self.error("TQ-LEX-TOKEN-001", "unexpected query character")),
        }
        Ok(())
    }

    fn comment(&mut self) {
        while self
            .bytes
            .get(self.index)
            .is_some_and(|&byte| byte != b'\n')
        {
            self.advance(1);
        }
    }

    fn dot(&mut self) {
        let start = self.index;
        self.advance(1);
        let kind = if self.take(b'.') {
            TokenKind::DotDot
        } else {
            TokenKind::Dot
        };
        self.push(start, kind);
    }

    fn slash(&mut self) {
        let start = self.index;
        self.advance(1);
        let kind = if self.take(b'/') {
            if self.take(b'=') {
                TokenKind::AlternativeUpdate
            } else {
                TokenKind::Alternative
            }
        } else if self.take(b'=') {
            TokenKind::DivideUpdate
        } else {
            TokenKind::Slash
        };
        self.push(start, kind);
    }

    fn operator(&mut self, second: u8, combined: TokenKind, single: TokenKind) {
        let start = self.index;
        self.advance(1);
        let kind = if self.take(second) { combined } else { single };
        self.push(start, kind);
    }

    fn required_operator(
        &mut self,
        second: u8,
        combined: TokenKind,
    ) -> Result<(), Box<Diagnostic>> {
        let start = self.index;
        self.advance(1);
        if !self.take(second) {
            return Err(self.error_at(
                "TQ-LEX-TOKEN-001",
                "expected '=' after '!'",
                start..self.index,
            ));
        }
        self.push(start, combined);
        Ok(())
    }

    fn single(&mut self, kind: TokenKind) {
        let start = self.index;
        self.advance(1);
        self.push(start, kind);
    }

    fn string(&mut self) -> Result<(), Box<Diagnostic>> {
        let start = self.index;
        self.advance(1);
        let opening_end = self.index;
        self.scan_string_fragment(start)?;
        if self.take(b'"') {
            let token = self.token_text(start, self.index);
            let decoded: String = serde_json::from_str(token).map_err(|_| {
                self.error_at(
                    "TQ-LEX-STRING-001",
                    "invalid string escape",
                    start..self.index,
                )
            })?;
            self.push(start, TokenKind::String(decoded.into()));
            return Ok(());
        }

        self.push_span(start, opening_end, TokenKind::StringStart);
        self.push_fragment(opening_end, self.index)?;
        loop {
            self.interpolation()?;
            let fragment_start = self.index;
            self.scan_string_fragment(start)?;
            self.push_fragment(fragment_start, self.index)?;
            if self.bytes.get(self.index) == Some(&b'"') {
                self.single(TokenKind::StringEnd);
                return Ok(());
            }
        }
    }

    // Stop before the closing quote or an unescaped interpolation marker.
    fn scan_string_fragment(&mut self, start: usize) -> Result<(), Box<Diagnostic>> {
        while let Some(&byte) = self.bytes.get(self.index) {
            match byte {
                b'"' => return Ok(()),
                b'\\' if self.bytes.get(self.index.saturating_add(1)) == Some(&b'(') => {
                    return Ok(());
                }
                b'\\' => self.index = self.index.saturating_add(2).min(self.bytes.len()),
                0..=0x1f => {
                    return Err(self.error_at(
                        "TQ-LEX-STRING-001",
                        "unescaped control byte in string",
                        start..self.index,
                    ));
                }
                _ => self.advance(1),
            }
        }
        Err(self.error_at(
            "TQ-LEX-STRING-001",
            "unterminated string",
            start..self.index,
        ))
    }

    fn interpolation(&mut self) -> Result<(), Box<Diagnostic>> {
        let start = self.index;
        self.advance(2);
        self.push(start, TokenKind::InterpolationStart);
        let mut depth = 1_usize;
        while let Some(&byte) = self.bytes.get(self.index) {
            match byte {
                b'(' => {
                    depth = depth.saturating_add(1);
                    self.single(TokenKind::LeftParen);
                }
                b')' if depth == 1 => {
                    let close = self.index;
                    self.advance(1);
                    self.push_span(close, self.index, TokenKind::InterpolationEnd);
                    return Ok(());
                }
                b')' => {
                    #[allow(
                        clippy::arithmetic_side_effects,
                        reason = "Depth starts at one and the preceding arm returns at one."
                    )]
                    {
                        depth -= 1;
                    }
                    self.single(TokenKind::RightParen);
                }
                _ => self.next_token()?,
            }
        }
        Err(self.error_at(
            "TQ-LEX-INTERPOLATION-001",
            "unterminated string interpolation",
            start..self.index,
        ))
    }

    fn push_fragment(&mut self, start: usize, end: usize) -> Result<(), Box<Diagnostic>> {
        let encoded = format!("\"{}\"", self.token_text(start, end));
        let decoded: String = serde_json::from_str(&encoded)
            .map_err(|_| self.error_at("TQ-LEX-STRING-001", "invalid string escape", start..end))?;
        self.push_span(start, end, TokenKind::StringFragment(decoded.into()));
        Ok(())
    }

    fn variable(&mut self) -> Result<(), Box<Diagnostic>> {
        let start = self.index;
        self.advance(1);
        let name_start = self.index;
        if !self
            .bytes
            .get(self.index)
            .is_some_and(|byte| identifier_start(*byte))
        {
            return Err(self.error_at(
                "TQ-LEX-VARIABLE-001",
                "expected variable name after '$'",
                start..self.index,
            ));
        }
        self.advance(1);
        while self
            .bytes
            .get(self.index)
            .is_some_and(|byte| identifier_continue(*byte))
        {
            self.advance(1);
        }
        self.qualified_tail(start)?;
        let name: Arc<str> = self.token_text(name_start, self.index).into();
        self.push(start, TokenKind::Variable(name));
        Ok(())
    }

    fn format_string(&mut self) -> Result<(), Box<Diagnostic>> {
        let start = self.index;
        self.advance(1);
        if !self
            .bytes
            .get(self.index)
            .is_some_and(|byte| identifier_start(*byte))
        {
            return Err(self.error_at(
                "TQ-LEX-FORMAT-001",
                "expected format name after '@'",
                start..self.index,
            ));
        }
        while self
            .bytes
            .get(self.index)
            .is_some_and(|byte| identifier_continue(*byte))
        {
            self.advance(1);
        }
        let name: Arc<str> = self.token_text(start, self.index).into();
        self.push(start, TokenKind::Format(name));
        Ok(())
    }

    fn number(&mut self) -> Result<(), Box<Diagnostic>> {
        let start = self.index;
        if !self.take(b'0') {
            self.take_digits();
        }
        if self.take(b'.') && !self.take_digits() {
            return Err(self.error_at(
                "TQ-LEX-NUMBER-001",
                "expected digits after decimal point",
                start..self.index,
            ));
        }
        if matches!(self.bytes.get(self.index), Some(b'e' | b'E')) {
            self.advance(1);
            if matches!(self.bytes.get(self.index), Some(b'+' | b'-')) {
                self.advance(1);
            }
            if !self.take_digits() {
                return Err(self.error_at(
                    "TQ-LEX-NUMBER-001",
                    "expected exponent digits",
                    start..self.index,
                ));
            }
        }
        let value: Arc<str> = self.token_text(start, self.index).into();
        self.push(start, TokenKind::Number(value));
        Ok(())
    }

    fn take_digits(&mut self) -> bool {
        let start = self.index;
        while self.bytes.get(self.index).is_some_and(u8::is_ascii_digit) {
            self.advance(1);
        }
        self.index != start
    }

    fn identifier(&mut self) -> Result<(), Box<Diagnostic>> {
        let start = self.index;
        self.advance(1);
        while self
            .bytes
            .get(self.index)
            .is_some_and(|byte| identifier_continue(*byte))
        {
            self.advance(1);
        }
        self.qualified_tail(start)?;
        let text = self.token_text(start, self.index);
        // Only an adjacent single dot starts a field name: `.and` versus `. and false`.
        let is_field = self.tokens.last().is_some_and(|token| {
            token.kind == TokenKind::Dot && token.span.end == crate::offset_u64(start)
        });
        let kind = match text {
            _ if is_field => TokenKind::Identifier(text.into()),
            "if" => TokenKind::If,
            "then" => TokenKind::Then,
            "elif" => TokenKind::Elif,
            "else" => TokenKind::Else,
            "end" => TokenKind::End,
            "and" => TokenKind::And,
            "or" => TokenKind::Or,
            "not" => TokenKind::Not,
            "as" => TokenKind::As,
            "try" => TokenKind::Try,
            "catch" => TokenKind::Catch,
            "reduce" => TokenKind::Reduce,
            "foreach" => TokenKind::Foreach,
            "def" => TokenKind::Def,
            "include" => TokenKind::Include,
            "import" => TokenKind::Import,
            "module" => TokenKind::Module,
            "true" => TokenKind::True,
            "false" => TokenKind::False,
            "null" => TokenKind::Null,
            "label" => TokenKind::Label,
            "break" => TokenKind::Break,
            _ => TokenKind::Identifier(text.into()),
        };
        self.push(start, kind);
        Ok(())
    }

    fn qualified_tail(&mut self, start: usize) -> Result<(), Box<Diagnostic>> {
        while self.bytes.get(self.index..self.index.saturating_add(2)) == Some(b"::") {
            self.advance(2);
            if !self
                .bytes
                .get(self.index)
                .is_some_and(|byte| identifier_start(*byte))
            {
                return Err(self.error_at(
                    "TQ-LEX-QUALIFIED-001",
                    "expected identifier after '::'",
                    start..self.index,
                ));
            }
            self.advance(1);
            while self
                .bytes
                .get(self.index)
                .is_some_and(|byte| identifier_continue(*byte))
            {
                self.advance(1);
            }
        }
        Ok(())
    }

    fn take(&mut self, byte: u8) -> bool {
        if self.bytes.get(self.index) == Some(&byte) {
            self.advance(1);
            true
        } else {
            false
        }
    }

    fn push(&mut self, start: usize, kind: TokenKind) {
        self.push_span(start, self.index, kind);
    }

    fn push_span(&mut self, start: usize, end: usize, kind: TokenKind) {
        self.tokens.push(Token {
            kind,
            span: Span::new(
                self.source.id(),
                crate::offset_u64(start),
                crate::offset_u64(end),
            ),
        });
    }

    fn error(&self, code: &str, message: &str) -> Box<Diagnostic> {
        self.error_at(code, message, self.index..self.index.saturating_add(1))
    }

    fn error_at(&self, code: &str, message: &str, range: Range<usize>) -> Box<Diagnostic> {
        Box::new(Diagnostic::new(code, DiagnosticClass::Compile, message).at(
            Span::new(
                self.source.id(),
                crate::offset_u64(range.start),
                crate::offset_u64(range.end),
            ),
            message,
        ))
    }
}

const fn identifier_start(byte: u8) -> bool {
    byte.is_ascii_alphabetic() || byte == b'_'
}

const fn identifier_continue(byte: u8) -> bool {
    identifier_start(byte) || byte.is_ascii_digit()
}

#[cfg(test)]
mod tests {
    use crate::{SourceFile, SourceId};

    use super::{TokenKind, lex, validate_utf8};

    #[test]
    fn tokenizes_operators_strings_comments_and_spans() {
        let source = SourceFile::new(
            SourceId::new(7),
            "query",
            ".a //= \"x\\n\" # comment\n| $v?",
        );
        let tokens = lex(&source).unwrap();
        assert!(matches!(tokens[0].kind, TokenKind::Dot));
        assert!(matches!(tokens[2].kind, TokenKind::AlternativeUpdate));
        assert_eq!(tokens[0].span.start, 0);
        assert!(matches!(&tokens[3].kind, TokenKind::String(value) if &**value == "x\n"));
        assert!(matches!(&tokens[5].kind, TokenKind::Variable(value) if &**value == "v"));
    }

    #[test]
    fn tokenizes_function_module_and_qualified_names() {
        let source = SourceFile::new(
            SourceId::new(3),
            "module-query",
            "def f($x): $x; import \"lib\" as m; m::f($m::data)",
        );
        let tokens = lex(&source).unwrap();
        assert!(matches!(tokens[0].kind, TokenKind::Def));
        assert!(
            tokens
                .iter()
                .any(|token| matches!(&token.kind, TokenKind::Import))
        );
        assert!(
            tokens.iter().any(
                |token| matches!(&token.kind, TokenKind::Identifier(name) if &**name == "m::f")
            )
        );
        assert!(
            tokens.iter().any(
                |token| matches!(&token.kind, TokenKind::Variable(name) if &**name == "m::data")
            )
        );
    }

    #[test]
    fn rejects_invalid_utf8_and_recognizes_fold_tokens() {
        assert!(validate_utf8(&[0xff], "query").is_err());
        let source = SourceFile::new(
            SourceId::new(0),
            "query",
            "reduce . as $x (0; .) foreach . as $x (0; .; .)",
        );
        let tokens = lex(&source).unwrap();
        assert!(matches!(tokens[0].kind, TokenKind::Reduce));
        assert!(
            tokens
                .iter()
                .any(|token| matches!(token.kind, TokenKind::Foreach))
        );
    }

    #[test]
    fn tokenizes_nested_interpolation_and_preserves_escaped_markers() {
        let source = SourceFile::new(
            SourceId::new(0),
            "query",
            "\"a=\\(1, \"b=\\(.)\") literal=\\\\(x)\"",
        );
        let tokens = lex(&source).unwrap();
        assert!(matches!(tokens[0].kind, TokenKind::StringStart));
        assert_eq!(
            tokens
                .iter()
                .filter(|token| matches!(token.kind, TokenKind::InterpolationStart))
                .count(),
            2
        );
        assert!(tokens.iter().any(|token| {
            matches!(&token.kind, TokenKind::StringFragment(value) if value.contains("literal=\\(x)"))
        }));
        assert!(matches!(
            tokens.iter().rev().nth(1).unwrap().kind,
            TokenKind::StringEnd
        ));
    }

    #[test]
    fn tokenizes_format_names_and_adjacent_templates_with_spans() {
        let source = SourceFile::new(SourceId::new(0), "query", "@base64 | @uri \"q=\\(.)\"");
        let tokens = lex(&source).unwrap();
        assert!(matches!(&tokens[0].kind, TokenKind::Format(name) if &**name == "@base64"));
        assert_eq!((tokens[0].span.start, tokens[0].span.end), (0, 7));
        assert!(matches!(&tokens[2].kind, TokenKind::Format(name) if &**name == "@uri"));
        assert!(matches!(tokens[3].kind, TokenKind::StringStart));
    }

    #[test]
    fn golden_covers_every_mvp_token_family() {
        let source = SourceFile::new(
            SourceId::new(1),
            "query",
            ". .. ? ( ) [ ] { } : ; , | = |= += -= *= /= //= // + - * / % == != < <= > >= if then elif else end and or not as try catch true false null name $v \"s\" 12 def",
        );
        let tokens = lex(&source).unwrap();
        assert_eq!(tokens.len(), 52);
        assert!(matches!(tokens[0].kind, TokenKind::Dot));
        assert!(matches!(tokens[1].kind, TokenKind::DotDot));
        assert!(matches!(tokens[14].kind, TokenKind::Update));
        assert!(matches!(tokens[19].kind, TokenKind::AlternativeUpdate));
        assert!(matches!(tokens[31].kind, TokenKind::GreaterEqual));
        assert!(matches!(&tokens[46].kind, TokenKind::Identifier(name) if &**name == "name"));
        assert!(matches!(&tokens[47].kind, TokenKind::Variable(name) if &**name == "v"));
        assert!(matches!(&tokens[48].kind, TokenKind::String(value) if &**value == "s"));
        assert!(matches!(&tokens[49].kind, TokenKind::Number(value) if &**value == "12"));
        assert!(matches!(tokens[50].kind, TokenKind::Def));
        assert!(matches!(tokens[51].kind, TokenKind::EndOfInput));
        assert!(
            tokens
                .windows(2)
                .all(|pair| pair[0].span.end <= pair[1].span.start)
        );
    }

    #[test]
    fn malformed_literals_retain_their_diagnostic_byte_ranges() {
        for (query, code, range) in [
            (" 1.", "TQ-LEX-NUMBER-001", 1..3),
            (" 2.5e-", "TQ-LEX-NUMBER-001", 1..6),
            (r#""é\(.label)\q""#, "TQ-LEX-STRING-001", 12..14),
            (r#""é\(.label"#, "TQ-LEX-INTERPOLATION-001", 3..11),
        ] {
            let source = SourceFile::new(SourceId::new(1), "query", query);
            let error = lex(&source).unwrap_err();
            let span = error.labels[0].span;
            assert_eq!(
                (error.code.as_str(), span.start..span.end),
                (code, range),
                "{query}"
            );
        }
    }

    #[test]
    fn rejects_malformed_strings_numbers_variables_and_characters() {
        for query in ["\"unterminated", "1.", "$", "@"] {
            let source = SourceFile::new(SourceId::new(0), "query", query);
            assert!(lex(&source).is_err(), "{query}");
        }
    }
}
