//! jq MVP parser with explicit precedence and heap-backed expression continuations.

#[path = "parser_machine.rs"]
mod machine;
#[path = "parser_owned.rs"]
mod owned;

use std::{collections::BTreeMap, sync::Arc};

use crate::{
    Diagnostic, DiagnosticClass, Label, Number, Parsed, Query, SourceFile, SourceId, Span, Value,
    ast::{
        Access, AssignmentOperator, BinaryOperator, BindingPattern, BindingPatternEntry, Expr,
        ExprKind, FunctionParameter, ParameterKind, UnaryOperator,
    },
    format,
    lexer::{Token, TokenKind, lex, validate_utf8},
};

/// Parses a UTF-8 jq filter into the parsed typestate phase.
///
/// # Errors
///
/// Returns a source-spanned lexical, syntax, numeric, or deferred-capability diagnostic.
pub fn parse(source: &str) -> Result<Query<Parsed>, Box<Diagnostic>> {
    parse_named("<query>", source)
}

/// Parses named UTF-8 query bytes, rejecting invalid UTF-8 without panicking.
///
/// # Errors
///
/// Returns a source-spanned lexical, syntax, numeric, or deferred-capability diagnostic.
pub fn parse_bytes(name: &str, bytes: &[u8]) -> Result<Query<Parsed>, Box<Diagnostic>> {
    parse_named(name, validate_utf8(bytes, name)?)
}

/// Parses a query together with a jq startup file while retaining source spans.
///
/// Startup files contribute definitions before the command-line filter. Their
/// source identity and line offsets remain independent so `__loc__` reports
/// the startup path for startup definitions and the top-level query for the
/// command-line filter.
///
/// # Errors
///
/// Returns a source-spanned UTF-8, lexical, syntax, numeric, or deferred-
/// capability diagnostic from either source.
pub fn parse_with_startup(
    name: &str,
    bytes: &[u8],
    startup_name: &str,
    startup_bytes: &[u8],
) -> Result<Query<Parsed>, Box<Diagnostic>> {
    let text = validate_utf8(bytes, name)?;
    let startup_text = validate_utf8(startup_bytes, startup_name)?;
    let source = SourceFile::new(SourceId::new(0), name, text);
    let startup_source = SourceFile::new(SourceId::new(1), startup_name, startup_text);
    let query = owned::Expr::from(parse_source(&source)?);
    let mut startup = owned::Expr::from(parse_source(&startup_source)?);
    crate::resolve::replace_location_variables(startup.ast_mut(), startup_name, startup_text);
    let ast = prepend_startup(startup, query)?;
    Ok(Query::from_ast_with_sources(
        source,
        ast,
        BTreeMap::from([(startup_source.id(), startup_source)]),
    ))
}

fn parse_named(name: &str, text: &str) -> Result<Query<Parsed>, Box<Diagnostic>> {
    let source = SourceFile::new(SourceId::new(0), name, text);
    let ast = parse_source(&source)?;
    Ok(Query::from_ast(source, ast))
}

pub(crate) fn parse_module_ast(
    name: &str,
    text: &str,
    source_id: SourceId,
) -> Result<Expr, Box<Diagnostic>> {
    parse_source(&SourceFile::new(source_id, name, text))
}

fn parse_source(source: &SourceFile) -> Result<Expr, Box<Diagnostic>> {
    let tokens = lex(source)?;
    Parser {
        source,
        tokens,
        index: 0,
    }
    .complete()
}

fn prepend_startup(
    mut startup: owned::Expr,
    mut query: owned::Expr,
) -> Result<Expr, Box<Diagnostic>> {
    let mut definitions = Vec::new();
    loop {
        match &startup.kind {
            ExprKind::Define { .. } => {
                let ExprKind::Define { definition, body } = startup.into_ast().kind else {
                    #[allow(
                        clippy::unreachable,
                        reason = "The startup definition variant was checked before ownership transfer."
                    )]
                    {
                        unreachable!("startup definition checked before ownership transfer")
                    }
                };
                definitions.push(owned::Definition {
                    name: definition.name,
                    parameters: definition.parameters,
                    body: owned::Expr::from(definition.body),
                    span: definition.span,
                    symbol: definition.symbol,
                });
                startup = owned::Expr::from(*body);
            }
            ExprKind::Empty => break,
            _ => {
                return Err(Box::new(
                    Diagnostic::new(
                        "TQ-STARTUP-CONTENT-001",
                        DiagnosticClass::Compile,
                        "startup file may contain only definitions",
                    )
                    .at(
                        startup.span,
                        "startup file may contain only definitions".to_owned(),
                    ),
                ));
            }
        }
    }
    for definition in definitions.into_iter().rev() {
        // A wrapper cannot span both sources; children retain their identities.
        let span = definition.span;
        query = owned::Expr::new(
            ExprKind::Define {
                definition: Box::new(definition.into_ast()),
                body: Box::new(query.into_ast()),
            },
            span,
        );
    }
    Ok(query.into_ast())
}

struct Parser<'a> {
    source: &'a SourceFile,
    tokens: Vec<Token>,
    index: usize,
}

const MAX_BINDING_PATTERN_DEPTH: usize = 256;

impl Parser<'_> {
    fn complete(mut self) -> Result<Expr, Box<Diagnostic>> {
        let expression = owned::Expr::from(self.expression()?);
        if !matches!(self.current().kind, TokenKind::EndOfInput) {
            return Err(self.unexpected("end of query"));
        }
        Ok(expression.into_ast())
    }

    fn expression(&mut self) -> Result<Expr, Box<Diagnostic>> {
        machine::expression(self)
    }

    fn atom(&mut self) -> Result<Expr, Box<Diagnostic>> {
        let token = self.advance().clone();
        match token.kind {
            TokenKind::Dot => {
                let identity = Expr::new(ExprKind::Identity, token.span);
                match self.current().kind.clone() {
                    TokenKind::Identifier(name) if name.contains("::") => {
                        let field = self.advance().clone();
                        Err(self.error_at(
                            "TQ-PARSE-FIELD-001",
                            "field names cannot use namespace separators",
                            field.span,
                        ))
                    }
                    TokenKind::Identifier(name) | TokenKind::String(name) => {
                        let field = self.advance().span;
                        Ok(Expr::new(
                            ExprKind::Access {
                                base: Box::new(identity),
                                access: Access::Field(name),
                            },
                            joined(token.span, field),
                        ))
                    }
                    _ => Ok(identity),
                }
            }
            TokenKind::DotDot => Ok(Expr::new(ExprKind::RecursiveDescent, token.span)),
            TokenKind::True => Ok(Expr::new(ExprKind::Literal(Value::Bool(true)), token.span)),
            TokenKind::False => Ok(Expr::new(ExprKind::Literal(Value::Bool(false)), token.span)),
            TokenKind::Null => Ok(Expr::new(ExprKind::Literal(Value::Null), token.span)),
            TokenKind::String(value) => Ok(Expr::new(
                ExprKind::Literal(Value::string(value)),
                token.span,
            )),
            TokenKind::Number(value) => {
                let number = Number::parse(&value).map_err(|error| {
                    self.error_at("TQ-NUMBER-RANGE-001", &error.to_string(), token.span)
                })?;
                Ok(Expr::new(
                    ExprKind::Literal(Value::Number(number)),
                    token.span,
                ))
            }
            TokenKind::Variable(name) => Ok(Expr::new(ExprKind::Variable(name), token.span)),
            TokenKind::Break => self.break_expression(token.span),
            _ => Err(self.error_at(
                "TQ-PARSE-EXPRESSION-001",
                "expected filter expression",
                token.span,
            )),
        }
    }

    fn binding_pattern(&mut self) -> Result<BindingPattern, Box<Diagnostic>> {
        self.binding_pattern_at_depth(0)
    }

    fn binding_pattern_at_depth(
        &mut self,
        depth: usize,
    ) -> Result<BindingPattern, Box<Diagnostic>> {
        if depth >= MAX_BINDING_PATTERN_DEPTH {
            return Err(self.error_at(
                "TQ-RESOURCE-BIND-PATTERN-001",
                "binding pattern nesting limit exceeded",
                self.current().span,
            ));
        }
        let token = self.advance().clone();
        let child_depth = depth.saturating_add(1);
        match token.kind {
            TokenKind::Variable(name) => Ok(BindingPattern::Variable(name)),
            TokenKind::LeftBracket => self.array_pattern(child_depth),
            TokenKind::LeftBrace => self.object_pattern(child_depth),
            _ => Err(self.error_at(
                "TQ-PARSE-BIND-001",
                "expected variable, array, or object binding pattern",
                token.span,
            )),
        }
    }

    fn array_pattern(&mut self, depth: usize) -> Result<BindingPattern, Box<Diagnostic>> {
        let mut patterns = Vec::new();
        while !matches!(self.current().kind, TokenKind::RightBracket) {
            patterns.push(self.binding_pattern_at_depth(depth)?);
            if self.take(&TokenKind::Comma).is_none() {
                break;
            }
        }
        self.expect(&TokenKind::RightBracket, "']' after array binding pattern")?;
        Ok(BindingPattern::Array(patterns))
    }

    fn object_pattern(&mut self, depth: usize) -> Result<BindingPattern, Box<Diagnostic>> {
        let mut entries = Vec::new();
        while !matches!(self.current().kind, TokenKind::RightBrace) {
            entries.push(self.binding_entry(depth)?);
            if self.take(&TokenKind::Comma).is_none() {
                break;
            }
        }
        self.expect(&TokenKind::RightBrace, "'}' after object binding pattern")?;
        Ok(BindingPattern::Object(entries))
    }

    fn binding_entry(&mut self, depth: usize) -> Result<BindingPatternEntry, Box<Diagnostic>> {
        let token = self.advance_object_key();
        let (key, pattern) = match token.kind {
            TokenKind::Variable(name) => (Arc::clone(&name), BindingPattern::Variable(name)),
            TokenKind::Identifier(name) | TokenKind::String(name) => {
                self.expect(&TokenKind::Colon, "':' after object binding key")?;
                (name, self.binding_pattern_at_depth(depth)?)
            }
            _ => {
                return Err(self.error_at(
                    "TQ-PARSE-BIND-OBJECT-001",
                    "expected object binding key",
                    token.span,
                ));
            }
        };
        Ok(BindingPatternEntry { key, pattern })
    }

    fn advance_object_key(&mut self) -> Token {
        let mut token = self.advance().clone();
        if let Some(name) = self.keyword_text(&token) {
            token.kind = TokenKind::Identifier(name.into());
        }
        token
    }

    fn keyword_text(&self, token: &Token) -> Option<&str> {
        // Only identifiers, string fragments and keywords can start with a letter.
        // Use the original spelling without mirroring the lexer's keyword list.
        if matches!(
            token.kind,
            TokenKind::Identifier(_) | TokenKind::StringFragment(_)
        ) {
            return None;
        }
        let start = usize::try_from(token.span.start).ok()?;
        let end = usize::try_from(token.span.end).ok()?;
        let word = self.source.text().get(start..end)?;
        word.bytes().next()?.is_ascii_alphabetic().then_some(word)
    }

    fn break_expression(&mut self, open: Span) -> Result<Expr, Box<Diagnostic>> {
        let variable = self.advance().clone();
        let TokenKind::Variable(name) = variable.kind else {
            return Err(self.error_at(
                "TQ-PARSE-BREAK-001",
                "expected label variable after 'break'",
                variable.span,
            ));
        };
        Ok(Expr::new(
            ExprKind::Break { name, symbol: None },
            joined(open, variable.span),
        ))
    }

    fn module_path(&mut self, expected: &str) -> Result<Arc<str>, Box<Diagnostic>> {
        let token = self.advance().clone();
        match token.kind {
            TokenKind::String(path) => Ok(path),
            _ => Err(self.error_at(
                "TQ-PARSE-MODULE-PATH-001",
                &format!("expected constant module path {expected}"),
                token.span,
            )),
        }
    }

    fn current(&self) -> &Token {
        #[allow(
            clippy::indexing_slicing,
            reason = "The lexer appends EOF and advance stops at that sentinel."
        )]
        &self.tokens[self.index]
    }

    fn advance(&mut self) -> &Token {
        let current = self.index;
        #[allow(
            clippy::arithmetic_side_effects,
            reason = "The token cursor is bounded by an allocated slice containing EOF."
        )]
        if self.index + 1 < self.tokens.len() {
            self.index += 1;
        }
        #[allow(
            clippy::indexing_slicing,
            reason = "The lexer appends EOF and advance stops at that sentinel."
        )]
        &self.tokens[current]
    }

    fn take(&mut self, kind: &TokenKind) -> Option<Span> {
        (&self.current().kind == kind).then(|| self.advance().span)
    }

    fn expect(&mut self, kind: &TokenKind, expected: &str) -> Result<Span, Box<Diagnostic>> {
        self.take(kind).ok_or_else(|| self.unexpected(expected))
    }

    fn unexpected(&self, expected: &str) -> Box<Diagnostic> {
        self.error_at(
            "TQ-PARSE-UNEXPECTED-001",
            &format!("expected {expected}"),
            self.current().span,
        )
    }

    fn error_at(&self, code: &str, message: &str, span: Span) -> Box<Diagnostic> {
        let context = self.source.render_context(span, 160);
        let label = if context.is_empty() {
            message.to_owned()
        } else {
            format!("{message}; near {context:?}")
        };
        Box::new(Diagnostic::new(code, DiagnosticClass::Compile, message).at(span, label))
    }

    fn with_context(mut diagnostic: Box<Diagnostic>, span: Span, message: &str) -> Box<Diagnostic> {
        diagnostic.labels.push(Label {
            span,
            message: message.to_owned(),
            primary: false,
        });
        diagnostic
    }

    fn with_if_context(&self, diagnostic: Box<Diagnostic>, open: Span) -> Box<Diagnostic> {
        let has_expression_after_opener = diagnostic
            .labels
            .iter()
            .find(|label| label.primary)
            .is_some_and(|label| label.span.start > open.end);
        if !has_expression_after_opener {
            return diagnostic;
        }
        let end = self.current().span.start.max(open.end);
        Self::with_context(
            diagnostic,
            Span::new(open.source, open.start, end),
            "unterminated if expression",
        )
    }
}

const fn joined(left: Span, right: Span) -> Span {
    Span::new(left.source, left.start, right.end)
}

fn format_call(name: Arc<str>, span: Span) -> Expr {
    Expr::new(
        ExprKind::Call {
            name,
            arguments: Vec::new(),
            target: None,
        },
        span,
    )
}

const fn filter_terminator(kind: &TokenKind) -> bool {
    matches!(
        kind,
        TokenKind::RightParen
            | TokenKind::RightBracket
            | TokenKind::RightBrace
            | TokenKind::Comma
            | TokenKind::Semicolon
            | TokenKind::Pipe
            | TokenKind::Then
            | TokenKind::Elif
            | TokenKind::Else
            | TokenKind::End
            | TokenKind::Catch
            | TokenKind::InterpolationEnd
            | TokenKind::EndOfInput
    )
}

#[cfg(test)]
mod tests;
