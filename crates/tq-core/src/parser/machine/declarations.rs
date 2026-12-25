//! Function definitions and module directives share a semicolon-delimited continuation.

use super::{
    Arc, Definition, Directive, Expr, ExprKind, FunctionParameter, Level, Machine, ParameterKind,
    ParseResult, Parser, Span, TokenKind, Work, boxed, joined,
};

impl Machine<'_, '_> {
    fn following(&mut self, continuation: Work, empty_span: Span) {
        if matches!(self.parser.current().kind, TokenKind::EndOfInput) {
            self.values.push(Expr::new(ExprKind::Empty, empty_span));
            self.work.push(continuation);
        } else {
            self.descend(continuation, Level::Pipe);
        }
    }

    pub(super) fn definition_header(&mut self) -> ParseResult {
        let open = self.parser.advance().span;
        let name = self.parser.advance().clone();
        let TokenKind::Identifier(name_value) = name.kind else {
            return Err(Parser::with_context(
                self.parser.error_at(
                    "TQ-PARSE-DEF-001",
                    "expected filter name after 'def'",
                    name.span,
                ),
                open,
                "definition context",
            ));
        };
        let parameters = self.parameters()?;
        self.parser
            .expect(&TokenKind::Colon, "':' before definition body")?;
        self.descend(
            Work::DefinitionBody {
                open,
                name: name_value,
                parameters,
            },
            Level::Pipe,
        );
        Ok(())
    }

    fn parameters(&mut self) -> ParseResult<Vec<FunctionParameter>> {
        let mut parameters = Vec::new();
        if self.parser.take(&TokenKind::LeftParen).is_none() {
            return Ok(parameters);
        }

        if !matches!(self.parser.current().kind, TokenKind::RightParen) {
            loop {
                parameters.push(self.parameter()?);
                if self.parser.take(&TokenKind::Semicolon).is_none() {
                    break;
                }
            }
        }
        self.parser
            .expect(&TokenKind::RightParen, "')' after definition parameters")?;
        Ok(parameters)
    }

    fn parameter(&mut self) -> ParseResult<FunctionParameter> {
        let parameter = self.parser.advance().clone();
        let (name, kind) = match parameter.kind {
            TokenKind::Identifier(name) => (name, ParameterKind::Filter),
            TokenKind::Variable(name) => (name, ParameterKind::Value),
            _ => {
                return Err(self.parser.error_at(
                    "TQ-PARSE-DEF-PARAMETER-001",
                    "expected filter or value parameter",
                    parameter.span,
                ));
            }
        };
        Ok(FunctionParameter {
            name,
            kind,
            span: parameter.span,
            runtime_name: None,
        })
    }

    pub(super) fn definition_body(
        &mut self,
        open: Span,
        name: Arc<str>,
        parameters: Vec<FunctionParameter>,
    ) -> ParseResult {
        let body = self.value();
        let semicolon = self
            .parser
            .expect(&TokenKind::Semicolon, "';' after definition body")?;
        let definition = Definition {
            name,
            parameters,
            span: joined(open, body.span),
            body,
            symbol: None,
        };
        self.following(Work::DefinitionFollowing { open, definition }, semicolon);
        Ok(())
    }

    pub(super) fn definition_following(&mut self, open: Span, definition: Definition) {
        let body = self.value();
        let span = joined(open, body.span);
        self.values.push(Expr::new(
            ExprKind::Define {
                definition: Box::new(definition.into_ast()),
                body: boxed(body),
            },
            span,
        ));
    }

    pub(super) fn directive_header(&mut self) -> ParseResult {
        let token = self.parser.advance().clone();
        let directive = match token.kind {
            TokenKind::Include => Directive::Include(self.parser.module_path("after 'include'")?),
            TokenKind::Import => {
                let path = self.parser.module_path("after 'import'")?;
                self.parser
                    .expect(&TokenKind::As, "'as' after import path")?;
                let alias = self.parser.advance().clone();
                let alias = match alias.kind {
                    TokenKind::Identifier(alias) => alias,
                    TokenKind::Variable(alias) => Arc::from(format!("${alias}")),
                    _ => {
                        return Err(self.parser.error_at(
                            "TQ-PARSE-IMPORT-001",
                            "expected module alias after 'as'",
                            alias.span,
                        ));
                    }
                };
                Directive::Import { path, alias }
            }
            TokenKind::Module => Directive::Module,
            #[allow(
                clippy::unreachable,
                reason = "Only directive openers schedule this parser task."
            )]
            _ => unreachable!("directive opener"),
        };
        if !matches!(directive, Directive::Module)
            && matches!(self.parser.current().kind, TokenKind::Semicolon)
        {
            return self.directive_following(token.span, directive, None);
        }
        self.descend(
            Work::DirectiveMetadata {
                open: token.span,
                directive,
            },
            Level::Pipe,
        );
        Ok(())
    }

    pub(super) fn directive_following(
        &mut self,
        open: Span,
        directive: Directive,
        metadata: Option<Expr>,
    ) -> ParseResult {
        let expected = match directive {
            Directive::Include(_) => "';' after include directive",
            Directive::Import { .. } => "';' after import directive",
            Directive::Module => "';' after module metadata",
        };
        let semicolon = self.parser.expect(&TokenKind::Semicolon, expected)?;
        self.following(
            Work::DirectiveFollowing {
                open,
                directive,
                metadata,
            },
            semicolon,
        );
        Ok(())
    }

    pub(super) fn finish_directive(
        &mut self,
        open: Span,
        directive: Directive,
        metadata: Option<Expr>,
    ) {
        let body = self.value();
        let span = joined(open, body.span);
        let kind = match directive {
            Directive::Include(path) => ExprKind::Include {
                path,
                metadata: metadata.map(boxed),
                body: boxed(body),
            },
            Directive::Import { path, alias } => ExprKind::Import {
                path,
                alias,
                metadata: metadata.map(boxed),
                body: boxed(body),
            },
            Directive::Module => ExprKind::Module {
                #[allow(
                    clippy::expect_used,
                    reason = "Module directives require metadata before this reduction."
                )]
                metadata: boxed(metadata.expect("module always parses metadata")),
                body: boxed(body),
            },
        };
        self.values.push(Expr::new(kind, span));
    }
}
