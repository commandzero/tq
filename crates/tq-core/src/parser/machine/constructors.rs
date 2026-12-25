//! Construction of arrays, objects, calls and interpolated strings.

use super::{
    Access, Arc, Call, Expr, ExprKind, InterpolationSegment, Level, Machine, Object, ObjectEntry,
    ObjectKey, ParseResult, Parser, Span, Template, TokenKind, Value, Work, boxed, format,
    format_call, joined,
};

impl Machine<'_, '_> {
    pub(super) fn start_array(&mut self) {
        let open = self.parser.advance().span;
        if matches!(self.parser.current().kind, TokenKind::RightBracket) {
            self.values
                .push(Expr::new(ExprKind::Empty, self.parser.current().span));
            self.work.push(Work::Array(open));
        } else {
            self.descend(Work::Array(open), Level::Pipe);
        }
    }

    pub(super) fn array(&mut self, open: Span) -> ParseResult {
        let body = self.value();
        let close = self
            .parser
            .expect(&TokenKind::RightBracket, "']' after array constructor")?;
        self.values
            .push(Expr::new(ExprKind::Array(boxed(body)), joined(open, close)));
        Ok(())
    }

    pub(super) fn start_call(&mut self, name: Arc<str>) -> ParseResult {
        let open = self.parser.advance().span;
        if self.parser.take(&TokenKind::LeftParen).is_none() {
            let kind = if &*name == "empty" {
                ExprKind::Empty
            } else {
                ExprKind::Call {
                    name,
                    arguments: Vec::new(),
                    target: None,
                }
            };
            self.values.push(Expr::new(kind, open));
            return Ok(());
        }
        let call = Call {
            name,
            open,
            arguments: Vec::new(),
        };
        if matches!(self.parser.current().kind, TokenKind::RightParen) {
            self.finish_call(call)
        } else {
            self.descend(Work::Call(call), Level::Pipe);
            Ok(())
        }
    }

    pub(super) fn argument(&mut self, mut call: Call) -> ParseResult {
        call.arguments.push(self.value());
        if self.parser.take(&TokenKind::Semicolon).is_some() {
            self.descend(Work::Call(call), Level::Pipe);
            Ok(())
        } else {
            self.finish_call(call)
        }
    }

    fn finish_call(&mut self, call: Call) -> ParseResult {
        let close = self
            .parser
            .expect(&TokenKind::RightParen, "')' after function arguments")?;
        self.values.push(Expr::new(
            ExprKind::Call {
                name: call.name,
                arguments: call.arguments.into_iter().map(Expr::into_ast).collect(),
                target: None,
            },
            joined(call.open, close),
        ));
        Ok(())
    }

    pub(super) fn format(&mut self, name: Arc<str>) -> ParseResult {
        let span = self.parser.advance().span;
        if !format::is_supported(&name) {
            return Err(self.parser.error_at(
                "TQ-RESOLVE-FORMAT-001",
                &format!("unknown jq format {name:?}"),
                span,
            ));
        }
        match self.parser.current().kind.clone() {
            TokenKind::String(value) => {
                let end = self.parser.advance().span;
                self.values.push(Expr::new(
                    ExprKind::Literal(Value::string(value)),
                    joined(span, end),
                ));
            }
            TokenKind::StringStart => self.start_template(Some((name, span))),
            _ => self.values.push(format_call(name, span).into()),
        }
        Ok(())
    }

    pub(super) fn start_template(&mut self, format: Option<(Arc<str>, Span)>) {
        let open = self.parser.advance().span;
        self.work.push(Work::Template(Template {
            open,
            segments: Vec::new(),
            format,
        }));
    }

    pub(super) fn template(&mut self, mut template: Template) -> ParseResult {
        loop {
            let token = self.parser.advance().clone();
            match token.kind {
                TokenKind::StringFragment(value) => {
                    template.segments.push(InterpolationSegment::Literal {
                        value,
                        span: token.span,
                    });
                }
                TokenKind::InterpolationStart => {
                    if matches!(self.parser.current().kind, TokenKind::InterpolationEnd) {
                        return Err(self.parser.error_at(
                            "TQ-PARSE-INTERPOLATION-001",
                            "expected filter expression in string interpolation",
                            self.parser.current().span,
                        ));
                    }
                    self.descend(Work::TemplateExpression(template), Level::Pipe);
                    break;
                }
                TokenKind::StringEnd => {
                    let start = template
                        .format
                        .as_ref()
                        .map_or(template.open, |(_, span)| *span);
                    self.values.push(Expr::new(
                        ExprKind::Interpolation(
                            template
                                .segments
                                .into_iter()
                                .map(InterpolationSegment::into_ast)
                                .collect(),
                        ),
                        joined(start, token.span),
                    ));
                    break;
                }
                _ => {
                    return Err(self.parser.error_at(
                        "TQ-PARSE-INTERPOLATION-001",
                        "expected interpolation segment or closing quote",
                        token.span,
                    ));
                }
            }
        }
        Ok(())
    }

    pub(super) fn template_expression(&mut self, mut template: Template) -> ParseResult {
        let mut expression = self.value();
        self.parser.expect(
            &TokenKind::InterpolationEnd,
            "')' after string interpolation",
        )?;
        if let Some((name, span)) = &template.format {
            let end = expression.span;
            expression = Expr::new(
                ExprKind::Pipe(
                    boxed(expression),
                    Box::new(format_call(Arc::clone(name), *span)),
                ),
                joined(*span, end),
            );
        }
        template
            .segments
            .push(InterpolationSegment::Expression(expression));
        self.work.push(Work::Template(template));
        Ok(())
    }

    pub(super) fn object_next(&mut self, object: Object) -> ParseResult {
        if matches!(self.parser.current().kind, TokenKind::RightBrace) {
            return self.finish_object(object);
        }
        let token = self.parser.advance_object_key();
        let span = token.span;
        let (name, variable) = match token.kind {
            TokenKind::Identifier(name) | TokenKind::String(name) => (name, false),
            TokenKind::Variable(name) => (name, true),
            TokenKind::LeftParen => {
                self.descend(Work::ObjectKey(object, span), Level::Pipe);
                return Ok(());
            }
            _ => {
                return Err(self.parser.error_at(
                    "TQ-PARSE-OBJECT-001",
                    "expected object key",
                    span,
                ));
            }
        };
        if self.parser.take(&TokenKind::Colon).is_some() {
            let key = if variable {
                ObjectKey::Computed(Expr::new(ExprKind::Variable(name), span))
            } else {
                ObjectKey::Static(name)
            };
            return self.object_value(object, key, span);
        }

        // Shorthand always has a static key, even when the value is lexical.
        let kind = if variable {
            ExprKind::Variable(Arc::clone(&name))
        } else {
            ExprKind::Access {
                base: boxed(Expr::new(ExprKind::Identity, span)),
                access: Access::Field(Arc::clone(&name)),
            }
        };
        let value = Expr::new(kind, span);
        self.values.push(value);
        self.work
            .push(Work::ObjectEntry(object, ObjectKey::Static(name), span));
        Ok(())
    }

    pub(super) fn computed_key(&mut self, object: Object, span: Span) -> ParseResult {
        let key = self.value();
        self.parser
            .expect(&TokenKind::RightParen, "')' after computed object key")?;
        self.parser
            .expect(&TokenKind::Colon, "':' after computed object key")?;
        self.object_value(object, ObjectKey::Computed(key), span)
    }

    fn object_value(&mut self, object: Object, key: ObjectKey, span: Span) -> ParseResult {
        if matches!(self.parser.current().kind, TokenKind::RightBrace) {
            return Err(Parser::with_context(
                self.parser.unexpected("object value"),
                self.parser.current().span,
                "object value",
            ));
        }
        self.descend(Work::ObjectEntry(object, key, span), Level::ObjectValue);
        Ok(())
    }

    pub(super) fn object_entry(
        &mut self,
        mut object: Object,
        key: ObjectKey,
        key_span: Span,
    ) -> ParseResult {
        let value = self.value();
        let span = joined(key_span, value.span);
        object.entries.push(ObjectEntry { key, value, span });
        if self.parser.take(&TokenKind::Comma).is_some() {
            self.work.push(Work::Object(object));
            Ok(())
        } else {
            self.finish_object(object)
        }
    }

    fn finish_object(&mut self, object: Object) -> ParseResult {
        let Object { open, entries } = object;
        let close = self
            .parser
            .expect(&TokenKind::RightBrace, "'}' after object constructor")?;
        self.values.push(Expr::new(
            ExprKind::Object(entries.into_iter().map(ObjectEntry::into_ast).collect()),
            joined(open, close),
        ));
        Ok(())
    }
}
