//! Heap-backed expression continuations. A nested query suspends its caller
//! rather than adding another Rust call frame.

use super::{
    Access, AssignmentOperator, BinaryOperator, BindingPattern, Diagnostic, ExprKind,
    FunctionParameter, ParameterKind, Parser, Span, TokenKind, UnaryOperator, Value,
    filter_terminator, format, format_call, joined,
    owned::{Definition, Expr, InterpolationSegment, ObjectEntry, ObjectKey, boxed},
};
use std::sync::Arc;

#[path = "parser/machine/constructors.rs"]
mod constructors;
#[path = "parser/machine/control.rs"]
mod control;
#[path = "parser/machine/declarations.rs"]
mod declarations;

type ParseResult<T = ()> = Result<T, Box<Diagnostic>>;

#[derive(Clone, Copy)]
enum Level {
    Pipe,
    ObjectValue,
    FoldGenerator,
    Comma,
    Assignment,
    Binding,
    Alternative,
    Or,
    And,
    Comparison,
    Addition,
    Multiplication,
    Unary,
    Postfix,
    Primary,
}

impl Level {
    fn operand(self) -> Self {
        match self {
            Self::Pipe => Self::Comma,
            Self::ObjectValue | Self::Comma => Self::Assignment,
            Self::FoldGenerator | Self::Binding => Self::Alternative,
            Self::Assignment => Self::Binding,
            Self::Alternative => Self::Or,
            Self::Or => Self::And,
            Self::And => Self::Comparison,
            Self::Comparison => Self::Addition,
            Self::Addition => Self::Multiplication,
            Self::Multiplication => Self::Unary,
            Self::Unary => Self::Postfix,
            Self::Postfix => Self::Primary,
            #[allow(
                clippy::unreachable,
                reason = "Primary is the terminal precedence level and never schedules an operand."
            )]
            Self::Primary => unreachable!("primary has no operand level"),
        }
    }
}

#[derive(Clone, Copy)]
enum Operation {
    Pipe,
    Comma,
    Binary(BinaryOperator),
    Assignment(AssignmentOperator),
}

struct Template {
    open: Span,
    segments: Vec<InterpolationSegment>,
    format: Option<(Arc<str>, Span)>,
}

struct Call {
    name: Arc<str>,
    open: Span,
    arguments: Vec<Expr>,
}

struct Object {
    open: Span,
    entries: Vec<ObjectEntry>,
}

enum Context {
    If(Span),
    Try(Span),
}

struct Conditional {
    open: Span,
    branches: Vec<(Expr, Expr)>,
}

struct Fold {
    open: Span,
    foreach: bool,
    generator: Expr,
    pattern: BindingPattern,
}

struct FoldBody {
    fold: Fold,
    initial: Expr,
    update: Expr,
}

enum Directive {
    Include(Arc<str>),
    Import { path: Arc<str>, alias: Arc<str> },
    Module,
}

enum Work {
    Template(Template),
    TemplateExpression(Template),
    Context(Context),
    IfCondition(Conditional),
    IfBody(Conditional, Expr),
    IfEnd(Conditional),
    Try(Span),
    Catch {
        open: Span,
        expression: Expr,
    },
    FoldGenerator {
        open: Span,
        foreach: bool,
    },
    FoldInitial(Fold),
    FoldUpdate {
        fold: Fold,
        initial: Expr,
    },
    FoldExtract(FoldBody),
    Label {
        open: Span,
        name: Arc<str>,
    },
    DefinitionBody {
        open: Span,
        name: Arc<str>,
        parameters: Vec<FunctionParameter>,
    },
    DefinitionFollowing {
        open: Span,
        definition: Definition,
    },
    DirectiveMetadata {
        open: Span,
        directive: Directive,
    },
    DirectiveFollowing {
        open: Span,
        directive: Directive,
        metadata: Option<Expr>,
    },
    Parse(Level),
    Chain(Level),
    Combine {
        level: Level,
        left: Expr,
        operation: Operation,
    },
    Binding,
    Bind {
        value: Expr,
        patterns: Vec<BindingPattern>,
    },
    Unary(UnaryOperator, Span),
    Postfix,
    Group(Span),
    Array(Span),
    Call(Call),
    Object(Object),
    ObjectKey(Object, Span),
    ObjectEntry(Object, ObjectKey, Span),
    Index(Expr),
    SliceEnd {
        base: Expr,
        start: Option<Expr>,
    },
}

// A continuation is pushed before the operand it needs. Completed operands
// remain in parser-owned storage until consumed, including on error unwinding.
struct Machine<'p, 's> {
    parser: &'p mut Parser<'s>,
    work: Vec<Work>,
    values: Vec<Expr>,
}

pub(super) fn expression(parser: &mut Parser<'_>) -> ParseResult<super::Expr> {
    let mut machine = Machine {
        parser,
        work: vec![Work::Parse(Level::Pipe)],
        values: Vec::new(),
    };
    while let Some(next) = machine.work.pop() {
        machine
            .step(next)
            .map_err(|error| machine.with_context(error))?;
    }
    Ok(machine.value().into_ast())
}

fn operation(level: Level, token: &TokenKind) -> Option<Operation> {
    use BinaryOperator as B;
    use TokenKind as T;
    let binary = match (level, token) {
        (Level::Pipe | Level::ObjectValue | Level::FoldGenerator, T::Pipe) => {
            return Some(Operation::Pipe);
        }
        (Level::Comma, T::Comma) => return Some(Operation::Comma),
        (Level::Assignment, token) => {
            return match token {
                T::Assign => Some(Operation::Assignment(AssignmentOperator::Set)),
                T::Update => Some(Operation::Assignment(AssignmentOperator::Update)),
                T::AddUpdate => Some(Operation::Assignment(AssignmentOperator::Add)),
                T::SubtractUpdate => Some(Operation::Assignment(AssignmentOperator::Subtract)),
                T::MultiplyUpdate => Some(Operation::Assignment(AssignmentOperator::Multiply)),
                T::DivideUpdate => Some(Operation::Assignment(AssignmentOperator::Divide)),
                T::AlternativeUpdate => {
                    Some(Operation::Assignment(AssignmentOperator::Alternative))
                }
                _ => None,
            };
        }
        (Level::Alternative, T::Alternative) => B::Alternative,
        (Level::Or, T::Or) => B::Or,
        (Level::And, T::And) => B::And,
        (Level::Comparison, T::Equal) => B::Equal,
        (Level::Comparison, T::NotEqual) => B::NotEqual,
        (Level::Comparison, T::Less) => B::Less,
        (Level::Comparison, T::LessEqual) => B::LessEqual,
        (Level::Comparison, T::Greater) => B::Greater,
        (Level::Comparison, T::GreaterEqual) => B::GreaterEqual,
        (Level::Addition, T::Plus) => B::Add,
        (Level::Addition, T::Minus) => B::Subtract,
        (Level::Multiplication, T::Star) => B::Multiply,
        (Level::Multiplication, T::Slash) => B::Divide,
        (Level::Multiplication, T::Percent) => B::Remainder,
        _ => return None,
    };
    Some(Operation::Binary(binary))
}

impl Machine<'_, '_> {
    fn with_context(&self, mut error: Box<Diagnostic>) -> Box<Diagnostic> {
        for continuation in self.work.iter().rev() {
            error = match continuation {
                Work::Context(Context::If(open)) => self.parser.with_if_context(error, *open),
                Work::Context(Context::Try(open)) => {
                    Parser::with_context(error, *open, "try expression")
                }
                _ => continue,
            };
        }
        error
    }

    fn value(&mut self) -> Expr {
        #[allow(
            clippy::expect_used,
            reason = "Each reduction is scheduled below the operands it consumes."
        )]
        self.values
            .pop()
            .expect("continuation receives its parsed operand")
    }

    fn descend(&mut self, continuation: Work, level: Level) {
        self.work.push(continuation);
        self.work.push(Work::Parse(level));
    }

    fn step(&mut self, next: Work) -> ParseResult {
        match next {
            Work::Template(template) => self.template(template)?,
            Work::TemplateExpression(template) => self.template_expression(template)?,
            Work::Context(_) => {}
            Work::IfCondition(state) => self.if_condition(state)?,
            Work::IfBody(state, condition) => self.if_body(state, condition),
            Work::IfEnd(state) => self.if_end(state)?,
            Work::Try(open) => self.try_body(open),
            Work::Catch { open, expression } => {
                let catch = self.value();
                self.finish_try(open, expression, Some(catch));
            }
            Work::FoldGenerator { open, foreach } => self.fold_generator(open, foreach)?,
            Work::FoldInitial(fold) => self.fold_initial(fold)?,
            Work::FoldUpdate { fold, initial } => self.fold_update(fold, initial)?,
            Work::FoldExtract(body) => {
                let extract = self.value();
                self.finish_fold(body, Some(extract))?;
            }
            Work::Label { open, name } => self.label(open, name),
            Work::DefinitionBody {
                open,
                name,
                parameters,
            } => self.definition_body(open, name, parameters)?,
            Work::DefinitionFollowing { open, definition } => {
                self.definition_following(open, definition);
            }
            Work::DirectiveMetadata { open, directive } => {
                let metadata = self.value();
                self.directive_following(open, directive, Some(metadata))?;
            }
            Work::DirectiveFollowing {
                open,
                directive,
                metadata,
            } => self.finish_directive(open, directive, metadata),
            Work::Parse(Level::Primary) => self.primary()?,
            Work::Parse(Level::Unary) => self.unary(),
            Work::Parse(Level::Postfix) => self.descend(Work::Postfix, Level::Primary),
            Work::Parse(Level::Binding) => self.descend(Work::Binding, Level::Alternative),
            Work::Parse(level) => self.descend(Work::Chain(level), level.operand()),
            Work::Chain(level) => self.chain(level),
            Work::Combine {
                level,
                left,
                operation,
            } => self.combine(level, left, operation),
            Work::Binding => self.binding()?,
            Work::Bind { value, patterns } => self.bind(value, patterns),
            Work::Unary(operator, open) => self.finish_unary(operator, open),
            Work::Group(open) => self.group(open)?,
            Work::Array(open) => self.array(open)?,
            Work::Call(call) => self.argument(call)?,
            Work::Object(object) => self.object_next(object)?,
            Work::ObjectKey(object, span) => self.computed_key(object, span)?,
            Work::ObjectEntry(object, key, span) => self.object_entry(object, key, span)?,
            Work::Index(base) => self.index(base)?,
            Work::SliceEnd { base, start } => self.finish_slice(base, start)?,
            Work::Postfix => self.postfix()?,
        }
        Ok(())
    }

    fn primary(&mut self) -> ParseResult {
        match self.parser.current().kind.clone() {
            TokenKind::LeftParen => {
                let open = self.parser.advance().span;
                self.descend(Work::Group(open), Level::Pipe);
            }
            TokenKind::LeftBracket => self.start_array(),
            TokenKind::LeftBrace => {
                let open = self.parser.advance().span;
                self.work.push(Work::Object(Object {
                    open,
                    entries: Vec::new(),
                }));
            }
            TokenKind::Identifier(name) => self.start_call(name)?,
            TokenKind::StringStart => self.start_template(None),
            TokenKind::Format(name) => self.format(name)?,
            TokenKind::If => self.start_if(),
            TokenKind::Try => self.start_try(),
            TokenKind::Reduce | TokenKind::Foreach => self.start_fold(),
            TokenKind::Label => self.start_label()?,
            TokenKind::Def => self.definition_header()?,
            TokenKind::Include | TokenKind::Import | TokenKind::Module => {
                self.directive_header()?;
            }
            _ => self.values.push(self.parser.atom()?.into()),
        }
        Ok(())
    }

    fn unary(&mut self) {
        let operator = match self.parser.current().kind {
            TokenKind::Not => Some(UnaryOperator::Not),
            TokenKind::Minus => Some(UnaryOperator::Negate),
            _ => None,
        };
        if let Some(operator) = operator {
            let open = self.parser.advance().span;
            self.work.push(Work::Unary(operator, open));
            if operator == UnaryOperator::Not && filter_terminator(&self.parser.current().kind) {
                self.values.push(Expr::new(ExprKind::Identity, open));
            } else {
                self.work.push(Work::Parse(Level::Unary));
            }
        } else {
            self.work.push(Work::Parse(Level::Postfix));
        }
    }

    fn finish_unary(&mut self, operator: UnaryOperator, open: Span) {
        let expression = self.value();
        let span = joined(open, expression.span);
        self.values.push(Expr::new(
            ExprKind::Unary {
                operator,
                expression: boxed(expression),
            },
            span,
        ));
    }

    fn chain(&mut self, level: Level) {
        if let Some(operation) = operation(level, &self.parser.current().kind) {
            self.parser.advance();
            let left = self.value();
            let right_level = if matches!(level, Level::Assignment) {
                level
            } else {
                level.operand()
            };
            self.descend(
                Work::Combine {
                    level,
                    left,
                    operation,
                },
                right_level,
            );
        }
    }

    fn combine(&mut self, level: Level, left: Expr, operation: Operation) {
        let right = self.value();
        let span = joined(left.span, right.span);
        let kind = match operation {
            Operation::Pipe => ExprKind::Pipe(boxed(left), boxed(right)),
            Operation::Comma => ExprKind::Comma(boxed(left), boxed(right)),
            Operation::Binary(operator) => ExprKind::Binary {
                operator,
                left: boxed(left),
                right: boxed(right),
            },
            Operation::Assignment(operator) => ExprKind::Assignment {
                operator,
                path: boxed(left),
                value: boxed(right),
            },
        };
        self.values.push(Expr::new(kind, span));
        if !matches!(level, Level::Assignment) {
            self.work.push(Work::Chain(level));
        }
    }

    fn binding(&mut self) -> ParseResult {
        if self.parser.take(&TokenKind::As).is_some() {
            let mut patterns = vec![self.parser.binding_pattern()?];
            while self.parser.take(&TokenKind::Question).is_some() {
                self.parser.expect(
                    &TokenKind::Alternative,
                    "'//' after '?' in destructuring alternative",
                )?;
                patterns.push(self.parser.binding_pattern()?);
            }
            self.parser
                .expect(&TokenKind::Pipe, "'|' after binding pattern")?;
            let value = self.value();
            self.descend(Work::Bind { value, patterns }, Level::Pipe);
        }
        Ok(())
    }

    fn bind(&mut self, input: Expr, mut patterns: Vec<BindingPattern>) {
        let body = self.value();
        let span = joined(input.span, body.span);
        let kind = if patterns.len() == 1 {
            ExprKind::Bind {
                value: boxed(input),
                #[allow(
                    clippy::expect_used,
                    reason = "The preceding length check established one pattern."
                )]
                pattern: patterns.pop().expect("one pattern"),
                body: boxed(body),
            }
        } else {
            ExprKind::BindAlternatives {
                value: boxed(input),
                patterns,
                body: boxed(body),
            }
        };
        self.values.push(Expr::new(kind, span));
    }

    fn group(&mut self, open: Span) -> ParseResult {
        let expression = self.value();
        let close = self
            .parser
            .expect(&TokenKind::RightParen, "')' after grouped expression")?;
        self.values
            .push(Expr::new(expression.into_ast().kind, joined(open, close)));
        Ok(())
    }

    fn push_access(&mut self, base: Expr, access: Access, end: Span) {
        let span = joined(base.span, end);
        self.values.push(Expr::new(
            ExprKind::Access {
                base: boxed(base),
                access,
            },
            span,
        ));
    }

    fn slice_end(&mut self, base: Expr, start: Option<Expr>) {
        if let Some(close) = self.parser.take(&TokenKind::RightBracket) {
            self.push_access(
                base,
                Access::Slice {
                    start: start.map(boxed),
                    end: None,
                },
                close,
            );
        } else {
            self.descend(Work::SliceEnd { base, start }, Level::Pipe);
        }
    }

    fn index(&mut self, base: Expr) -> ParseResult {
        let start = self.value();
        if self.parser.take(&TokenKind::Colon).is_some() {
            self.slice_end(base, Some(start));
        } else {
            let close = self
                .parser
                .expect(&TokenKind::RightBracket, "']' after index or slice")?;
            self.push_access(base, Access::Index(boxed(start)), close);
        }
        Ok(())
    }

    fn finish_slice(&mut self, base: Expr, start: Option<Expr>) -> ParseResult {
        let end = self.value();
        let close = self
            .parser
            .expect(&TokenKind::RightBracket, "']' after index or slice")?;
        self.push_access(
            base,
            Access::Slice {
                start: start.map(boxed),
                end: Some(boxed(end)),
            },
            close,
        );
        Ok(())
    }

    fn postfix(&mut self) -> ParseResult {
        let mut expression = self.value();
        loop {
            if let Some(question) = self.parser.take(&TokenKind::Question) {
                let span = joined(expression.span, question);
                expression = Expr::new(ExprKind::Optional(boxed(expression)), span);
            } else if self.parser.take(&TokenKind::Dot).is_some() {
                expression = self.field(expression)?;
            } else if self.parser.take(&TokenKind::LeftBracket).is_some() {
                self.bracket(expression);
                return Ok(());
            } else {
                break;
            }
        }
        self.values.push(expression);
        Ok(())
    }

    fn field(&mut self, expression: Expr) -> ParseResult<Expr> {
        let field = self.parser.advance().clone();
        let name = match field.kind {
            TokenKind::Identifier(name) if !name.contains("::") => name,
            TokenKind::String(name) => name,
            TokenKind::Identifier(_) => {
                return Err(self.parser.error_at(
                    "TQ-PARSE-FIELD-001",
                    "field names cannot use namespace separators",
                    field.span,
                ));
            }
            _ => {
                return Err(self.parser.error_at(
                    "TQ-PARSE-FIELD-001",
                    "expected field name after '.'",
                    field.span,
                ));
            }
        };
        let span = joined(expression.span, field.span);
        Ok(Expr::new(
            ExprKind::Access {
                base: boxed(expression),
                access: Access::Field(name),
            },
            span,
        ))
    }

    fn bracket(&mut self, expression: Expr) {
        self.work.push(Work::Postfix);
        if let Some(close) = self.parser.take(&TokenKind::RightBracket) {
            self.push_access(expression, Access::Iterate, close);
        } else if self.parser.take(&TokenKind::Colon).is_some() {
            self.slice_end(expression, None);
        } else {
            self.descend(Work::Index(expression), Level::Pipe);
        }
    }
}
