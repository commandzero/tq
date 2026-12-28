//! JSON value streams and single JSON5 documents.
use super::DecodeOptions;
use crate::jq_json_reader::JsonSource;
use crate::json5_input::{PreprocessError, preprocess};
use crate::{Document, FormatError, InputFormat};
use std::io::{Cursor, Read};
use tq_core::{JsonInput, JsonInputError, JsonInputOptions, JsonLimit, Value};
/// Incremental source for whitespace-separated JSON values.
pub struct JsonDocumentSource<R: Read> {
    reader: JsonInput<JsonSource<R>>,
    identity: String,
    index: u64,
}

impl<R: Read> JsonDocumentSource<R> {
    /// Creates a pull source that parses only the next requested JSON value.
    #[must_use]
    pub fn new(reader: R, identity: impl Into<String>) -> Self {
        Self::with_options(reader, identity, JsonInputOptions::default())
    }

    /// Creates a pull source with explicit JSON resource limits.
    #[must_use]
    pub fn with_options(reader: R, identity: impl Into<String>, options: JsonInputOptions) -> Self {
        Self::with_source(JsonSource::new(reader, false), identity, options)
    }

    fn with_source(
        source: JsonSource<R>,
        identity: impl Into<String>,
        options: JsonInputOptions,
    ) -> Self {
        Self {
            reader: JsonInput::new(source, options),
            identity: identity.into(),
            index: 0,
        }
    }

    /// Creates a pull source from the complete adapter controls.
    #[must_use]
    pub fn with_decode_options(
        reader: R,
        identity: impl Into<String>,
        options: DecodeOptions,
    ) -> Self {
        Self::with_line_numbers(reader, identity, options, false)
    }

    pub(crate) fn with_line_numbers(
        reader: R,
        identity: impl Into<String>,
        options: DecodeOptions,
        jq_line_numbers: bool,
    ) -> Self {
        Self::with_source(
            JsonSource::new(reader, jq_line_numbers),
            identity,
            JsonInputOptions {
                maximum_depth: options.maximum_depth,
                maximum_token_bytes: options.maximum_token_bytes,
            },
        )
    }
}

impl<R: Read> JsonDocumentSource<R> {
    /// Pulls the next complete JSON document without requiring whole-source buffering.
    ///
    /// # Errors
    ///
    /// Returns a typed JSON syntax, I/O, or resource-limit failure.
    pub fn next_document(&mut self) -> Result<Option<Document>, FormatError> {
        let mut checkpoint = || Ok(());
        let Some(value) = self
            .reader
            .next_value(&mut checkpoint)
            .map_err(format_json_input_error)?
        else {
            return Ok(None);
        };
        let index = self.index;
        self.index = self.index.saturating_add(1);
        let line_number = self
            .reader
            .source()
            .line_number()
            .unwrap_or_else(|| crate::count_u64(self.reader.position().line));
        Ok(Some(Document {
            value,
            identity: self.identity.clone(),
            format: InputFormat::Json,
            index,
            line_number,
        }))
    }
}

impl<R: Read> crate::DocumentSource for JsonDocumentSource<R> {
    fn next_document(&mut self) -> Result<Option<Document>, FormatError> {
        Self::next_document(self)
    }
}

pub(super) fn parse_json_record(
    bytes: &[u8],
    options: JsonInputOptions,
) -> Result<Value, JsonInputError> {
    let mut reader = JsonInput::new(Cursor::new(bytes), options);
    let mut checkpoint = || Ok(());
    let value = reader.next_value(&mut checkpoint).and_then(|value| {
        value.ok_or_else(|| JsonInputError::Syntax {
            position: reader.position(),
            message: "expected JSON value".into(),
        })
    })?;
    reader.check_end(&mut checkpoint)?;
    Ok(value)
}

pub(super) const fn json_limit_error(limit: JsonLimit) -> FormatError {
    FormatError::Resource(match limit {
        JsonLimit::TokenBytes => "token-bytes",
        JsonLimit::Depth => "depth",
    })
}

pub(super) fn format_json_input_error(error: JsonInputError) -> FormatError {
    match error {
        JsonInputError::Io(error) => FormatError::Io(error),
        JsonInputError::Limit { limit, .. } => json_limit_error(limit),
        JsonInputError::Consumer(error) => FormatError::Parse {
            format: InputFormat::Json,
            message: error.to_string(),
        },
        error @ JsonInputError::Syntax { .. } => FormatError::Parse {
            format: InputFormat::Json,
            message: error.to_string(),
        },
    }
}

/// Decodes ordered, arbitrary-precision-aware JSON documents.
///
/// # Errors
///
/// Returns JSON syntax/trailing-content or numeric-envelope failures.
pub fn decode_json(
    bytes: &[u8],
    identity: impl Into<String>,
) -> Result<Vec<Document>, FormatError> {
    decode_json_with_options(bytes, identity, DecodeOptions::default())
}

/// Decodes ordered JSON documents with explicit depth and token limits.
///
/// # Errors
///
/// Returns source I/O, JSON syntax/trailing-content, numeric-envelope, or
/// resource-limit failures.
pub fn decode_json_with_options(
    bytes: &[u8],
    identity: impl Into<String>,
    options: DecodeOptions,
) -> Result<Vec<Document>, FormatError> {
    if bytes.len() > options.maximum_source_bytes {
        return Err(FormatError::Resource("source-bytes"));
    }
    let mut source = JsonDocumentSource::with_decode_options(Cursor::new(bytes), identity, options);
    let mut documents = Vec::new();
    while let Some(document) = source.next_document()? {
        documents.push(document);
    }
    Ok(documents)
}

/// Decodes one JSON5 document into tq's ordered value model.
///
/// # Errors
///
/// Returns UTF-8, JSON5 syntax, numeric-envelope, or resource-limit failures.
pub fn decode_json5(
    bytes: &[u8],
    identity: impl Into<String>,
    options: DecodeOptions,
) -> Result<Vec<Document>, FormatError> {
    if bytes.len() > options.maximum_source_bytes {
        return Err(FormatError::Resource("source-bytes"));
    }
    let identity = identity.into();
    let text = std::str::from_utf8(bytes).map_err(|error| FormatError::Parse {
        format: InputFormat::Json5,
        message: error.to_string(),
    })?;
    let normalized =
        preprocess(text, options.maximum_token_bytes, options.maximum_depth).map_err(|error| {
            match error {
                PreprocessError::Parse { offset, message } => FormatError::Parse {
                    format: InputFormat::Json5,
                    message: format!(
                        "{message} at {}",
                        json5::Position::from_offset(offset, text)
                    ),
                },
                PreprocessError::Resource(resource) => FormatError::Resource(resource),
            }
        })?;
    let value =
        json5::from_str::<Value>(normalized.text()).map_err(|error| FormatError::Parse {
            format: InputFormat::Json5,
            message: normalized.translate_error(&error, text),
        })?;
    Ok(vec![Document {
        value,
        identity,
        format: InputFormat::Json5,
        index: 0,
        line_number: 1,
    }])
}

#[cfg(test)]
mod tests {
    use super::{DecodeOptions, JsonDocumentSource, decode_json, decode_json5};
    use crate::InputFormat;
    use std::io::Cursor;
    #[test]
    fn json_documents_preserve_order_and_exact_numbers() {
        let documents =
            decode_json(br#"{"z":9007199254740993,"a":1} [2,3]"#, "documents.json").unwrap();

        assert_eq!(documents.len(), 2);
        assert_eq!(
            documents[0].value.to_string(),
            r#"{"z":9007199254740993,"a":1}"#
        );
        assert_eq!(documents[0].identity, "documents.json");
        assert_eq!(documents[0].index, 0);
        assert_eq!(documents[1].value.to_string(), "[2,3]");
        assert_eq!(documents[1].index, 1);
    }

    #[test]
    fn direct_json_source_preserves_nested_number_lexemes_and_limits() {
        let mut source = JsonDocumentSource::new(
            Cursor::new(br#"{"n":1E+3,"nested":[-0.0,9007199254740993]}"#),
            "direct.json",
        );
        let document = source.next_document().unwrap().unwrap();
        assert_eq!(
            serde_json::to_string(&document.value).unwrap(),
            r#"{"n":1E+3,"nested":[-0.0,9007199254740993]}"#
        );
        assert!(source.next_document().unwrap().is_none());

        let oversized = format!("[{}]", "1".repeat(4097));
        let mut source = JsonDocumentSource::new(Cursor::new(oversized), "limit.json");
        assert!(source.next_document().is_err());
    }

    #[test]
    fn json_documents_track_physical_end_lines() {
        let documents = decode_json(b"\n\n1 2\n3\n", "lines.json").unwrap();
        assert_eq!(
            documents
                .iter()
                .map(|document| document.line_number)
                .collect::<Vec<_>>(),
            vec![3, 3, 4]
        );

        let documents = decode_json(b"[\n1\n]\n", "multiline.json").unwrap();
        assert_eq!(documents[0].line_number, 3);
    }

    #[test]
    fn json_document_source_is_send_when_its_reader_is_send() {
        fn assert_send<T: Send>() {}

        assert_send::<JsonDocumentSource<Cursor<&'static [u8]>>>();
    }

    #[test]
    fn json5_document_accepts_standard_syntax_and_preserves_order() {
        let documents = decode_json5(
            br"{/* comment */ z: 0x20000000000001, ratio: 1.5, a: ['value',],}",
            "document.json5",
            DecodeOptions::default(),
        )
        .unwrap();

        assert_eq!(documents.len(), 1);
        assert_eq!(
            documents[0].value.to_string(),
            r#"{"z":9007199254740993,"ratio":1.5,"a":["value"]}"#
        );
        assert_eq!(documents[0].identity, "document.json5");
        assert_eq!(documents[0].format, InputFormat::Json5);
        assert_eq!(documents[0].index, 0);
    }

    #[test]
    fn json5_document_accepts_required_escape_and_number_forms() {
        let documents = decode_json5(
            br"{escaped: '\x41\u0042', continued: 'first\
second', leading: .5, trailing: 5., positive: +6, negative: -7, exponent: 1e2}",
            "grammar.json5",
            DecodeOptions::default(),
        )
        .unwrap();

        assert_eq!(
            documents[0].value.to_string(),
            r#"{"escaped":"AB","continued":"firstsecond","leading":0.5,"trailing":5,"positive":6,"negative":-7,"exponent":100}"#
        );
    }

    #[test]
    fn json5_document_accepts_unicode_identifiers_and_whitespace() {
        let identifier = decode_json5(
            "{café: 1}".as_bytes(),
            "unicode.json5",
            DecodeOptions::default(),
        )
        .unwrap();
        assert_eq!(identifier[0].value.to_string(), r#"{"café":1}"#);

        let whitespace = decode_json5(
            "{\"a\":\u{00a0}1}".as_bytes(),
            "unicode-whitespace.json5",
            DecodeOptions {
                maximum_token_bytes: 1,
                ..DecodeOptions::default()
            },
        )
        .unwrap();
        assert_eq!(whitespace[0].value.to_string(), r#"{"a":1}"#);
    }

    #[test]
    fn json5_document_preserves_literal_triple_quoted_content() {
        let documents = decode_json5(
            br#"{markdown: """first line
second \n line with "quotes""""}"#,
            "markdown.json",
            DecodeOptions::default(),
        )
        .unwrap();

        assert_eq!(
            documents[0].value.to_string(),
            r#"{"markdown":"first line\nsecond \\n line with \"quotes\""}"#
        );
    }

    #[test]
    fn json5_document_enforces_token_and_depth_limits_lexically() {
        let shallow = decode_json5(
            br#"{/* [[[ */ value: "[not depth]"}"#,
            "shallow.json5",
            DecodeOptions {
                maximum_depth: 1,
                ..DecodeOptions::default()
            },
        )
        .unwrap();
        assert_eq!(shallow[0].value.to_string(), r#"{"value":"[not depth]"}"#);

        let exact_string = decode_json5(
            br#"{a: "abc"}"#,
            "exact-token.json5",
            DecodeOptions {
                maximum_token_bytes: 3,
                ..DecodeOptions::default()
            },
        )
        .unwrap();
        assert_eq!(exact_string[0].value.to_string(), r#"{"a":"abc"}"#);

        for input in [
            br"{long: 1}".as_slice(),
            br#"{a: "long"}"#.as_slice(),
            br#"{a: """long"""}"#.as_slice(),
        ] {
            let error = decode_json5(
                input,
                "token.json5",
                DecodeOptions {
                    maximum_token_bytes: 3,
                    ..DecodeOptions::default()
                },
            )
            .unwrap_err();
            assert!(matches!(error, crate::FormatError::Resource("token-bytes")));
        }

        let error = decode_json5(
            b"[[0]]",
            "depth.json5",
            DecodeOptions {
                maximum_depth: 1,
                ..DecodeOptions::default()
            },
        )
        .unwrap_err();
        assert!(matches!(error, crate::FormatError::Resource("depth")));

        let error = decode_json5(
            b"{value: 1}",
            "source.json5",
            DecodeOptions {
                maximum_source_bytes: 4,
                ..DecodeOptions::default()
            },
        )
        .unwrap_err();
        assert!(matches!(
            error,
            crate::FormatError::Resource("source-bytes")
        ));
    }

    #[test]
    fn json5_document_reports_original_locations_and_profile_errors() {
        let quote_run = decode_json5(
            br#"{value: """a""""}"#,
            "quotes.json5",
            DecodeOptions::default(),
        )
        .unwrap();
        assert_eq!(quote_run[0].value.to_string(), r#"{"value":"a\""}"#);

        let unterminated = decode_json5(
            br#"{value: """unfinished}"#,
            "unterminated.json5",
            DecodeOptions::default(),
        )
        .unwrap_err()
        .to_string();
        assert!(unterminated.contains("unterminated triple-quoted string"));
        assert!(unterminated.contains("line 1 column 9"));

        let translated = decode_json5(
            b"{value: \"\"\"first\nsecond\"\"\", broken:}",
            "location.json5",
            DecodeOptions::default(),
        )
        .unwrap_err()
        .to_string();
        assert!(translated.contains("line 2"), "{translated}");

        for input in [
            b"NaN".as_slice(),
            b"Infinity",
            b"-Infinity",
            b"{} {}",
            &[0xff],
        ] {
            assert!(decode_json5(input, "invalid.json5", DecodeOptions::default()).is_err());
        }
    }

    #[test]
    fn json5_document_decodes_esdiag_saved_object_fixture() {
        let fixture = tq_toon::decode_to_value(
            include_bytes!("../../../../tests/fixtures/esdiag-saved-object.toon").as_slice(),
            tq_core::SourceId::new(0),
            tq_toon::DecoderConfig::default(),
        )
        .unwrap()
        .to_json()
        .unwrap();
        let documents = decode_json5(
            fixture["source_text"].as_str().unwrap().as_bytes(),
            "esdiag-saved-object.json",
            DecodeOptions::default(),
        )
        .unwrap();
        let tq_core::Value::Object(root) = &documents[0].value else {
            panic!("saved object root")
        };
        let Some(tq_core::Value::Object(attributes)) = root.get("attributes") else {
            panic!("saved object attributes")
        };
        let markdown = attributes.get("markdown");

        assert_eq!(
            markdown,
            Some(&tq_core::Value::string(
                "### About\n\nElastic Stack Diagnostics simplifies collecting and analyzing deployment health.\nUse the `Diagnostics List` to select a report."
            ))
        );
    }
}
