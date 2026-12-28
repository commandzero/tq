//! Pull-oriented decoding of JSON text sequences.
use super::{
    DEFAULT_MAXIMUM_FRAME_BYTES, DecodeOptions,
    json::{format_json_input_error, json_limit_error, parse_json_record},
};
use crate::{Document, DocumentSource, FormatError, InputFormat};
use std::io::{BufRead, BufReader};
use tq_core::{JsonInputError, JsonInputOptions, Value};

mod diagnostics;
mod framing;
mod record;
mod scan;
#[cfg(test)]
mod tests;

use framing::Frames;
use record::Record;
use scan::{Invalid, Scan};

/// Pull-oriented RS source. It scans only until one complete JSON token is
/// available, then decodes that slice once. This preserves finite consumers
/// on live pipes while avoiding reparsing an ever-growing record.
pub struct JsonSequenceDocumentSource<R: BufRead> {
    frames: Frames<R>,
    record: Record,
    identity: String,
    json_options: JsonInputOptions,
    document_index: u64,
    terminal: bool,
}
impl<R: BufRead> JsonSequenceDocumentSource<R> {
    /// Creates a pull source that resynchronizes at each ASCII RS marker.
    #[must_use]
    pub fn new(reader: R, identity: impl Into<String>) -> Self {
        Self::with_options(reader, identity, JsonInputOptions::default())
    }

    /// Creates a pull source with explicit JSON resource limits.
    #[must_use]
    pub fn with_options(
        reader: R,
        identity: impl Into<String>,
        json_options: JsonInputOptions,
    ) -> Self {
        Self::with_options_and_maximum_frame_bytes(
            reader,
            identity,
            json_options,
            DEFAULT_MAXIMUM_FRAME_BYTES,
        )
    }

    /// Creates a pull source with explicit JSON and frame-byte resource limits.
    #[must_use]
    pub fn with_options_and_maximum_frame_bytes(
        reader: R,
        identity: impl Into<String>,
        json_options: JsonInputOptions,
        maximum_frame_bytes: usize,
    ) -> Self {
        Self {
            frames: Frames::new(reader, maximum_frame_bytes),
            record: Record::default(),
            identity: identity.into(),
            json_options,
            document_index: 0,
            terminal: false,
        }
    }

    /// Returns the next decoded result or one recoverable record error.
    ///
    /// # Errors
    ///
    /// Returns an I/O error when the source cannot be read, or a framing error
    /// when the JSON-sequence stream cannot be advanced.
    pub fn next_record(&mut self) -> Result<Option<Result<Document, FormatError>>, FormatError> {
        if self.terminal {
            return Ok(None);
        }
        let result = self.pull();
        self.terminal = matches!(result, Err(FormatError::Resource(_)));
        result
    }

    fn pull(&mut self) -> Result<Option<Result<Document, FormatError>>, FormatError> {
        if let Some(error) = self.frames.start(&mut self.record, &self.identity)? {
            return Ok(Some(Err(error)));
        }
        if self.frames.eof() {
            return Ok(None);
        }
        loop {
            match self.record.scan(self.frames.boundary(), self.json_options) {
                Scan::Empty if self.frames.eof() => return Ok(None),
                Scan::Empty => self.frames.next_frame(&mut self.record),
                Scan::Complete { start, end } => return self.decode(start, end).map(Some),
                Scan::Invalid { offset, kind } => {
                    return self.recover(offset, kind).map(|error| Some(Err(error)));
                }
                Scan::Limit(limit) => return Err(json_limit_error(limit)),
                Scan::NeedMore => self.frames.read_byte(&mut self.record)?,
            }
        }
    }

    fn recover(&mut self, offset: usize, kind: Invalid) -> Result<FormatError, FormatError> {
        let position = self.record.scan_position(offset, self.frames.boundary());
        let eof = self.frames.eof();
        self.frames.skip_to_separator()?;
        let message =
            diagnostics::scan_error(kind, position, eof, self.frames.line, self.frames.index);
        Ok(parse_error(message))
    }

    fn decode(
        &mut self,
        start: usize,
        end: usize,
    ) -> Result<Result<Document, FormatError>, FormatError> {
        let bytes = self.record.bytes.split_at(end).0.split_at(start).1;
        let value = match parse_json_record(bytes, self.json_options) {
            Ok(value) => value,
            Err(error @ JsonInputError::Limit { .. }) => {
                return Err(format_json_input_error(error));
            }
            Err(error) => {
                let message = self.record.structured_error(start, end, &error.to_string());
                self.frames.skip_to_separator()?;
                return Ok(Err(parse_error(message)));
            }
        };
        if matches!(value, Value::Number(_)) && self.frames.boundary() {
            return Ok(Err(parse_error(
                self.record.truncated_number(end, self.frames.eof()),
            )));
        }
        let document = Document {
            value,
            identity: self.identity.clone(),
            format: InputFormat::JsonSequence,
            index: self.document_index,
            line_number: self.record.consume(end),
        };
        self.document_index = self.document_index.saturating_add(1);
        Ok(Ok(document))
    }
}

fn parse_error(message: String) -> FormatError {
    FormatError::Parse {
        format: InputFormat::JsonSequence,
        message,
    }
}
impl<R: BufRead> DocumentSource for JsonSequenceDocumentSource<R> {
    fn next_document(&mut self) -> Result<Option<Document>, FormatError> {
        match self.next_record()? {
            None => Ok(None),
            Some(Ok(document)) => Ok(Some(document)),
            Some(Err(error)) => Err(error),
        }
    }
}

/// Decodes all JSON Text Sequence records, returning the first malformed
/// record as an input error.
///
/// # Errors
///
/// Returns source I/O, framing, or JSON syntax failures.
pub fn decode_json_sequence(
    bytes: &[u8],
    identity: impl Into<String>,
) -> Result<Vec<Document>, FormatError> {
    decode_json_sequence_with_options(bytes, identity, DecodeOptions::default())
}

/// Decodes JSON Text Sequence records with explicit JSON resource limits.
///
/// # Errors
///
/// Returns source I/O, framing, JSON syntax, numeric-envelope, or
/// resource-limit failures.
pub fn decode_json_sequence_with_options(
    bytes: &[u8],
    identity: impl Into<String>,
    options: DecodeOptions,
) -> Result<Vec<Document>, FormatError> {
    if bytes.len() > options.maximum_source_bytes {
        return Err(FormatError::Resource("source-bytes"));
    }
    let json_options = JsonInputOptions {
        maximum_depth: options.maximum_depth,
        maximum_token_bytes: options.maximum_token_bytes,
    };
    let mut source = JsonSequenceDocumentSource::with_options_and_maximum_frame_bytes(
        BufReader::new(bytes),
        identity,
        json_options,
        options.maximum_frame_bytes,
    );
    let mut documents = Vec::new();
    while let Some(record) = source.next_record()? {
        documents.push(record?);
    }
    Ok(documents)
}
