//! Ordered JSON, JSON5, YAML, and TOON document-source adapters for `tq`.

use std::io;

use thiserror::Error;
use tq_core::{Diagnostic, Value};

#[allow(
    clippy::as_conversions,
    reason = "The compile-time check guarantees lossless widening of input offsets and counts."
)]
const fn count_u64(value: usize) -> u64 {
    const { assert!(usize::BITS <= u64::BITS) }
    value as u64
}

mod adapters;
mod catalog;
mod codec_input;
pub use codec_input::CodecConsumerError;
mod delimited_framing;
mod delimited_input;
mod delimited_output;
mod delimited_profile;

pub use delimited_profile::DelimitedLimits;
mod input;
mod jq_json_reader;
mod json5_input;
mod json_limits;
mod json_recovery;
mod output;
mod output_color;
mod output_json;
mod output_yaml;
mod parallel_json;
mod rs_framing;
mod selected_input;
pub use selected_input::SelectedInputObservation;
mod stream;
mod structural;

pub use adapters::{
    DecodeOptions, JsonDocumentSource, JsonLinesDocumentSource, JsonSequenceDocumentSource,
    ProbeReport, ReplayReader, VecDocumentSource, decode_bytes, decode_json, decode_json_lines,
    decode_json_sequence, decode_json_sequence_with_options, decode_json_with_options,
    decode_json5, decode_toon, decode_toon_sequence, decode_yaml, probe_format, probe_reader,
};
pub use catalog::{
    DocumentFormat, FormatDescriptor, FormatProfile, Framing, NativeFormat, OutputControls,
};
pub use input::{
    CommittedInput, InputDeliveryError, InputRepresentation, NativeInputFailure,
    NativeInputObservation, SelectedInput,
};
pub use output::{
    JsonColorPalette, JsonIndent, NativeOutputSequence, OutputError, OutputOptions, SelectedOutput,
    ToonFraming, write_raw_json_value, write_results,
};
pub use parallel_json::{
    ParallelJsonObservations, ParallelJsonOptions, stream_json_selected_records_parallel,
};
pub use stream::{
    EventProjector, SelectedRootSink, SelectedStreamObservations, SelectionFallback,
    SelectionReplacement, StreamOptions, StreamRecord, StreamSelection, stream_json,
    stream_json_records, stream_json_selected_records, stream_json_selected_records_with_control,
    stream_json_selected_roots_with_control, stream_json_with_document_count, stream_toon,
    stream_toon_records, stream_toon_selected_records, stream_toon_selected_records_with_control,
};
pub use structural::{
    JsonEventOptions, decode_json_event_stream, decode_json_events,
    decode_json_events_with_options, decode_json_events_with_options_control,
    json_decoder_capabilities,
};
pub use tq_core::presentation::{ColorPalette, ColorRole};

/// Supported structured input syntax.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum InputFormat {
    /// Header-shaped comma-separated rows.
    Csv,
    /// Header-shaped tab-separated rows.
    Tsv,
    /// Bounded TOON, JSON-container, then YAML syntax probing.
    Auto,
    /// TOON document.
    Toon,
    /// YAML document stream.
    Yaml,
    /// JSON text.
    Json,
    /// One JSON5 document, including kibana-sync multiline strings.
    Json5,
    /// One JSON value per physical line.
    JsonLines,
    /// Record Separator framed TOON sequence.
    ToonSequence,
    /// Record Separator framed JSON recovery segments.
    JsonSequence,
}

/// Structured output syntax.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum OutputFormat {
    /// Header-shaped comma-separated rows.
    Csv,
    /// Header-shaped tab-separated rows.
    Tsv,
    /// RS-prefixed, LF-terminated JSON documents.
    JsonSequence,
    /// Canonical TOON or TOON Text Sequence.
    Toon,
    /// Compact or pretty JSON result text.
    Json,
    /// Compact LF-terminated JSON values.
    JsonLines,
    /// One YAML document per result.
    Yaml,
}

/// One decoded document and its source identity.
#[derive(Clone, Debug)]
pub struct Document {
    /// Ordered runtime value.
    pub value: Value,
    /// User-visible source name.
    pub identity: String,
    /// Committed parser.
    pub format: InputFormat,
    /// Zero-based document index for multi-document sources.
    pub index: u64,
    /// Physical source line, or the selected jq line counter for JSON input.
    pub line_number: u64,
}

/// Pull-based source that never requires all documents to be retained.
pub trait DocumentSource {
    /// Returns the next document or end of source.
    ///
    /// # Errors
    ///
    /// Returns a stable input or resource diagnostic.
    fn next_document(&mut self) -> Result<Option<Document>, FormatError>;
}

/// Structured-adapter failure.
#[derive(Debug, Error)]
pub enum FormatError {
    /// Underlying byte I/O.
    #[error("input I/O failed: {0}")]
    Io(#[from] io::Error),
    /// Stable source-spanned format diagnostic.
    #[error(transparent)]
    Diagnostic(#[from] Box<Diagnostic>),
    /// One selected parser rejected its input.
    #[error("{format:?} input rejected: {message}")]
    Parse {
        /// Parser that rejected the input.
        format: InputFormat,
        /// Bounded parser context.
        message: String,
    },
    /// Automatic probing exhausted all candidates.
    #[error("input rejected by TOON, YAML, and JSON: {summary}")]
    Probe {
        /// Bounded combined rejection context in probe order.
        summary: String,
    },
    /// YAML contains a value outside tq's JSON-shaped profile.
    #[error("unsupported YAML value: {0}")]
    UnsupportedYaml(String),
    /// A source exceeds its configured byte limit.
    #[error("input resource limit exceeded: {0}")]
    Resource(&'static str),
    /// One physical input line exceeds a configured resource limit.
    #[error("input resource limit exceeded for '{identity}' at line {line}: {resource}")]
    ResourceLine {
        /// User-visible source name.
        identity: String,
        /// One-based physical line number.
        line: u64,
        /// Stable resource name.
        resource: &'static str,
    },
}
