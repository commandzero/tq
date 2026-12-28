//! Ordered, loss-aware format adapters and independent per-source probing.

use crate::{Document, FormatError, InputFormat};
use std::collections::VecDeque;
use tq_core::Value;
use tq_toon::DecoderConfig;

mod json;
mod json_lines;
mod probe;
mod sequence;
mod toon;
mod yaml;

pub use json::{JsonDocumentSource, decode_json, decode_json_with_options, decode_json5};
pub use json_lines::{JsonLinesDocumentSource, decode_json_lines};
pub use probe::{ProbeReport, ReplayReader, probe_format, probe_reader};
pub use sequence::{
    JsonSequenceDocumentSource, decode_json_sequence, decode_json_sequence_with_options,
};
pub use toon::{decode_toon, decode_toon_sequence};
pub(crate) use toon::{decode_toon_segment, require_strict_toon_events, toon_input_error};
pub use yaml::decode_yaml;

const DEFAULT_MAXIMUM_FRAME_BYTES: usize = 2 * 1024 * 1024 * 1024;

/// Structured decode controls shared by CLI sources.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct DecodeOptions {
    /// Explicit parser or best-effort detection.
    pub format: InputFormat,
    /// Maximum bytes accepted for a document-at-a-time source.
    pub maximum_source_bytes: usize,
    /// Maximum payload bytes in one RS recovery segment.
    pub maximum_frame_bytes: usize,
    /// Maximum structured nesting depth.
    pub maximum_depth: usize,
    /// Maximum bytes in a string, key, or numeric token.
    pub maximum_token_bytes: usize,
    /// Maximum bytes in one physical JSON Lines record or delimited logical row.
    pub maximum_line_bytes: usize,
    /// Maximum delimited fields or active TOON sibling names and schema nodes.
    pub maximum_fields: usize,
    /// TOON decoder controls.
    pub toon: DecoderConfig,
}

impl Default for DecodeOptions {
    fn default() -> Self {
        Self {
            format: InputFormat::Auto,
            maximum_source_bytes: 2 * 1024 * 1024 * 1024,
            maximum_frame_bytes: DEFAULT_MAXIMUM_FRAME_BYTES,
            maximum_depth: 256,
            maximum_token_bytes: 8 * 1024 * 1024,
            maximum_line_bytes: 16 * 1024 * 1024,
            maximum_fields: 65_536,
            toon: DecoderConfig::default(),
        }
    }
}

impl DecodeOptions {
    pub(crate) fn bounded_toon_config(self) -> DecoderConfig {
        DecoderConfig {
            maximum_depth: self.toon.maximum_depth.min(self.maximum_depth),
            maximum_token_bytes: self.toon.maximum_token_bytes.min(self.maximum_token_bytes),
            maximum_line_bytes: self.toon.maximum_line_bytes.min(self.maximum_line_bytes),
            maximum_fields: self.toon.maximum_fields.min(self.maximum_fields),
            ..self.toon
        }
    }
}

/// In-memory pull source used by document-at-a-time adapters.
#[derive(Debug, Default)]
pub struct VecDocumentSource {
    documents: VecDeque<Document>,
}

impl VecDocumentSource {
    /// Wraps documents in pull order.
    #[must_use]
    pub fn new(documents: Vec<Document>) -> Self {
        Self {
            documents: documents.into(),
        }
    }
}

impl crate::DocumentSource for VecDocumentSource {
    fn next_document(&mut self) -> Result<Option<Document>, FormatError> {
        Ok(self.documents.pop_front())
    }
}

/// Decodes one byte source using an override or bounded syntax detection.
///
/// Each call probes independently using a bounded prefix. Once probing commits,
/// later syntax failures belong to the selected format and do not restart
/// detection.
///
/// # Errors
///
/// Returns a selected-parser error, combined probe error, or resource failure.
pub fn decode_bytes(
    bytes: &[u8],
    identity: impl Into<String>,
    options: DecodeOptions,
) -> Result<Vec<Document>, FormatError> {
    if bytes.len() > options.maximum_source_bytes {
        return Err(FormatError::Resource("source-bytes"));
    }
    let identity = identity.into();
    let toon = options.bounded_toon_config();
    let format = match options.format {
        InputFormat::Auto => probe_format(bytes, options.toon.maximum_lookahead_bytes)?.selected,
        explicit => explicit,
    };
    match format {
        InputFormat::Toon => decode_toon(bytes, identity, toon),
        InputFormat::Yaml => decode_yaml(bytes, identity),
        InputFormat::Json => decode_json_with_options(bytes, identity, options),
        InputFormat::Json5 => decode_json5(bytes, identity, options),
        InputFormat::JsonLines => decode_json_lines(bytes, identity, options),
        InputFormat::ToonSequence => toon::decode_toon_sequence_with_frame_limit(
            bytes,
            identity,
            toon,
            options.maximum_frame_bytes,
        ),
        InputFormat::JsonSequence | InputFormat::Csv | InputFormat::Tsv | InputFormat::Auto => {
            decode_native(bytes, identity, DecodeOptions { format, ..options })
        }
    }
}

fn decode_native(
    bytes: &[u8],
    identity: String,
    options: DecodeOptions,
) -> Result<Vec<Document>, FormatError> {
    let mut input = crate::NativeFormat::from_input(options.format)
        .ok_or_else(|| FormatError::Parse {
            format: options.format,
            message: "native input selection is unavailable".to_owned(),
        })?
        .select_input(options, crate::InputRepresentation::Documents)?
        .open(bytes, identity);
    let mut documents = Vec::new();
    while let Some(observation) = input.next_observation()? {
        match observation {
            crate::NativeInputObservation::Document(document) => documents.push(document),
            crate::NativeInputObservation::Failure(failure) => {
                return Err(FormatError::Parse {
                    format: options.format,
                    message: failure.message,
                });
            }
            crate::NativeInputObservation::Event(_) => {
                #[allow(
                    clippy::unreachable,
                    reason = "The document representation selects a source that cannot emit structural events."
                )]
                {
                    unreachable!("Document representation")
                }
            }
        }
    }
    Ok(documents)
}

impl DecodeOptions {
    fn check_token(&self, len: usize) -> Result<(), &'static str> {
        if len > self.maximum_token_bytes {
            Err("token-bytes")
        } else {
            Ok(())
        }
    }

    fn nested_depth(&self, depth: usize) -> Result<usize, &'static str> {
        let next = depth.saturating_add(1);
        if next > self.maximum_depth {
            Err("depth")
        } else {
            Ok(next)
        }
    }
}

pub(crate) fn validate_document_value(
    value: &Value,
    depth: usize,
    options: DecodeOptions,
) -> Result<(), &'static str> {
    match value {
        Value::Null | Value::Bool(_) => Ok(()),
        Value::Number(n) => options.check_token(n.to_string().len()),
        Value::String(text) => options.check_token(text.len()),
        Value::Array(items) => {
            let next = options.nested_depth(depth)?;
            items
                .iter()
                .try_for_each(|item| validate_document_value(item, next, options))
        }
        Value::Object(entries) => {
            let next = options.nested_depth(depth)?;
            entries.iter().try_for_each(|(key, item)| {
                options.check_token(key.len())?;
                validate_document_value(item, next, options)
            })
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{DecodeOptions, decode_bytes, decode_toon_sequence, decode_yaml};
    use crate::{FormatError, InputFormat};
    use std::io::{self, BufRead, Read};
    use tq_toon::DecoderConfig;
    pub(super) struct BoundedReader<'a> {
        bytes: &'a [u8],
        pub(super) offset: usize,
        reads: usize,
        maximum_reads: usize,
    }

    impl<'a> BoundedReader<'a> {
        pub(super) fn new(bytes: &'a [u8], maximum_reads: usize) -> Self {
            Self {
                bytes,
                offset: 0,
                reads: 0,
                maximum_reads,
            }
        }
    }

    impl Read for BoundedReader<'_> {
        fn read(&mut self, output: &mut [u8]) -> io::Result<usize> {
            if self.reads >= self.maximum_reads {
                return Err(io::Error::other("bounded test reader was read past limit"));
            }
            self.reads = self.reads.saturating_add(1);
            if self.offset == self.bytes.len() {
                return Ok(0);
            }
            output[0] = self.bytes[self.offset];
            #[allow(
                clippy::arithmetic_side_effects,
                reason = "This fixture reader advances by one only when an input byte is present."
            )]
            {
                self.offset += 1;
            }
            Ok(1)
        }
    }

    impl BufRead for BoundedReader<'_> {
        fn fill_buf(&mut self) -> io::Result<&[u8]> {
            if self.reads >= self.maximum_reads {
                return Err(io::Error::other("bounded test reader was read past limit"));
            }
            Ok(self
                .bytes
                .get(self.offset..self.offset.saturating_add(1))
                .unwrap_or(&[]))
        }

        fn consume(&mut self, amount: usize) {
            self.offset = self.offset.saturating_add(amount).min(self.bytes.len());
        }
    }

    #[test]
    fn equivalent_formats_share_one_ordered_value_model() {
        let toon = decode_bytes(b"z: 1\na[2]: true,x", "t", DecodeOptions::default()).unwrap();
        let yaml = decode_yaml(b"z: 1\na: [true, x]", "y").unwrap();
        let json = decode_bytes(
            br#"{"z":1,"a":[true,"x"]}"#,
            "j",
            DecodeOptions {
                format: InputFormat::Json,
                ..DecodeOptions::default()
            },
        )
        .unwrap();
        assert_eq!(toon[0].value, yaml[0].value);
        assert_eq!(yaml[0].value, json[0].value);
        assert_eq!(toon[0].format, InputFormat::Toon);
    }

    #[test]
    fn yaml_is_multi_document_and_rejects_profile_violations() {
        let documents = decode_yaml(b"---\na: 1\n---\na: 2\n", "stream").unwrap();
        assert_eq!(documents.len(), 2);
        for (input, reason) in [
            ("true: value", "bad-key"),
            ("a: 1\na: 2", "duplicate"),
            ("a: .nan", "non-finite"),
            ("a: !custom value", "tag"),
        ] {
            assert!(decode_yaml(input.as_bytes(), reason).is_err(), "{reason}");
        }
    }

    #[test]
    fn yaml_never_silently_rounds_large_json_subset_integers() {
        let exact = b"1111111111111111111111111111111111111111";
        let documents = decode_yaml(exact, "exact-json-subset").unwrap();
        assert_eq!(
            documents[0].value.to_string(),
            String::from_utf8_lossy(exact)
        );

        let block = b"value: 1111111111111111111111111111111111111111";
        assert!(decode_yaml(block, "inexact-block-scalar").is_err());

        let over_limit = "1".repeat(4097);
        assert!(decode_yaml(over_limit.as_bytes(), "over-limit-json-subset").is_err());

        let quoted_digits = format!("\"{over_limit}\"");
        let documents = decode_yaml(quoted_digits.as_bytes(), "quoted-digits").unwrap();
        assert_eq!(documents[0].value, tq_core::Value::string(over_limit));
    }

    #[test]
    fn toon_sequence_byte_decode_enforces_configured_frame_limit() {
        let result = decode_bytes(
            b"\x1ea: 1\n",
            "sequence",
            DecodeOptions {
                format: InputFormat::ToonSequence,
                maximum_frame_bytes: 4,
                ..DecodeOptions::default()
            },
        );
        assert!(matches!(result, Err(FormatError::Resource("frame-bytes"))));
    }

    #[test]
    fn toon_sequence_byte_decode_frame_limit_is_per_segment_and_includes_lf() {
        let options = DecodeOptions {
            format: InputFormat::ToonSequence,
            maximum_frame_bytes: 5,
            ..DecodeOptions::default()
        };
        let documents = decode_bytes(b"\x1ea: 1\n\x1eb: 2\n", "sequence", options).unwrap();
        assert_eq!(documents.len(), 2);
        assert_eq!(documents[0].value.to_string(), r#"{"a":1}"#);
        assert_eq!(documents[1].value.to_string(), r#"{"b":2}"#);
        assert_eq!(documents[1].index, 1);
        assert!(matches!(
            decode_bytes(b"\x1ea: 1\n\x1eb: 22\n", "sequence", options),
            Err(FormatError::Resource("frame-bytes"))
        ));
        assert!(matches!(
            decode_bytes(
                b"\x1e1\n",
                "sequence",
                DecodeOptions {
                    maximum_frame_bytes: 0,
                    ..options
                },
            ),
            Err(FormatError::Resource("frame-bytes"))
        ));
    }

    #[test]
    fn sequence_framing_is_strict_and_ordered() {
        let documents = decode_toon_sequence(
            b"\x1ea: 1\n\x1eb: 2\n",
            "sequence",
            DecoderConfig::default(),
        )
        .unwrap();
        assert_eq!(documents.len(), 2);
        assert_eq!(documents[1].index, 1);
        assert!(decode_toon_sequence(b"a: 1\n", "bad", DecoderConfig::default()).is_err());
        assert!(decode_toon_sequence(b"\x1ea: 1", "bad", DecoderConfig::default()).is_err());
    }

    #[test]
    fn bounded_probe_is_observable_and_late_failures_do_not_fail_down() {
        let json = super::probe_format(br#"{"a":1}"#, 4).unwrap();
        assert_eq!(json.selected, InputFormat::Json);
        assert_eq!(json.lookahead_bytes, 4);
        assert_eq!(json.rejections[0].0, InputFormat::Toon);

        let error = decode_bytes(br#"{"a":"#, "late", DecodeOptions::default()).unwrap_err();
        assert!(matches!(
            error,
            crate::FormatError::Parse {
                format: InputFormat::Json,
                ..
            }
        ));
        assert!(super::probe_format(&[0xff], 64).is_err());

        let source = "😀: value\nrest: intact".as_bytes();
        let (report, mut replay) = super::probe_reader(source, 2).unwrap();
        assert!(report.lookahead_bytes <= 2);
        let mut recovered = Vec::new();
        replay.read_to_end(&mut recovered).unwrap();
        assert_eq!(recovered, source);
    }

    #[test]
    fn committed_native_failures_keep_the_selected_format() {
        for (format, bytes) in [
            (InputFormat::JsonSequence, b"\x1ebad\x1e2\n".as_slice()),
            (InputFormat::Csv, b"a,a\n1,2\n".as_slice()),
            (InputFormat::Tsv, b"a\ta\n1\t2\n".as_slice()),
        ] {
            let error = decode_bytes(
                bytes,
                "selected",
                DecodeOptions {
                    format,
                    ..DecodeOptions::default()
                },
            )
            .unwrap_err();
            assert!(
                matches!(error, crate::FormatError::Parse { format: actual, .. } if actual == format),
                "{format:?}: {error}"
            );
        }
    }
}
