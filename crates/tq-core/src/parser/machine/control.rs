//! Conditional branches, exception handlers, folds and lexical labels.

use super::{
    Arc, Conditional, Context, Expr, ExprKind, Fold, FoldBody, Level, Machine, ParseResult, Parser,
    Span, TokenKind, Work, boxed, joined,
};

impl Machine<'_, '_> {
    pub(super) fn start_if(&mut self) {
        let open = self.parser.advance().span;
        self.work.push(Work::Context(Context::If(open)));
        self.descend(
            Work::IfCondition(Conditional {
                open,
                branches: Vec::new(),
            }),
            Level::Pipe,
        );
    }

    pub(super) fn start_try(&mut self) {
        let open = self.parser.advance().span;
        self.work.push(Work::Try(open));
        self.work.push(Work::Context(Context::Try(open)));
        self.work.push(Work::Parse(Level::Assignment));
    }

    pub(super) fn start_fold(&mut self) {
        let token = self.parser.advance().clone();
        self.descend(
            Work::FoldGenerator {
                open: token.span,
                foreach: matches!(token.kind, TokenKind::Foreach),
            },
            Level::FoldGenerator,
        );
    }

    pub(super) fn start_label(&mut self) -> ParseResult {
        let open = self.parser.advance().span;
        let variable = self.parser.advance().clone();
        let TokenKind::Variable(name) = variable.kind else {
            return Err(Parser::with_context(
                self.parser.error_at(
                    "TQ-PARSE-LABEL-001",
                    "expected label variable after 'label'",
                    variable.span,
                ),
                open,
                "label context",
            ));
        };
        self.parser
            .expect(&TokenKind::Pipe, "'|' after label variable")?;
        self.descend(Work::Label { open, name }, Level::Pipe);
        Ok(())
    }

    pub(super) fn if_condition(&mut self, state: Conditional) -> ParseResult {
        let condition = self.value();
        self.parser
            .expect(&TokenKind::Then, "'then'")
            .map_err(|error| Parser::with_context(error, condition.span, "if condition"))?;
        self.descend(Work::IfBody(state, condition), Level::Pipe);
        Ok(())
    }

    pub(super) fn if_body(&mut self, mut state: Conditional, condition: Expr) {
        state.branches.push((condition, self.value()));
        if self.parser.take(&TokenKind::Elif).is_some() {
            self.descend(Work::IfCondition(state), Level::Pipe);
        } else if self.parser.take(&TokenKind::Else).is_some() {
            self.descend(Work::IfEnd(state), Level::Pipe);
        } else {
            self.values
                .push(Expr::new(ExprKind::Identity, self.parser.current().span));
            self.work.push(Work::IfEnd(state));
        }
    }

    pub(super) fn if_end(&mut self, state: Conditional) -> ParseResult {
        let Conditional { open, branches } = state;
        let alternative = self.value();
        let end = self.parser.expect(&TokenKind::End, "'end'")?;
        self.values.push(Expr::new(
            ExprKind::Conditional {
                branches: branches
                    .into_iter()
                    .map(|(condition, body)| (condition.into_ast(), body.into_ast()))
                    .collect(),
                alternative: boxed(alternative),
            },
            joined(open, end),
        ));
        Ok(())
    }

    pub(super) fn try_body(&mut self, open: Span) {
        let expression = self.value();
        if self.parser.take(&TokenKind::Catch).is_some() {
            self.descend(Work::Catch { open, expression }, Level::Assignment);
        } else {
            self.finish_try(open, expression, None);
        }
    }

    pub(super) fn finish_try(&mut self, open: Span, expression: Expr, catch: Option<Expr>) {
        let end = catch
            .as_ref()
            .map_or(expression.span, |handler| handler.span);
        self.values.push(Expr::new(
            ExprKind::TryCatch {
                expression: boxed(expression),
                catch: catch.map(boxed),
            },
            joined(open, end),
        ));
    }

    pub(super) fn fold_generator(&mut self, open: Span, foreach: bool) -> ParseResult {
        let generator = self.value();
        self.parser
            .expect(&TokenKind::As, "'as' after fold generator")?;
        let pattern = self.parser.binding_pattern()?;
        self.parser
            .expect(&TokenKind::LeftParen, "'(' before fold initializer")?;
        self.descend(
            Work::FoldInitial(Fold {
                open,
                foreach,
                generator,
                pattern,
            }),
            Level::Pipe,
        );
        Ok(())
    }

    pub(super) fn fold_initial(&mut self, fold: Fold) -> ParseResult {
        let initial = self.value();
        self.parser
            .expect(&TokenKind::Semicolon, "';' after fold initializer")?;
        self.descend(Work::FoldUpdate { fold, initial }, Level::Pipe);
        Ok(())
    }

    pub(super) fn fold_update(&mut self, fold: Fold, initial: Expr) -> ParseResult {
        let body = FoldBody {
            fold,
            initial,
            update: self.value(),
        };
        if body.fold.foreach && !matches!(self.parser.current().kind, TokenKind::RightParen) {
            self.parser
                .expect(&TokenKind::Semicolon, "';' after foreach update")?;
            self.descend(Work::FoldExtract(body), Level::Pipe);
            Ok(())
        } else {
            self.finish_fold(body, None)
        }
    }

    pub(super) fn finish_fold(&mut self, body: FoldBody, extract: Option<Expr>) -> ParseResult {
        let FoldBody {
            fold,
            initial,
            update,
        } = body;
        let close = self
            .parser
            .expect(&TokenKind::RightParen, "')' after fold body")?;
        let kind = if fold.foreach {
            ExprKind::Foreach {
                generator: boxed(fold.generator),
                pattern: fold.pattern,
                initial: boxed(initial),
                update: boxed(update),
                extract: extract.map(boxed),
            }
        } else {
            ExprKind::Reduce {
                generator: boxed(fold.generator),
                pattern: fold.pattern,
                initial: boxed(initial),
                update: boxed(update),
            }
        };
        self.values.push(Expr::new(kind, joined(fold.open, close)));
        Ok(())
    }

    pub(super) fn label(&mut self, open: Span, name: Arc<str>) {
        let body = self.value();
        let span = joined(open, body.span);
        self.values.push(Expr::new(
            ExprKind::Label {
                name,
                symbol: None,
                body: boxed(body),
            },
            span,
        ));
    }
}
