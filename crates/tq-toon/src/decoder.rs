//! Bounded line-oriented TOON v4.4-to-event decoder.

use std::{collections::VecDeque, io::BufRead, sync::Arc};

use tq_core::{Number, SourceId, SourcePosition, Span};

use crate::{DecodeError, DecoderCapabilities, DecoderConfig, Event, Scalar};

/// Incremental decoder retaining only one physical line, active container
/// state, tabular schemas, and pending events.
#[derive(Debug)]
pub struct Decoder<R> {
    reader: R,
    config: DecoderConfig,
    source: SourceId,
    pending: VecDeque<Event>,
    frames: Vec<Frame>,
    event_depth: usize,
    byte_offset: u64,
    line_number: u64,
    started: bool,
    root_complete: bool,
    pending_blank: Option<(u64, u64)>,
    finished: bool,
}

#[derive(Debug)]
struct Frame {
    content_depth: usize,
    // Recovery changes content depth, but not the depth that ends the scope.
    close_depth: usize,
    first_line: bool,
    kind: FrameKind,
}

#[derive(Debug)]
enum FrameKind {
    Object {
        keys: std::collections::HashSet<Arc<str>>,
        name_bytes: usize,
    },
    Array {
        declared: Option<u64>,
        observed: u64,
    },
    Tabular {
        declared: Option<u64>,
        observed: u64,
        fields: Arc<Schema>,
        delimiter: Delimiter,
    },
    Keyed {
        declared: Option<u64>,
        observed: u64,
        fields: Arc<Schema>,
        delimiter: Delimiter,
        keys: std::collections::HashSet<Arc<str>>,
        name_bytes: usize,
    },
}

#[derive(Debug)]
struct Field {
    key: DecodedKey,
    children: Vec<Field>,
}

#[derive(Debug)]
struct Schema {
    fields: Vec<Field>,
    field_count: usize,
    name_bytes: usize,
    leaf_width: usize,
}

impl Field {
    fn statistics(&self) -> (usize, usize, usize) {
        let mut count = 1;
        let mut names = self.key.value.len();
        let mut leaves = usize::from(self.children.is_empty());
        #[allow(
            clippy::arithmetic_side_effects,
            reason = "These disjoint fields, names and leaves all come from the same allocated header line."
        )]
        for child in &self.children {
            let (child_count, child_names, child_leaves) = child.statistics();
            count += child_count;
            names += child_names;
            leaves += child_leaves;
        }
        (count, names, leaves)
    }
}

impl Schema {
    fn new(fields: Vec<Field>) -> Self {
        let (mut field_count, mut name_bytes, mut leaf_width) = (0, 0, 0);
        #[allow(
            clippy::arithmetic_side_effects,
            reason = "These disjoint fields, names and leaves all come from the same allocated header line."
        )]
        for field in &fields {
            let (count, names, leaves) = field.statistics();
            field_count += count;
            name_bytes += names;
            leaf_width += leaves;
        }
        Self {
            fields,
            field_count,
            name_bytes,
            leaf_width,
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Delimiter {
    Comma,
    Pipe,
    Tab,
}

impl Delimiter {
    const fn byte(self) -> u8 {
        match self {
            Self::Comma => b',',
            Self::Pipe => b'|',
            Self::Tab => b'\t',
        }
    }
}

#[derive(Debug)]
struct Line {
    end: u64,
    text: String,
    start: u64,
    number: u64,
}

#[derive(Debug)]
struct Header {
    key: Option<DecodedKey>,
    // None denotes a canonical declaration larger than the event count domain.
    declared: Option<u64>,
    delimiter: Delimiter,
    fields: Vec<Field>,
    inline: String,
    keyed: bool,
}

#[derive(Clone, Debug)]
struct DecodedKey {
    value: Arc<str>,
    quoted: bool,
}

impl<R: BufRead> Decoder<R> {
    /// Structural behavior known before input consumption.
    #[must_use]
    pub const fn capabilities() -> DecoderCapabilities {
        DecoderCapabilities::strict_toon()
    }

    /// Creates a strict bounded decoder over a buffered reader.
    #[must_use]
    pub fn new(reader: R, source: SourceId, config: DecoderConfig) -> Self {
        Self {
            reader,
            config,
            source,
            pending: VecDeque::new(),
            frames: Vec::new(),
            event_depth: 0,
            byte_offset: 0,
            line_number: 0,
            started: false,
            root_complete: false,
            pending_blank: None,
            finished: false,
        }
    }

    fn emit(&mut self, event: Event) -> Result<(), DecodeError> {
        match &event {
            Event::ObjectStart { .. } | Event::ArrayStart { .. } => {
                if self.event_depth >= self.config.maximum_depth {
                    return Err(self.resource("depth"));
                }
                self.event_depth = self
                    .event_depth
                    .checked_add(1)
                    .ok_or_else(|| self.resource("depth"))?;
            }
            Event::ObjectEnd { .. } | Event::ArrayEnd { .. } => {
                self.event_depth = self
                    .event_depth
                    .checked_sub(1)
                    .ok_or_else(|| self.resource("depth"))?;
            }
            _ => {}
        }
        self.pending.push_back(event);
        Ok(())
    }

    fn register_key(
        &mut self,
        key: &DecodedKey,
        line: &Line,
        duplicate: &'static str,
    ) -> Result<(), DecodeError> {
        let (FrameKind::Object { keys, .. } | FrameKind::Keyed { keys, .. }) = &self
            .frames
            .last()
            .ok_or_else(|| self.syntax(line, 1, "key outside object"))?
            .kind
        else {
            return Err(self.syntax(line, 1, "key outside object"));
        };
        if keys.contains(&key.value) {
            return if self.config.strict {
                Err(self.syntax(line, 1, duplicate))
            } else {
                Ok(())
            };
        }
        self.validate_additional_budget(1, key.value.len())?;
        #[allow(
            clippy::expect_used,
            reason = "The same frame was verified above and budget validation borrows it immutably."
        )]
        match &mut self.frames.last_mut().expect("object frame").kind {
            FrameKind::Object { keys, name_bytes }
            | FrameKind::Keyed {
                keys, name_bytes, ..
            } => {
                keys.insert(Arc::clone(&key.value));
                #[allow(
                    clippy::arithmetic_side_effects,
                    reason = "validate_additional_budget checked this key against the active name budget."
                )]
                {
                    *name_bytes += key.value.len();
                }
            }
            _ => return Err(self.syntax(line, 1, "key outside object")),
        }
        Ok(())
    }

    /// Returns the next source-spanned event without materializing a document.
    ///
    /// # Errors
    ///
    /// Returns strict syntax, UTF-8, I/O, numeric, count, depth, token, or line
    /// limit failures at the best available position.
    pub fn next_event(&mut self) -> Result<Option<Event>, DecodeError> {
        loop {
            if let Some(event) = self.pending.pop_front() {
                return Ok(Some(event));
            }
            if self.finished {
                return Ok(None);
            }
            let Some(line) = self.read_line()? else {
                self.finish_document()?;
                continue;
            };
            self.process_line(&line)?;
        }
    }

    /// Feeds all events to a consumer while keeping decoder buffering bounded.
    ///
    /// # Errors
    ///
    /// Returns either a decoder error or consumer failure.
    pub fn decode_into<C: crate::EventConsumer>(
        &mut self,
        consumer: &mut C,
    ) -> Result<(), DecodeIntoError<C::Error>> {
        while let Some(event) = self.next_event()? {
            consumer.consume(event).map_err(DecodeIntoError::Consumer)?;
        }
        Ok(())
    }

    fn process_line(&mut self, line: &Line) -> Result<(), DecodeError> {
        let candidate = if line.number == 1 {
            line.text.strip_prefix('\u{feff}').unwrap_or(&line.text)
        } else {
            &line.text
        };
        if candidate.trim_start_matches(' ').starts_with('#') {
            return Ok(());
        }
        let (depth, content) = self.indentation(line)?;
        if content.is_empty() {
            if self.config.strict
                && self.frames.iter().any(|frame| match &frame.kind {
                    FrameKind::Array { observed, .. }
                    | FrameKind::Tabular { observed, .. }
                    | FrameKind::Keyed { observed, .. } => *observed > 0,
                    FrameKind::Object { .. } => false,
                })
            {
                self.pending_blank.get_or_insert((line.start, line.number));
            }
            return Ok(());
        }
        let span = self.line_span(line);
        if !self.started {
            if depth != 0 {
                return Err(self.syntax(line, 1, "root value must begin at depth zero"));
            }
            self.started = true;
            self.emit(Event::DocumentStart { span })?;
            self.start_root(content, depth, line)?;
            return Ok(());
        }
        if self.root_complete {
            return Err(self.syntax(line, 1, "unexpected content after root value"));
        }

        self.close_for_line(depth, content, span, line)?;
        if let Some((start, number)) = self.pending_blank.take()
            && self.frames.iter().any(|frame| {
                matches!(
                    frame.kind,
                    FrameKind::Array { .. } | FrameKind::Tabular { .. } | FrameKind::Keyed { .. }
                )
            })
        {
            let blank = Line {
                end: start,
                text: String::new(),
                start,
                number,
            };
            return Err(self.syntax(&blank, 1, "blank line inside array"));
        }
        let Some(frame) = self.frames.last_mut() else {
            self.root_complete = true;
            return Err(self.syntax(line, 1, "unexpected content after root container"));
        };
        if depth != frame.content_depth {
            return Err(self.syntax(
                line,
                1,
                "indentation does not match the active container depth",
            ));
        }
        frame.first_line = false;
        match frame.kind {
            FrameKind::Object { .. } => self.object_member(content, depth, span, line),
            FrameKind::Array { .. } => self.list_item(content, depth, span, line),
            FrameKind::Tabular { .. } => self.tabular_row(content, span, line),
            FrameKind::Keyed { .. } => self.keyed_row(content, span, line),
        }
    }

    fn start_root(&mut self, content: &str, depth: usize, line: &Line) -> Result<(), DecodeError> {
        let span = self.line_span(line);
        if content == "[]" {
            self.emit(Event::ArrayStart {
                span,
                declared_count: Some(0),
            })?;
            self.emit(Event::ArrayEnd {
                span,
                observed_count: 0,
            })?;
            self.root_complete = true;
        } else if content.starts_with('[') && self.header_start(content).is_some() {
            let header = self.header(content, line)?;
            self.emit_header(header, depth, span, line)?;
            self.root_complete = self.frames.is_empty();
        } else if find_unquoted(content.as_bytes(), b':').is_some() {
            self.start_root_object(content, depth, span, line)?;
        } else {
            let scalar = self.scalar(trim_spaces(content), line, 1)?;
            self.emit(Event::Scalar {
                span,
                value: scalar,
            })?;
            self.root_complete = true;
        }
        Ok(())
    }

    fn start_root_object(
        &mut self,
        content: &str,
        depth: usize,
        span: Span,
        line: &Line,
    ) -> Result<(), DecodeError> {
        self.emit(Event::ObjectStart { span })?;
        self.frames.push(Frame {
            content_depth: 0,
            close_depth: 0,
            first_line: false,
            kind: FrameKind::Object {
                keys: std::collections::HashSet::new(),
                name_bytes: 0,
            },
        });
        self.ensure_depth()?;
        self.object_member(content, depth, span, line)
    }

    fn close_for_line(
        &mut self,
        depth: usize,
        content: &str,
        span: Span,
        line: &Line,
    ) -> Result<(), DecodeError> {
        loop {
            let Some(frame) = self.frames.last_mut() else {
                return Ok(());
            };
            if !self.config.strict && frame.first_line && depth > frame.content_depth {
                frame.content_depth = depth;
            }
            let accepts_same_depth = match frame.kind {
                FrameKind::Object { .. } | FrameKind::Keyed { .. } => true,
                FrameKind::Array { .. } => list_marker(content),
                FrameKind::Tabular { delimiter, .. } => {
                    let colon = find_unquoted(content.as_bytes(), b':');
                    let cell = find_unquoted(content.as_bytes(), delimiter.byte());
                    colon.is_none_or(|at| cell.is_some_and(|cell_at| at >= cell_at))
                }
            };
            if depth < frame.close_depth || (depth == frame.content_depth && !accepts_same_depth) {
                self.close_frame(span, line)?;
                continue;
            }
            return Ok(());
        }
    }

    fn close_frame(&mut self, span: Span, line: &Line) -> Result<(), DecodeError> {
        let frame = self
            .frames
            .pop()
            .ok_or_else(|| self.syntax(line, 1, "missing closing frame"))?;
        match frame.kind {
            FrameKind::Object { .. } => self.emit(Event::ObjectEnd { span })?,
            FrameKind::Keyed {
                declared, observed, ..
            } => {
                if self.config.strict && declared != Some(observed) {
                    return Err(self.syntax(
                        line,
                        1,
                        &format!(
                            "keyed object declared {declared:?} entries but observed {observed}"
                        ),
                    ));
                }
                self.emit(Event::ObjectEnd { span })?;
            }
            FrameKind::Array { declared, observed }
            | FrameKind::Tabular {
                declared, observed, ..
            } => {
                if self.config.strict && declared != Some(observed) {
                    return Err(self.syntax(
                        line,
                        1,
                        &format!("array declared {declared:?} items but observed {observed}"),
                    ));
                }
                self.emit(Event::ArrayEnd {
                    span,
                    observed_count: observed,
                })?;
            }
        }
        if self.frames.is_empty() {
            self.root_complete = true;
        }
        Ok(())
    }

    fn object_member(
        &mut self,
        content: &str,
        depth: usize,
        span: Span,
        line: &Line,
    ) -> Result<(), DecodeError> {
        if self.header_start(content).is_some() {
            let header = self.header(content, line)?;
            let key = header
                .key
                .clone()
                .ok_or_else(|| self.syntax(line, 1, "object array member requires a key"))?;
            self.token_limit(&key.value, line)?;
            self.register_key(&key, line, "duplicate object key")?;
            self.emit(Event::Key {
                span,
                value: Arc::clone(&key.value),
                quoted: key.quoted,
            })?;
            self.emit_header(header, depth, span, line)?;
            return Ok(());
        }
        self.object_member_key_value(content, depth, span, line)
    }

    fn object_member_key_value(
        &mut self,
        content: &str,
        depth: usize,
        span: Span,
        line: &Line,
    ) -> Result<(), DecodeError> {
        let colon = find_unquoted(content.as_bytes(), b':')
            .ok_or_else(|| self.syntax(line, 1, "object member is missing ':'"))?;
        let (name, rest) = content.split_at(colon);
        let value_text = rest
            .strip_prefix(':')
            .ok_or_else(|| self.syntax(line, 1, "missing colon"))?;
        let key = self.decode_key(trim_spaces(name), line)?;
        self.token_limit(&key.value, line)?;
        self.register_key(&key, line, "duplicate object key")?;
        self.emit(Event::Key {
            span,
            value: Arc::clone(&key.value),
            quoted: key.quoted,
        })?;
        let value = trim_spaces(value_text);
        if value == "[]" {
            self.emit(Event::ArrayStart {
                span,
                declared_count: Some(0),
            })?;
            self.emit(Event::ArrayEnd {
                span,
                observed_count: 0,
            })?;
        } else if value.is_empty() {
            self.emit(Event::ObjectStart { span })?;
            self.frames.push(Frame {
                content_depth: depth.checked_add(1).ok_or_else(|| self.resource("depth"))?,
                close_depth: depth.checked_add(1).ok_or_else(|| self.resource("depth"))?,
                first_line: true,
                kind: FrameKind::Object {
                    keys: std::collections::HashSet::new(),
                    name_bytes: 0,
                },
            });
            self.ensure_depth()?;
        } else {
            let value = self.scalar(
                value,
                line,
                colon
                    .checked_add(2)
                    .ok_or_else(|| self.resource("column"))?,
            )?;
            self.emit(Event::Scalar { span, value })?;
        }
        Ok(())
    }

    fn emit_header(
        &mut self,
        header: Header,
        depth: usize,
        span: Span,
        line: &Line,
    ) -> Result<(), DecodeError> {
        if header.keyed && (header.fields.is_empty() || !header.inline.is_empty()) {
            return Err(self.syntax(line, 1, "keyed header requires fields and no inline value"));
        }
        if !header.keyed && !header.fields.is_empty() && !header.inline.is_empty() {
            return Err(self.syntax(line, 1, "tabular array header must end at ':'"));
        }
        let schema = Schema::new(header.fields);
        self.validate_additional_budget(schema.field_count, schema.name_bytes)?;
        let kind = if header.keyed {
            self.emit(Event::ObjectStart { span })?;
            FrameKind::Keyed {
                declared: header.declared,
                observed: 0,
                fields: Arc::new(schema),
                delimiter: header.delimiter,
                keys: std::collections::HashSet::new(),
                name_bytes: 0,
            }
        } else {
            self.emit(Event::ArrayStart {
                span,
                declared_count: header.declared,
            })?;
            if !schema.fields.is_empty() {
                FrameKind::Tabular {
                    declared: header.declared,
                    observed: 0,
                    fields: Arc::new(schema),
                    delimiter: header.delimiter,
                }
            } else if !header.inline.is_empty() {
                let tokens = split_delimited(&header.inline, header.delimiter);
                for token in &tokens {
                    let value = self.scalar(token, line, 1)?;
                    self.emit(Event::Scalar { span, value })?;
                }
                let observed = crate::byte_count(tokens.len());
                if self.config.strict && Some(observed) != header.declared {
                    return Err(self.syntax(
                        line,
                        1,
                        &format!(
                            "array declared {:?} items but observed {observed}",
                            header.declared
                        ),
                    ));
                }
                self.emit(Event::ArrayEnd {
                    span,
                    observed_count: observed,
                })?;
                return Ok(());
            } else {
                FrameKind::Array {
                    declared: header.declared,
                    observed: 0,
                }
            }
        };
        self.frames.push(Frame {
            content_depth: depth.checked_add(1).ok_or_else(|| self.resource("depth"))?,
            close_depth: depth.checked_add(1).ok_or_else(|| self.resource("depth"))?,
            first_line: true,
            kind,
        });
        self.ensure_depth()
    }

    fn list_item(
        &mut self,
        content: &str,
        depth: usize,
        span: Span,
        line: &Line,
    ) -> Result<(), DecodeError> {
        if !list_marker(content) {
            return Err(self.syntax(line, 1, "expanded array item must begin with '-'"));
        }
        #[allow(
            clippy::expect_used,
            reason = "Dispatch selected this handler from the current frame kind, before any stack mutation."
        )]
        let FrameKind::Array { declared, observed } =
            &mut self.frames.last_mut().expect("array frame").kind
        else {
            return Err(self.syntax(line, 1, "list item outside array"));
        };
        if declared.is_some_and(|declared| *observed >= declared) && self.config.strict {
            return Err(self.syntax(line, 1, "array contains more items than declared"));
        }
        *observed = observed
            .checked_add(1)
            .ok_or_else(|| DecodeError::Resource {
                resource: "item-count".into(),
            })?;
        let remainder = content.split_at(1).1.trim_start_matches(' ');
        if remainder == "[]" {
            self.emit(Event::ArrayStart {
                span,
                declared_count: Some(0),
            })?;
            self.emit(Event::ArrayEnd {
                span,
                observed_count: 0,
            })?;
        } else if remainder.is_empty() {
            self.emit(Event::ObjectStart { span })?;
            self.emit(Event::ObjectEnd { span })?;
        } else if remainder.starts_with('[') && self.header_start(remainder).is_some() {
            let header = self.header(remainder, line)?;
            if header.key.is_some() {
                return Err(self.syntax(line, 1, "array item header must not contain a key"));
            }
            if header.keyed || !header.fields.is_empty() {
                return Err(self.syntax(
                    line,
                    1,
                    "anonymous list-item tabular headers are forbidden",
                ));
            }
            self.emit_header(header, depth, span, line)?;
        } else if self.header_start(remainder).is_some()
            || find_unquoted(remainder.as_bytes(), b':').is_some()
        {
            self.emit(Event::ObjectStart { span })?;
            self.frames.push(Frame {
                content_depth: depth.checked_add(1).ok_or_else(|| self.resource("depth"))?,
                close_depth: depth.checked_add(1).ok_or_else(|| self.resource("depth"))?,
                first_line: false,
                kind: FrameKind::Object {
                    keys: std::collections::HashSet::new(),
                    name_bytes: 0,
                },
            });
            self.ensure_depth()?;
            self.object_member(
                remainder,
                depth.checked_add(1).ok_or_else(|| self.resource("depth"))?,
                span,
                line,
            )?;
        } else {
            let value = self.scalar(remainder, line, 2)?;
            self.emit(Event::Scalar { span, value })?;
        }
        Ok(())
    }

    fn tabular_row(&mut self, content: &str, span: Span, line: &Line) -> Result<(), DecodeError> {
        #[allow(
            clippy::expect_used,
            reason = "Dispatch selected this handler from the current frame kind, before any stack mutation."
        )]
        let (declared, observed, fields, delimiter) =
            match &self.frames.last().expect("tabular frame").kind {
                FrameKind::Tabular {
                    declared,
                    observed,
                    fields,
                    delimiter,
                } => (*declared, *observed, Arc::clone(fields), *delimiter),
                _ => return Err(self.syntax(line, 1, "tabular row outside array")),
            };
        if declared.is_some_and(|declared| observed >= declared) && self.config.strict {
            return Err(self.syntax(line, 1, "tabular array contains too many rows"));
        }
        let values = split_delimited(content, delimiter);
        let expected = fields.leaf_width;
        if values.len() != expected {
            return Err(self.syntax(
                line,
                1,
                &format!(
                    "tabular row has {} values but schema declares {expected}",
                    values.len()
                ),
            ));
        }
        self.emit(Event::ObjectStart { span })?;
        let mut index = 0;
        self.emit_field_values(&fields.fields, &values, &mut index, span, line)?;
        self.emit(Event::ObjectEnd { span })?;
        #[allow(
            clippy::expect_used,
            reason = "Row emission queues events without modifying the frame stack checked above."
        )]
        if let FrameKind::Tabular { observed, .. } =
            &mut self.frames.last_mut().expect("row frame").kind
        {
            *observed = observed
                .checked_add(1)
                .ok_or_else(|| DecodeError::Resource {
                    resource: "item-count".into(),
                })?;
        }
        Ok(())
    }

    fn emit_field_values(
        &mut self,
        fields: &[Field],
        values: &[&str],
        index: &mut usize,
        span: Span,
        line: &Line,
    ) -> Result<(), DecodeError> {
        for field in fields {
            if field.children.is_empty() {
                let token = values
                    .get(*index)
                    .ok_or_else(|| self.syntax(line, 1, "missing row value"))?;
                self.emit(Event::Key {
                    span,
                    value: Arc::clone(&field.key.value),
                    quoted: field.key.quoted,
                })?;
                let value = self.scalar(token, line, 1)?;
                self.emit(Event::Scalar { span, value })?;
                *index = index
                    .checked_add(1)
                    .ok_or_else(|| self.resource("fields"))?;
            } else {
                self.emit(Event::Key {
                    span,
                    value: Arc::clone(&field.key.value),
                    quoted: field.key.quoted,
                })?;
                self.emit(Event::ObjectStart { span })?;
                self.emit_field_values(&field.children, values, index, span, line)?;
                self.emit(Event::ObjectEnd { span })?;
            }
        }
        Ok(())
    }

    fn validate_additional_budget(
        &self,
        mut field_count: usize,
        mut name_bytes: usize,
    ) -> Result<(), DecodeError> {
        for frame in &self.frames {
            match &frame.kind {
                FrameKind::Object {
                    keys,
                    name_bytes: retained,
                } => {
                    field_count = field_count.saturating_add(keys.len());
                    name_bytes = name_bytes.saturating_add(*retained);
                }
                FrameKind::Keyed {
                    keys,
                    fields,
                    name_bytes: retained,
                    ..
                } => {
                    field_count = field_count
                        .saturating_add(keys.len())
                        .saturating_add(fields.field_count);
                    name_bytes = name_bytes
                        .saturating_add(*retained)
                        .saturating_add(fields.name_bytes);
                }
                FrameKind::Tabular { fields, .. } => {
                    field_count = field_count.saturating_add(fields.field_count);
                    name_bytes = name_bytes.saturating_add(fields.name_bytes);
                }
                FrameKind::Array { .. } => {}
            }
        }
        if field_count > self.config.maximum_fields {
            return Err(self.resource("fields"));
        }
        if name_bytes > self.config.maximum_name_bytes {
            return Err(self.resource("name-bytes"));
        }
        Ok(())
    }
    fn keyed_row(&mut self, content: &str, span: Span, line: &Line) -> Result<(), DecodeError> {
        let colon = find_unquoted(content.as_bytes(), b':')
            .ok_or_else(|| self.syntax(line, 1, "keyed entry is missing ':'"))?;
        #[allow(
            clippy::expect_used,
            reason = "Dispatch selected this handler from the current frame kind, before any stack mutation."
        )]
        let (declared, observed, fields, delimiter) =
            match &self.frames.last().expect("keyed frame").kind {
                FrameKind::Keyed {
                    declared,
                    observed,
                    fields,
                    delimiter,
                    ..
                } => (*declared, *observed, Arc::clone(fields), *delimiter),
                _ => return Err(self.syntax(line, 1, "keyed entry outside keyed object")),
            };
        if declared.is_some_and(|declared| observed >= declared) && self.config.strict {
            return Err(self.syntax(line, 1, "keyed object contains too many entries"));
        }
        let (name, rest) = content.split_at(colon);
        let value_text = rest
            .strip_prefix(':')
            .ok_or_else(|| self.syntax(line, 1, "missing colon"))?;
        let key = self.decode_key(trim_spaces(name), line)?;
        self.token_limit(&key.value, line)?;
        self.register_key(&key, line, "duplicate keyed entry")?;
        let values = split_delimited(trim_spaces(value_text), delimiter);
        let expected = fields.leaf_width;
        if values.len() != expected {
            return Err(self.syntax(
                line,
                colon
                    .checked_add(2)
                    .ok_or_else(|| self.resource("column"))?,
                "keyed entry row width does not match schema",
            ));
        }
        self.emit(Event::Key {
            span,
            value: key.value,
            quoted: key.quoted,
        })?;
        self.emit(Event::ObjectStart { span })?;
        let mut index = 0;
        self.emit_field_values(&fields.fields, &values, &mut index, span, line)?;
        self.emit(Event::ObjectEnd { span })?;
        #[allow(
            clippy::expect_used,
            reason = "Row emission queues events without modifying the frame stack checked above."
        )]
        if let FrameKind::Keyed { observed, .. } =
            &mut self.frames.last_mut().expect("row frame").kind
        {
            *observed = observed
                .checked_add(1)
                .ok_or_else(|| DecodeError::Resource {
                    resource: "item-count".into(),
                })?;
        }
        Ok(())
    }
    #[allow(
        clippy::too_many_lines,
        reason = "header grammar is parsed linearly with quoted-region awareness"
    )]
    #[allow(
        clippy::arithmetic_side_effects,
        reason = "Bracket and separator byte positions are bounded by the allocated line length. Diagnostics add at most two columns."
    )]
    fn header(&self, content: &str, line: &Line) -> Result<Header, DecodeError> {
        let start = self
            .header_start(content)
            .ok_or_else(|| self.syntax(line, 1, "invalid array header"))?;
        if matches!(
            content.as_bytes().get(..start).and_then(|head| head.last()),
            Some(b' ' | b'\t')
        ) {
            return Err(self.syntax(line, start + 1, "whitespace before array header bracket"));
        }
        let close = find_closing(content.as_bytes(), start, b'[', b']')
            .ok_or_else(|| self.syntax(line, start + 1, "unterminated array header"))?;
        let key = if start == 0 {
            None
        } else {
            Some(self.decode_key(content.split_at(start).0, line)?)
        };
        let raw_declaration = content.split_at(close).0.split_at(start + 1).1;
        let (declaration, delimiter) = if let Some(body) = raw_declaration.strip_suffix('|') {
            (body, Delimiter::Pipe)
        } else if let Some(body) = raw_declaration.strip_suffix('\t') {
            (body, Delimiter::Tab)
        } else if raw_declaration.ends_with(',') {
            return Err(self.syntax(line, start + 2, "comma is the implicit delimiter"));
        } else {
            (raw_declaration, Delimiter::Comma)
        };
        let keyed = declaration.ends_with(':');
        let declaration = declaration.strip_suffix(':').unwrap_or(declaration);
        if let Some(colon) = raw_declaration.find(':') {
            let suffix = raw_declaration.split_at(colon + 1).1;
            if !keyed
                || colon == 0
                || !raw_declaration
                    .split_at(colon)
                    .0
                    .bytes()
                    .all(|byte| byte.is_ascii_digit())
                || !matches!(suffix, "" | "|" | "\t")
            {
                return Err(self.syntax(line, start + 2, "malformed keyed header marker"));
            }
        }
        if declaration.is_empty()
            || !declaration.bytes().all(|byte| byte.is_ascii_digit())
            || (declaration.len() > 1 && declaration.starts_with('0'))
        {
            return Err(self.syntax(
                line,
                start + 2,
                "array count must be a canonical unsigned integer",
            ));
        }
        let declared = declaration.parse::<u64>().ok();
        let mut cursor = close + 1;
        let mut fields = Vec::new();
        if content.as_bytes().get(cursor) == Some(&b'{') {
            let field_close = find_closing(content.as_bytes(), cursor, b'{', b'}')
                .ok_or_else(|| self.syntax(line, cursor + 1, "unterminated field list"))?;
            fields = self.parse_fields(
                content.split_at(field_close).0.split_at(cursor + 1).1,
                delimiter,
                line,
            )?;
            if fields.is_empty() {
                return Err(self.syntax(line, cursor + 1, "tabular field list cannot be empty"));
            }
            cursor = field_close + 1;
        }
        if content.as_bytes().get(cursor) != Some(&b':') {
            return Err(self.syntax(line, cursor + 1, "array header must be followed by ':'"));
        }
        Ok(Header {
            key,
            declared,
            delimiter,
            fields,
            inline: trim_spaces(content.split_at(cursor + 1).1).to_owned(),
            keyed,
        })
    }

    #[allow(
        clippy::arithmetic_side_effects,
        reason = "Each brace and separator consumes at least one byte in this allocated field list."
    )]
    fn field_ranges<'a>(
        &self,
        text: &'a str,
        delimiter: Delimiter,
        line: &Line,
    ) -> Result<Vec<&'a str>, DecodeError> {
        let mut ranges = Vec::new();
        let (mut start, mut brace_depth, mut quoted, mut escaped) = (0, 0usize, false, false);
        for (index, byte) in text.bytes().enumerate() {
            if quoted {
                if escaped {
                    escaped = false;
                } else if byte == b'\\' {
                    escaped = true;
                } else if byte == b'"' {
                    quoted = false;
                }
                continue;
            }
            match byte {
                b'"' => quoted = true,
                b'{' => brace_depth += 1,
                b'}' => {
                    brace_depth = brace_depth.checked_sub(1).ok_or_else(|| {
                        self.syntax(line, index + 1, "unmatched field-list brace")
                    })?;
                }
                value if value == delimiter.byte() && brace_depth == 0 => {
                    if ranges.len() >= self.config.maximum_fields {
                        return Err(self.resource("fields"));
                    }
                    ranges.push(text.split_at(index).0.split_at(start).1);
                    start = index + 1;
                }
                b',' | b'|' | b'\t' if byte != delimiter.byte() => {
                    return Err(self.syntax(
                        line,
                        index + 1,
                        "field list delimiter does not match header",
                    ));
                }
                _ => {}
            }
        }
        if ranges.len() >= self.config.maximum_fields {
            return Err(self.resource("fields"));
        }
        ranges.push(text.split_at(start).1);
        Ok(ranges)
    }

    fn parse_fields(
        &self,
        text: &str,
        delimiter: Delimiter,
        line: &Line,
    ) -> Result<Vec<Field>, DecodeError> {
        let (mut field_count, mut name_bytes) = (0, 0);
        self.parse_fields_inner(text, delimiter, line, 1, &mut field_count, &mut name_bytes)
    }

    #[allow(
        clippy::arithmetic_side_effects,
        reason = "Nested groups and all delimiter positions are bounded by header bytes. Error columns add at most two."
    )]
    fn parse_fields_inner(
        &self,
        text: &str,
        delimiter: Delimiter,
        line: &Line,
        depth: usize,
        field_count: &mut usize,
        name_bytes: &mut usize,
    ) -> Result<Vec<Field>, DecodeError> {
        if depth > self.config.maximum_depth {
            return Err(self.resource("depth"));
        }
        let ranges = self.field_ranges(text, delimiter, line)?;
        let mut fields = Vec::new();
        let mut unique = std::collections::HashSet::new();
        for range in ranges {
            let entry = trim_spaces(range);
            if entry.is_empty() {
                return Err(self.syntax(line, 1, "field entry cannot be empty"));
            }
            let nested = find_unquoted(entry.as_bytes(), b'{');
            let (name, nested_fields) = if let Some(open) = nested {
                if open == 0 {
                    return Err(self.syntax(line, 1, "nested field group requires a name"));
                }
                if matches!(
                    entry.as_bytes().get(..open).and_then(|head| head.last()),
                    Some(b' ' | b'\t')
                ) {
                    return Err(self.syntax(line, open, "whitespace before nested field group"));
                }
                let close = find_closing(entry.as_bytes(), open, b'{', b'}').ok_or_else(|| {
                    self.syntax(line, open + 1, "unterminated nested field group")
                })?;
                if close + 1 != entry.len() {
                    return Err(self.syntax(
                        line,
                        close + 2,
                        "characters follow nested field group",
                    ));
                }
                (
                    entry.split_at(open).0,
                    Some((open, entry.split_at(close).0.split_at(open + 1).1)),
                )
            } else {
                (entry, None)
            };
            let key = self.decode_key(trim_spaces(name), line)?;
            self.token_limit(&key.value, line)?;
            *field_count = field_count
                .checked_add(1)
                .ok_or_else(|| self.resource("fields"))?;
            *name_bytes = name_bytes
                .checked_add(key.value.len())
                .ok_or_else(|| self.resource("name-bytes"))?;
            self.validate_additional_budget(*field_count, *name_bytes)?;
            if !unique.insert(Arc::clone(&key.value)) && self.config.strict {
                return Err(self.syntax(line, 1, "duplicate field in group"));
            }
            let children = if let Some((open, nested_fields)) = nested_fields {
                let children = self.parse_fields_inner(
                    nested_fields,
                    delimiter,
                    line,
                    depth + 1,
                    field_count,
                    name_bytes,
                )?;
                if children.is_empty() {
                    return Err(self.syntax(line, open + 1, "nested field group cannot be empty"));
                }
                children
            } else {
                Vec::new()
            };
            fields.push(Field { key, children });
        }
        Ok(fields)
    }

    #[allow(clippy::unused_self)]
    fn header_start(&self, content: &str) -> Option<usize> {
        let bytes = content.as_bytes();
        let bracket = find_unquoted(bytes, b'[')?;
        let colon = find_unquoted(bytes, b':')?;
        if colon < bracket { None } else { Some(bracket) }
    }

    fn scalar(&self, token: &str, line: &Line, column: usize) -> Result<Scalar, DecodeError> {
        if token.len() > self.config.maximum_token_bytes {
            return Err(self.resource("token-bytes"));
        }
        if token.starts_with('"') {
            return Ok(Scalar::String(self.quoted(token, line, column)?.into()));
        }
        match token {
            "null" => return Ok(Scalar::Null),
            "true" => return Ok(Scalar::Bool(true)),
            "false" => return Ok(Scalar::Bool(false)),
            _ => {}
        }
        if !forbidden_leading_zero(token) && looks_numeric(token) {
            match Number::parse(token) {
                Ok(number) => return Ok(Scalar::Number(number)),
                Err(tq_core::NumberError::Invalid) => {}
                Err(error) => {
                    return Err(self.resource(&format!("numeric-envelope: {error}")));
                }
            }
        }
        Ok(Scalar::String(token.into()))
    }

    fn decode_key(&self, token: &str, line: &Line) -> Result<DecodedKey, DecodeError> {
        if token.len() > self.config.maximum_token_bytes
            || token.len() > self.config.maximum_name_bytes
        {
            return Err(self.resource("name-bytes"));
        }
        if token.starts_with('"') {
            Ok(DecodedKey {
                value: self.quoted(token, line, 1)?.into(),
                quoted: true,
            })
        } else {
            Ok(DecodedKey {
                value: token.into(),
                quoted: false,
            })
        }
    }

    #[allow(
        clippy::arithmetic_side_effects,
        reason = "Token positions are bounded by an allocated line and escape lookahead adds at most five. Column and index are each at most isize::MAX plus the one-based offset."
    )]
    fn quoted(&self, token: &str, line: &Line, column: usize) -> Result<String, DecodeError> {
        let bytes = token.as_bytes();
        if bytes.first() != Some(&b'"') {
            return Err(self.syntax(line, column, "quoted token must begin with a quote"));
        }
        let mut output = String::new();
        let mut index = 1;
        while let Some(&byte) = bytes.get(index) {
            match byte {
                b'"' => {
                    if index + 1 != bytes.len() {
                        return Err(self.syntax(
                            line,
                            column + index,
                            "characters follow closing quote",
                        ));
                    }
                    return Ok(output);
                }
                b'\\' => {
                    index += 1;
                    let escaped = *bytes.get(index).ok_or_else(|| {
                        self.syntax(line, column + index, "unterminated string escape")
                    })?;
                    if escaped == b'u' {
                        let end = index + 5;
                        let digits = bytes.get(index + 1..end).ok_or_else(|| {
                            self.syntax(line, column + index, "incomplete Unicode escape")
                        })?;
                        if !digits.iter().all(u8::is_ascii_hexdigit) {
                            return Err(self.syntax(
                                line,
                                column + index,
                                "invalid Unicode escape",
                            ));
                        }
                        let text = std::str::from_utf8(digits)
                            .map_err(|_| self.syntax(line, column, "invalid Unicode escape"))?;
                        let code = u32::from_str_radix(text, 16).map_err(|_| {
                            self.syntax(line, column + index, "invalid Unicode escape")
                        })?;
                        let character = char::from_u32(code).ok_or_else(|| {
                            self.syntax(line, column + index, "surrogate escape is invalid")
                        })?;
                        output.push(character);
                        index += 4;
                    } else {
                        output.push(match escaped {
                            b'\\' => '\\',
                            b'"' => '"',
                            b'n' => '\n',
                            b'r' => '\r',
                            b't' => '\t',
                            _ => {
                                return Err(self.syntax(
                                    line,
                                    column + index,
                                    "invalid TOON string escape",
                                ));
                            }
                        });
                    }
                }
                _ => {
                    let tail = std::str::from_utf8(bytes.split_at(index).1).map_err(|_| {
                        self.syntax(line, column + index, "invalid UTF-8 in string")
                    })?;
                    let character = tail
                        .chars()
                        .next()
                        .ok_or_else(|| self.syntax(line, column, "incomplete string"))?;
                    output.push(character);
                    index += character.len_utf8() - 1;
                }
            }
            index += 1;
        }
        Err(self.syntax(line, column, "unterminated quoted string"))
    }

    fn finish_document(&mut self) -> Result<(), DecodeError> {
        let position = Span::new(self.source, self.byte_offset, self.byte_offset);
        if self.started {
            while !self.frames.is_empty() {
                let synthetic = Line {
                    end: self.byte_offset,
                    text: String::new(),
                    start: self.byte_offset,
                    number: self.line_number.max(1),
                };
                self.close_frame(position, &synthetic)?;
            }
        } else {
            self.started = true;
            self.emit(Event::DocumentStart { span: position })?;
            self.emit(Event::ObjectStart { span: position })?;
            self.emit(Event::ObjectEnd { span: position })?;
        }
        self.emit(Event::DocumentEnd { span: position })?;
        self.finished = true;
        Ok(())
    }

    #[allow(
        clippy::arithmetic_side_effects,
        reason = "Whitespace counts partition a single line and the indent divisor is checked for zero before use."
    )]
    fn indentation<'a>(&self, line: &'a Line) -> Result<(usize, &'a str), DecodeError> {
        let prefix = if line.number == 1 && line.text.starts_with('\u{feff}') {
            '\u{feff}'.len_utf8()
        } else {
            0
        };
        let bytes = line.text.as_bytes();
        let (mut end, mut spaces, mut tabs) = (prefix, 0, 0);
        while let Some(byte) = bytes.get(end) {
            match byte {
                b' ' => spaces += 1,
                b'\t' => tabs += 1,
                _ => break,
            }
            end += 1;
        }
        if end == bytes.len() && (!self.config.strict || tabs == 0) {
            return Ok((0, ""));
        }
        if self.config.strict && tabs > 0 {
            return Err(self.syntax(line, 1, "tabs are not allowed in indentation"));
        }
        if self.config.indent_size == 0 {
            return Err(self.syntax(line, 1, "indent size must be positive"));
        }
        if self.config.strict && spaces % self.config.indent_size != 0 {
            return Err(self.syntax(line, 1, "indentation is not a whole depth unit"));
        }
        Ok((
            tabs + spaces / self.config.indent_size,
            line.text.split_at(end).1,
        ))
    }

    fn ensure_depth(&self) -> Result<(), DecodeError> {
        if self.frames.len() > self.config.maximum_depth {
            Err(self.resource("depth"))
        } else {
            Ok(())
        }
    }

    fn token_limit(&self, token: &str, _line: &Line) -> Result<(), DecodeError> {
        if token.len() > self.config.maximum_token_bytes {
            Err(self.resource("token-bytes"))
        } else {
            Ok(())
        }
    }

    fn line_span(&self, line: &Line) -> Span {
        Span::new(self.source, line.start, line.end)
    }

    #[allow(clippy::unused_self)]
    fn syntax(&self, line: &Line, column: usize, message: &str) -> DecodeError {
        let bom = line.number == 1 && line.text.starts_with('\u{feff}');
        let Some(byte) = line
            .start
            .checked_add(if bom { 3 } else { 0 })
            .and_then(|start| start.checked_add(crate::byte_count(column.saturating_sub(1))))
        else {
            return self.resource("byte-offset");
        };
        let Some(column) = crate::byte_count(column).checked_add(u64::from(bom)) else {
            return self.resource("column");
        };
        let position = SourcePosition {
            byte,
            line: line.number,
            column,
        };
        DecodeError::Syntax {
            position,
            message: message.into(),
        }
    }

    #[allow(clippy::unused_self)]
    fn resource(&self, resource: &str) -> DecodeError {
        DecodeError::Resource {
            resource: resource.into(),
        }
    }

    fn read_line(&mut self) -> Result<Option<Line>, DecodeError> {
        let mut bytes = Vec::new();
        let mut consumed = 0_u64;
        let mut exceeded = false;
        loop {
            let available = self.reader.fill_buf().map_err(|error| DecodeError::Io {
                message: error.to_string().into(),
            })?;
            if available.is_empty() {
                break;
            }
            #[allow(
                clippy::arithmetic_side_effects,
                reason = "The newline position is within the available byte slice."
            )]
            let take = available
                .iter()
                .position(|byte| *byte == b'\n')
                .map_or(available.len(), |index| index + 1);
            if !exceeded {
                let remaining = self
                    .config
                    .maximum_line_bytes
                    .saturating_add(1)
                    .saturating_sub(bytes.len());
                bytes.extend_from_slice(available.split_at(take.min(remaining)).0);
                exceeded = bytes.len() > self.config.maximum_line_bytes;
            }
            consumed = consumed.saturating_add(crate::byte_count(take));
            let ended = available.get(take.saturating_sub(1)) == Some(&b'\n');
            self.reader.consume(take);
            if ended {
                break;
            }
        }
        if consumed == 0 && bytes.is_empty() {
            return Ok(None);
        }
        self.line_number = self
            .line_number
            .checked_add(1)
            .ok_or_else(|| self.resource("line-number"))?;
        let start = self.byte_offset;
        self.byte_offset = self
            .byte_offset
            .checked_add(consumed)
            .ok_or_else(|| self.resource("byte-offset"))?;
        if exceeded {
            return Err(self.resource("line-bytes"));
        }
        if bytes.last() == Some(&b'\n') {
            bytes.pop();
        }
        if bytes.last() == Some(&b'\r') {
            bytes.pop();
        }
        while bytes.last() == Some(&b' ') {
            bytes.pop();
        }
        #[allow(
            clippy::arithmetic_side_effects,
            reason = "The valid UTF-8 prefix lies within the consumed line whose end was checked above."
        )]
        let text = String::from_utf8(bytes).map_err(|error| DecodeError::Syntax {
            position: SourcePosition {
                byte: start + crate::byte_count(error.utf8_error().valid_up_to()),
                line: self.line_number,
                column: crate::byte_count(error.utf8_error().valid_up_to()) + 1,
            },
            message: "invalid UTF-8".into(),
        })?;
        let end = start
            .checked_add(crate::byte_count(text.len()))
            .ok_or_else(|| self.resource("byte-offset"))?;
        Ok(Some(Line {
            end,
            text,
            start,
            number: self.line_number,
        }))
    }
}

/// Decoder-or-consumer error from [`Decoder::decode_into`].
#[derive(Debug)]
pub enum DecodeIntoError<E> {
    /// TOON decoder failure.
    Decode(DecodeError),
    /// Event consumer failure.
    Consumer(E),
}

impl<E> From<DecodeError> for DecodeIntoError<E> {
    fn from(value: DecodeError) -> Self {
        Self::Decode(value)
    }
}

fn list_marker(content: &str) -> bool {
    content == "-" || content.starts_with("- ")
}

fn find_unquoted(bytes: &[u8], target: u8) -> Option<usize> {
    let mut quoted = false;
    let mut escaped = false;
    for (index, byte) in bytes.iter().copied().enumerate() {
        if escaped {
            escaped = false;
        } else if byte == b'\\' && quoted {
            escaped = true;
        } else if byte == b'"' {
            quoted = !quoted;
        } else if byte == target && !quoted {
            return Some(index);
        }
    }
    None
}

fn find_closing(bytes: &[u8], start: usize, open: u8, close: u8) -> Option<usize> {
    let mut quoted = false;
    let mut escaped = false;
    let mut depth = 0_usize;
    for (index, byte) in bytes.iter().copied().enumerate().skip(start) {
        if escaped {
            escaped = false;
        } else if byte == b'\\' && quoted {
            escaped = true;
        } else if byte == b'"' {
            quoted = !quoted;
        } else if !quoted && byte == open {
            depth = depth.checked_add(1)?;
        } else if !quoted && byte == close {
            depth = depth.checked_sub(1)?;
            if depth == 0 {
                return Some(index);
            }
        }
    }
    None
}

fn trim_spaces(text: &str) -> &str {
    text.trim_matches(' ')
}

#[allow(
    clippy::arithmetic_side_effects,
    reason = "A matched ASCII delimiter consumes exactly one byte within the input."
)]
fn split_delimited(text: &str, delimiter: Delimiter) -> Vec<&str> {
    if text.is_empty() {
        return Vec::new();
    }
    let bytes = text.as_bytes();
    let mut values = Vec::new();
    let mut start = 0;
    let mut quoted = false;
    let mut escaped = false;
    for (index, byte) in bytes.iter().copied().enumerate() {
        if escaped {
            escaped = false;
        } else if byte == b'\\' && quoted {
            escaped = true;
        } else if byte == b'"' {
            quoted = !quoted;
        } else if byte == delimiter.byte() && !quoted {
            values.push(trim_spaces(text.split_at(index).0.split_at(start).1));
            start = index + 1;
        }
    }
    values.push(trim_spaces(text.split_at(start).1));
    values
}

fn forbidden_leading_zero(token: &str) -> bool {
    let digits = token.strip_prefix('-').unwrap_or(token);
    digits.len() > 1
        && digits.starts_with('0')
        && digits.as_bytes().get(1).is_some_and(u8::is_ascii_digit)
}

fn looks_numeric(token: &str) -> bool {
    token
        .as_bytes()
        .first()
        .is_some_and(|byte| byte.is_ascii_digit() || *byte == b'-')
}

#[cfg(test)]
mod tests {
    use std::io::{BufReader, Cursor};

    use tq_core::SourceId;

    use crate::{DecoderConfig, Event};

    use super::Decoder;

    fn events(input: &[u8]) -> Result<Vec<Event>, crate::DecodeError> {
        let mut decoder = Decoder::new(
            BufReader::with_capacity(3, Cursor::new(input)),
            SourceId::new(1),
            DecoderConfig::default(),
        );
        let mut events = Vec::new();
        while let Some(event) = decoder.next_event()? {
            events.push(event);
        }
        Ok(events)
    }

    #[test]
    fn event_contract_covers_object_inline_tabular_and_expanded_arrays() {
        for input in [
            "name: Ada\nage: 30",
            "tags[3]: admin,ops,dev",
            "items[2]{id,name}:\n  1,Ada\n  2,Bob",
            "items[2]:\n  - id: 1\n    name: A\n  - [2]: x,y",
        ] {
            let decoded =
                events(input.as_bytes()).unwrap_or_else(|error| panic!("{input}: {error}"));
            assert!(matches!(decoded.first(), Some(Event::DocumentStart { .. })));
            assert!(matches!(decoded.last(), Some(Event::DocumentEnd { .. })));
        }
    }

    #[test]
    fn hostile_limits_and_syntax_fail_without_proportional_allocation() {
        assert!(events(b"items[999999999999999999999999]:").is_err());
        assert!(events(b"items[2]: a").is_err());
        assert!(events(b"name: \"bad\\x\"").is_err());
        assert!(events(b"a:\n   b: 1").is_err());
        assert!(events(b"\xff").is_err());

        let config = DecoderConfig {
            maximum_line_bytes: 4,
            ..DecoderConfig::default()
        };
        let mut decoder = Decoder::new(
            BufReader::new(Cursor::new(b"12345\n")),
            SourceId::new(0),
            config,
        );
        assert!(decoder.next_event().is_err());
    }

    #[test]
    fn event_stream_is_invariant_across_reader_chunk_boundaries() {
        let input = b"meta:\n  ok: true\nitems[3]{id,name}:\n  1,Ada\n  2,\"B, B\"\n  3,Cyd\n";
        let expected = events(input).unwrap();
        for capacity in 1..=input.len() + 2 {
            let mut decoder = Decoder::new(
                BufReader::with_capacity(capacity, Cursor::new(input)),
                SourceId::new(1),
                DecoderConfig::default(),
            );
            let mut actual = Vec::new();
            while let Some(event) = decoder.next_event().unwrap() {
                actual.push(event);
            }
            assert_eq!(actual, expected, "reader capacity {capacity}");
        }
    }

    #[test]
    fn recursive_and_keyed_headers_reconstruct_depth_first_objects() {
        let nested = events(b"people[1]{name,profile{city,zip}}:\n  Ada,Paris,75000").unwrap();
        let keys = nested
            .iter()
            .filter_map(|event| match event {
                Event::Key { value, .. } => Some(value.as_ref()),
                _ => None,
            })
            .collect::<Vec<_>>();
        assert_eq!(keys, ["people", "name", "profile", "city", "zip"]);

        let keyed = events(b"[2:]{age}:\n  alice: 30\n  bob: 40").unwrap();
        let keys = keyed
            .iter()
            .filter_map(|event| match event {
                Event::Key { value, .. } => Some(value.as_ref()),
                _ => None,
            })
            .collect::<Vec<_>>();
        assert_eq!(keys, ["alice", "age", "bob", "age"]);
    }

    #[test]
    fn lexical_comments_crlf_bom_and_control_escapes_are_accepted() {
        let decoded = events(b"\xef\xbb\xbf# comment\r\nname: \"\\u0001\"\r\n").unwrap();
        assert!(decoded.iter().any(|event| matches!(
            event,
            Event::Scalar { value: crate::Scalar::String(value), .. } if value.as_ref() == "\u{1}"
        )));
    }
    #[test]
    fn malformed_headers_are_errors_in_both_modes() {
        for strict in [true, false] {
            for input in ["[03]: a,b", "a[2|]{x,y}: 1|2"] {
                let mut decoder = Decoder::new(
                    Cursor::new(input.as_bytes()),
                    SourceId::new(1),
                    DecoderConfig {
                        strict,
                        ..DecoderConfig::default()
                    },
                );
                assert!(decoder.decode_into(&mut crate::DomBuilder::new()).is_err());
            }
        }
    }

    #[test]
    fn strict_header_grammar_and_blank_span_boundaries_are_enforced() {
        for input in [
            "m[2|:]{v}:",
            "m[2:,]{v}:",
            "items[2]{a|b}:",
            "foo [2]: x,y",
            "items[1]{a}: value",
        ] {
            assert!(events(input.as_bytes()).is_err(), "{input:?}");
        }
        assert!(events(b"items[2]:\n\n  - a\n  - b").is_ok());
        assert!(events(b"items[2]:\n  - a\n\n  - b").is_err());
    }
    #[test]
    fn non_strict_row_widths_remain_errors_when_events_are_discarded() {
        for input in [
            "items[1]{x,meta{y}}:\n  1",
            "items[1]{x}:\n  1,2",
            "m[1:]{x,meta{y}}:\n  k: 1",
            "m[1:]{x}:\n  k: 1,2",
        ] {
            let mut decoder = Decoder::new(
                BufReader::with_capacity(1, Cursor::new(input.as_bytes())),
                SourceId::new(1),
                DecoderConfig {
                    strict: false,
                    ..DecoderConfig::default()
                },
            );
            let error = loop {
                match decoder.next_event() {
                    Ok(Some(_)) => {}
                    Ok(None) => panic!("{input:?} accepted a width mismatch"),
                    Err(error) => break error,
                }
            };
            assert!(matches!(error, crate::DecodeError::Syntax { .. }));
        }
    }

    #[test]
    fn recovered_depth_jumps_keep_semantic_resource_limits() {
        let input = b"a:\n        b:\n              c: 1\n        d: 2\nz: 3";
        for capacity in [1, 3, input.len()] {
            for retain in [false, true] {
                for maximum_depth in [2, 3] {
                    let mut decoder = Decoder::new(
                        BufReader::with_capacity(capacity, Cursor::new(input)),
                        SourceId::new(1),
                        DecoderConfig {
                            strict: false,
                            maximum_depth,
                            ..DecoderConfig::default()
                        },
                    );
                    let mut builder = crate::DomBuilder::new();
                    let result = loop {
                        match decoder.next_event() {
                            Ok(Some(event)) => {
                                if retain {
                                    crate::EventConsumer::consume(&mut builder, event).unwrap();
                                }
                            }
                            Ok(None) => break Ok(()),
                            Err(error) => break Err(error),
                        }
                    };
                    if maximum_depth == 2 {
                        assert!(matches!(result, Err(crate::DecodeError::Resource { .. })));
                    } else {
                        result.unwrap();
                        if retain {
                            assert_eq!(
                                builder.finish().unwrap().to_string(),
                                r#"{"a":{"b":{"c":1},"d":2},"z":3}"#
                            );
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn discarded_events_obey_semantic_container_depth() {
        for (input, depth) in [
            ("", 1),
            ("[]", 1),
            ("x: []", 2),
            ("[1]{x}:\n  1", 2),
            ("[1]{g{x}}:\n  1", 3),
            ("[1:]{x}:\n  a: 1", 2),
            ("[1:]{g{x}}:\n  a: 1", 3),
            ("[1]:\n  - x: []", 3),
        ] {
            let decode = |maximum_depth, retain| {
                let mut decoder = Decoder::new(
                    Cursor::new(input.as_bytes()),
                    SourceId::new(1),
                    DecoderConfig {
                        maximum_depth,
                        ..DecoderConfig::default()
                    },
                );
                let mut retained = Vec::new();
                while let Some(event) = decoder.next_event()? {
                    if retain {
                        retained.push(event);
                    }
                }
                Ok::<_, crate::DecodeError>(retained)
            };
            assert!(
                matches!(
                    decode(depth - 1, false),
                    Err(crate::DecodeError::Resource { .. })
                ),
                "{input:?} escaped depth {depth}"
            );
            assert_eq!(
                decode(depth, true).unwrap(),
                events(input.as_bytes()).unwrap()
            );
        }
    }

    #[test]
    fn active_names_and_schema_nodes_share_aggregate_limits() {
        for (input, fields, bytes) in [
            ("a:\n  b: 1", 2, 2),
            ("aaa:\n  bb: 1", 2, 5),
            ("a[1]{b}:\n  1", 2, 2),
            ("[1:]{a{b}}:\n  c: 1", 3, 3),
            ("a:\n  b[1]{c{d}}:\n    1", 4, 4),
        ] {
            let decode = |maximum_fields, maximum_name_bytes, retain| {
                let mut decoder = Decoder::new(
                    Cursor::new(input.as_bytes()),
                    SourceId::new(1),
                    DecoderConfig {
                        maximum_fields,
                        maximum_name_bytes,
                        ..DecoderConfig::default()
                    },
                );
                let mut retained = Vec::new();
                while let Some(event) = decoder.next_event()? {
                    if retain {
                        retained.push(event);
                    }
                }
                Ok::<_, crate::DecodeError>(retained)
            };
            for limits in [(fields - 1, bytes), (fields, bytes - 1)] {
                assert!(
                    matches!(
                        decode(limits.0, limits.1, false),
                        Err(crate::DecodeError::Resource { .. })
                    ),
                    "{input:?} escaped aggregate limit {limits:?}"
                );
            }
            assert_eq!(
                decode(fields, bytes, true).unwrap(),
                events(input.as_bytes()).unwrap()
            );
        }
    }
}
