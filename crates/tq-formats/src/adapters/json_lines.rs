//! JSON Lines record boundaries, physical positions and per-record limits.
use super::{DecodeOptions, validate_document_value};
use crate::{Document, FormatError, InputFormat};
use serde::Deserialize;
use std::io::{BufRead, BufReader};
use tq_core::Value;
/// Incremental JSON Lines document source with bounded physical records.
#[derive(Debug)]
pub struct JsonLinesDocumentSource<R> {
    reader: R,
    identity: String,
    options: DecodeOptions,
    physical_line: u64,
    record_index: u64,
    source_bytes: usize,
    line: Vec<u8>,
}

impl<R: BufRead> JsonLinesDocumentSource<R> {
    /// Creates a JSON Lines source over a buffered reader.
    #[must_use]
    pub fn new(reader: R, identity: impl Into<String>, options: DecodeOptions) -> Self {
        Self {
            reader,
            identity: identity.into(),
            options,
            physical_line: 0,
            record_index: 0,
            source_bytes: 0,
            line: Vec::new(),
        }
    }

    fn read_line(&mut self) -> Result<bool, FormatError> {
        self.line.clear();
        loop {
            let available = self.reader.fill_buf()?;
            if available.is_empty() {
                return Ok(!self.line.is_empty());
            }
            let newline = available.iter().position(|byte| *byte == b'\n');
            let content_bytes = newline.unwrap_or(available.len());
            if self.line.len().saturating_add(content_bytes) > self.options.maximum_line_bytes {
                return Err(FormatError::ResourceLine {
                    identity: self.identity.clone(),
                    line: self.physical_line.saturating_add(1),
                    resource: "line-bytes",
                });
            }
            let consumed = content_bytes.saturating_add(usize::from(newline.is_some()));
            let next_source_bytes = self.source_bytes.saturating_add(consumed);
            if next_source_bytes > self.options.maximum_source_bytes {
                return Err(FormatError::ResourceLine {
                    identity: self.identity.clone(),
                    line: self.physical_line.saturating_add(1),
                    resource: "source-bytes",
                });
            }
            self.line
                .extend_from_slice(available.split_at(content_bytes).0);
            self.reader.consume(consumed);
            self.source_bytes = next_source_bytes;
            if newline.is_some() {
                return Ok(true);
            }
        }
    }

    /// Returns the next non-empty physical record and its one-based line.
    ///
    /// # Errors
    ///
    /// Returns bounded line or input I/O failures.
    pub fn next_record(&mut self) -> Result<Option<(Vec<u8>, u64)>, FormatError> {
        loop {
            if !self.read_line()? {
                return Ok(None);
            }
            self.physical_line = self.physical_line.saturating_add(1);
            if self.line.is_empty() {
                continue;
            }
            return Ok(Some((self.line.clone(), self.physical_line)));
        }
    }

    /// Returns the next ordered JSON Lines document.
    ///
    /// # Errors
    ///
    /// Returns bounded line, JSON syntax, numeric, token, or depth failures.
    pub fn next_document(&mut self) -> Result<Option<Document>, FormatError> {
        let Some((line, physical_line)) = self.next_record()? else {
            return Ok(None);
        };
        let value = decode_json_line(&line, &self.identity, physical_line, self.options)?;
        let index = self.record_index;
        self.record_index = self.record_index.saturating_add(1);
        Ok(Some(Document {
            value,
            identity: self.identity.clone(),
            format: InputFormat::JsonLines,
            index,
            line_number: physical_line,
        }))
    }
}

impl<R: BufRead> crate::DocumentSource for JsonLinesDocumentSource<R> {
    fn next_document(&mut self) -> Result<Option<Document>, FormatError> {
        Self::next_document(self)
    }
}

/// Decodes strict one-value-per-line JSON into ordered documents.
///
/// # Errors
///
/// Returns line, syntax, numeric, token, or depth failures with physical line context.
pub fn decode_json_lines(
    bytes: &[u8],
    identity: impl Into<String>,
    options: DecodeOptions,
) -> Result<Vec<Document>, FormatError> {
    if bytes.len() > options.maximum_source_bytes {
        return Err(FormatError::Resource("source-bytes"));
    }
    let mut source = JsonLinesDocumentSource::new(BufReader::new(bytes), identity, options);
    let mut documents = Vec::new();
    while let Some(document) = source.next_document()? {
        documents.push(document);
    }
    Ok(documents)
}

fn decode_json_line(
    bytes: &[u8],
    identity: &str,
    physical_line: u64,
    options: DecodeOptions,
) -> Result<Value, FormatError> {
    let (mut guard, failure) = crate::json_limits::JsonLimitReader::new(
        (),
        options.maximum_depth,
        options.maximum_token_bytes,
    );
    #[allow(
        clippy::expect_used,
        reason = "Every check failure calls reject, which stores the resource name before returning."
    )]
    guard.check(bytes).map_err(|_| FormatError::ResourceLine {
        identity: identity.to_owned(),
        line: physical_line,
        resource: failure.get().expect("guard records the exceeded limit"),
    })?;
    let mut decoder = serde_json::Deserializer::from_slice(bytes);
    decoder.disable_recursion_limit();
    let syntax_error = |error| FormatError::Parse {
        format: InputFormat::JsonLines,
        message: format!("{identity}:{physical_line}: {error}"),
    };
    let value = Value::deserialize(&mut decoder).map_err(syntax_error)?;
    decoder.end().map_err(syntax_error)?;
    validate_document_value(&value, 0, options).map_err(|resource| FormatError::ResourceLine {
        identity: identity.to_owned(),
        line: physical_line,
        resource,
    })?;
    Ok(value)
}

#[cfg(test)]
mod tests {
    use super::{
        BufReader, DecodeOptions, InputFormat, JsonLinesDocumentSource, decode_json_lines,
    };
    #[test]
    fn json_lines_preserves_records_lines_and_exact_numbers() {
        let input = b"{\"n\":9007199254740993}\n\ntrue\n[1,2]";
        let documents =
            decode_json_lines(input, "records.jsonl", DecodeOptions::default()).unwrap();
        assert_eq!(documents.len(), 3);
        assert_eq!(documents[0].value.to_string(), r#"{"n":9007199254740993}"#);
        assert_eq!(documents[2].value.to_string(), "[1,2]");
        assert_eq!(documents[2].format, InputFormat::JsonLines);

        let error = decode_json_lines(b"true\n1 2\n", "bad.jsonl", DecodeOptions::default())
            .unwrap_err()
            .to_string();
        assert!(error.contains("bad.jsonl:2"));
    }

    #[test]
    fn json_lines_enforces_line_token_and_depth_limits() {
        let line_error = decode_json_lines(
            b"{\"long\":true}\n",
            "line.jsonl",
            DecodeOptions {
                maximum_line_bytes: 4,
                ..DecodeOptions::default()
            },
        )
        .unwrap_err()
        .to_string();
        assert!(line_error.contains("line.jsonl"));
        assert!(line_error.contains("line 1"));

        assert!(
            decode_json_lines(
                b"\"long\"\n",
                "token.jsonl",
                DecodeOptions {
                    maximum_token_bytes: 3,
                    ..DecodeOptions::default()
                },
            )
            .is_err()
        );
        assert!(
            decode_json_lines(
                b"[[true]]\n",
                "depth.jsonl",
                DecodeOptions {
                    maximum_depth: 1,
                    ..DecodeOptions::default()
                },
            )
            .is_err()
        );
    }

    #[test]
    fn json_lines_source_enforces_cumulative_source_limit() {
        let mut source = JsonLinesDocumentSource::new(
            BufReader::new(b"1\n2\n".as_slice()),
            "limited.jsonl",
            DecodeOptions {
                format: InputFormat::JsonLines,
                maximum_source_bytes: 2,
                ..DecodeOptions::default()
            },
        );
        assert!(source.next_document().unwrap().is_some());
        let error = source.next_document().unwrap_err().to_string();
        assert!(error.contains("limited.jsonl"));
        assert!(error.contains("source-bytes"));
    }
}
