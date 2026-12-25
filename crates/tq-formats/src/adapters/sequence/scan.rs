//! Incremental root boundaries. The JSON reader validates the completed slice.
use tq_core::{JsonInputOptions, JsonLimit};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Invalid {
    Generic,
    Literal,
    Numeric,
}

pub(super) enum Scan {
    Empty,
    NeedMore,
    Complete { start: usize, end: usize },
    Invalid { offset: usize, kind: Invalid },
    Limit(JsonLimit),
}

#[derive(Default)]
pub(super) struct Scanner {
    start: usize,
    cursor: usize,
    token: Option<Token>,
}

impl Scanner {
    pub(super) fn resume(
        &mut self,
        bytes: &[u8],
        boundary: bool,
        options: JsonInputOptions,
    ) -> Scan {
        if self.token.is_none() {
            while bytes.get(self.cursor).is_some_and(|&b| whitespace(b)) {
                self.cursor = self.cursor.saturating_add(1);
            }
            self.start = self.cursor;
        }
        while let Some(&byte) = bytes.get(self.cursor) {
            let next = self.cursor.saturating_add(1);
            let prefix = bytes.split_at(next).0.split_at(self.start).1;
            let step = match &mut self.token {
                Some(token) => token.advance(byte, prefix, options),
                None => Token::begin(byte, options).map(|token| {
                    self.token = Some(token);
                    Step::Continue
                }),
            };
            match step {
                Ok(Step::Continue) => self.cursor = next,
                Ok(Step::Closed) => return self.complete(next),
                Ok(Step::Delimiter) => return self.finish(),
                Err(Failure::Syntax(kind)) => return self.invalid(kind),
                Err(Failure::Limit(limit)) => return Scan::Limit(limit),
            }
        }
        if boundary {
            self.finish()
        } else {
            Scan::NeedMore
        }
    }

    fn finish(&self) -> Scan {
        match &self.token {
            None => Scan::Empty,
            Some(Token::Container(_) | Token::Quoted(_)) => self.invalid(Invalid::Generic),
            Some(Token::Literal(expected))
                if self.cursor.abs_diff(self.start) != expected.len() =>
            {
                self.invalid(Invalid::Literal)
            }
            Some(_) => self.complete(self.cursor),
        }
    }

    fn complete(&self, end: usize) -> Scan {
        Scan::Complete {
            start: self.start,
            end,
        }
    }
    fn invalid(&self, kind: Invalid) -> Scan {
        Scan::Invalid {
            offset: self.cursor,
            kind,
        }
    }

    pub(super) fn consumed(&self) -> usize {
        self.start
    }
    pub(super) fn after(end: usize) -> Self {
        Self {
            start: end,
            cursor: end,
            token: None,
        }
    }
    pub(super) fn between_values(&self) -> bool {
        self.token.is_none()
    }
}

enum Step {
    Continue,
    Closed,
    Delimiter,
}
enum Failure {
    Syntax(Invalid),
    Limit(JsonLimit),
}
enum Token {
    Container(Container),
    Quoted(Quoted),
    Number,
    Literal(&'static [u8]),
    Word,
}

impl Token {
    fn begin(byte: u8, options: JsonInputOptions) -> Result<Self, Failure> {
        match byte {
            b'{' | b'[' => Container::new(options).map(Self::Container),
            b'"' => Ok(Self::Quoted(Quoted::new())),
            b't' => Ok(Self::Literal(b"true")),
            b'f' => Ok(Self::Literal(b"false")),
            b'0'..=b'9' => check_scalar(&[byte], options).map(|()| Self::Number),
            b'n' | b's' | b'S' | b'.' | b'-' | b'+' | b'N' | b'I' | b'i' => {
                check_scalar(&[byte], options).map(|()| Self::Word)
            }
            // jq classifies unknown tokens as numeric literals.
            _ => Err(Failure::Syntax(Invalid::Numeric)),
        }
    }

    fn advance(
        &mut self,
        byte: u8,
        prefix: &[u8],
        options: JsonInputOptions,
    ) -> Result<Step, Failure> {
        match self {
            Self::Container(state) => state.advance(byte, prefix, options),
            Self::Quoted(state) => state.advance(byte, options),
            _ if delimiter(byte) => Ok(Step::Delimiter),
            Self::Literal(expected) if !expected.starts_with(prefix) => {
                Err(Failure::Syntax(Invalid::Literal))
            }
            Self::Literal(_) => Ok(Step::Continue),
            Self::Number if !matches!(byte, b'0'..=b'9' | b'-' | b'+' | b'.' | b'e' | b'E') => {
                Err(Failure::Syntax(Invalid::Numeric))
            }
            Self::Number | Self::Word => check_scalar(prefix, options).map(|()| Step::Continue),
        }
    }
}

const fn whitespace(byte: u8) -> bool {
    matches!(byte, b' ' | b'\t' | b'\n' | b'\r')
}
const fn delimiter(byte: u8) -> bool {
    whitespace(byte) || matches!(byte, b'[' | b'{' | b'}' | b']' | b',' | b':' | b'"')
}

fn check_scalar(token: &[u8], options: JsonInputOptions) -> Result<(), Failure> {
    let keywords = [b"true".as_slice(), b"false", b"null"];
    if token.len() > options.maximum_token_bytes
        && !keywords.iter().any(|keyword| keyword.starts_with(token))
    {
        return Err(Failure::Limit(JsonLimit::TokenBytes));
    }
    Ok(())
}

struct Quoted {
    escaped: bool,
    raw_bytes: usize,
}
impl Quoted {
    fn new() -> Self {
        Self {
            escaped: false,
            raw_bytes: 1,
        }
    }
    fn advance(&mut self, byte: u8, options: JsonInputOptions) -> Result<Step, Failure> {
        self.raw_bytes = self.raw_bytes.saturating_add(1);
        // One decoded byte may be a six-byte Unicode escape plus surrounding quotes.
        if self.raw_bytes
            > options
                .maximum_token_bytes
                .saturating_mul(6)
                .saturating_add(2)
        {
            return Err(Failure::Limit(JsonLimit::TokenBytes));
        }
        if !self.escaped && byte == b'"' {
            return Ok(Step::Closed);
        }
        self.escaped = !self.escaped && byte == b'\\';
        Ok(Step::Continue)
    }
}

#[derive(Default)]
struct Container {
    depth: usize,
    quoted: Option<Quoted>,
    scalar_start: Option<usize>,
}

impl Container {
    fn new(options: JsonInputOptions) -> Result<Self, Failure> {
        let mut state = Self::default();
        state.open(options)?;
        Ok(state)
    }

    fn open(&mut self, options: JsonInputOptions) -> Result<(), Failure> {
        if self.depth >= options.maximum_depth {
            return Err(Failure::Limit(JsonLimit::Depth));
        }
        self.depth = self.depth.saturating_add(1);
        Ok(())
    }

    fn advance(
        &mut self,
        byte: u8,
        prefix: &[u8],
        options: JsonInputOptions,
    ) -> Result<Step, Failure> {
        if let Some(quoted) = &mut self.quoted {
            if matches!(quoted.advance(byte, options)?, Step::Closed) {
                self.quoted = None;
            }
            return Ok(Step::Continue);
        }
        if !delimiter(byte) {
            let start = *self
                .scalar_start
                .get_or_insert(prefix.len().saturating_sub(1));
            check_scalar(prefix.split_at(start).1, options)?;
            return Ok(Step::Continue);
        }
        self.scalar_start = None;
        match byte {
            b'"' => self.quoted = Some(Quoted::new()),
            b'{' | b'[' => self.open(options)?,
            b'}' | b']' => self.depth = self.depth.saturating_sub(1),
            _ => {}
        }
        if self.depth == 0 {
            Ok(Step::Closed)
        } else {
            Ok(Step::Continue)
        }
    }
}
