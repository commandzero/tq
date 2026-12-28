//! TOON decoder configuration, failures and strict sequence framing.
use crate::{Document, FormatError, InputFormat};
use std::io::{self, Cursor};
use tq_core::SourceId;
use tq_toon::{DecoderConfig, decode_to_value};
pub(crate) fn require_strict_toon_events(config: DecoderConfig) -> Result<(), FormatError> {
    if config.strict {
        Ok(())
    } else {
        Err(FormatError::Parse {
            format: InputFormat::Toon,
            message: "non-strict TOON requires document decoding for last-write-wins values"
                .to_owned(),
        })
    }
}

/// Preserves TOON decoder failure classifications.
pub(crate) fn toon_input_error(error: tq_toon::DecodeError) -> FormatError {
    match error {
        tq_toon::DecodeError::Resource { resource } => {
            FormatError::Resource(match resource.as_ref() {
                "depth" => "depth",
                "token-bytes" => "token-bytes",
                "line-bytes" => "line-bytes",
                "lookahead-bytes" => "lookahead-bytes",
                "fields" => "fields",
                "name-bytes" => "name-bytes",
                _ => "toon-decoder",
            })
        }
        tq_toon::DecodeError::Io { message } => {
            FormatError::Io(io::Error::other(message.to_string()))
        }
        error @ tq_toon::DecodeError::Syntax { .. } => FormatError::Parse {
            format: InputFormat::Toon,
            message: error.to_string(),
        },
    }
}

/// Decodes one strict TOON document.
///
/// # Errors
///
/// Returns the source-positioned TOON failure.
pub fn decode_toon(
    bytes: &[u8],
    identity: impl Into<String>,
    config: DecoderConfig,
) -> Result<Vec<Document>, FormatError> {
    let value = decode_to_value(Cursor::new(bytes), SourceId::new(0), config).map_err(|error| {
        FormatError::Parse {
            format: InputFormat::Toon,
            message: error.to_string(),
        }
    })?;
    Ok(vec![Document {
        value,
        identity: identity.into(),
        format: InputFormat::Toon,
        index: 0,
        line_number: 1,
    }])
}

/// Decodes an RS-prefix/LF-suffix TOON Text Sequence into ordered documents.
///
/// # Errors
///
/// Returns framing or per-record TOON failures.
pub fn decode_toon_sequence(
    bytes: &[u8],
    identity: impl Into<String>,
    config: DecoderConfig,
) -> Result<Vec<Document>, FormatError> {
    decode_toon_sequence_with_frame_limit(bytes, identity, config, bytes.len())
}

pub(super) fn decode_toon_sequence_with_frame_limit(
    bytes: &[u8],
    identity: impl Into<String>,
    config: DecoderConfig,
    maximum_frame_bytes: usize,
) -> Result<Vec<Document>, FormatError> {
    let identity = identity.into();
    let mut documents = Vec::new();
    let mut frames = crate::rs_framing::RsFramer::new(bytes, maximum_frame_bytes);
    while let Some((index, record)) = frames.next_segment()? {
        documents.push(decode_toon_segment(&record, &identity, config, index)?);
    }
    Ok(documents)
}

pub(crate) fn decode_toon_segment(
    bytes: &[u8],
    identity: &str,
    config: DecoderConfig,
    index: u64,
) -> Result<Document, FormatError> {
    let record = bytes
        .strip_suffix(b"\n")
        .ok_or_else(|| FormatError::Parse {
            format: InputFormat::ToonSequence,
            message: format!("record {index} is missing LF suffix"),
        })?;
    let mut document = decode_toon(record, identity, config)?
        .pop()
        .ok_or_else(|| FormatError::Parse {
            format: InputFormat::ToonSequence,
            message: format!("record {index} produced no document"),
        })?;
    document.format = InputFormat::ToonSequence;
    document.index = index;
    Ok(document)
}
