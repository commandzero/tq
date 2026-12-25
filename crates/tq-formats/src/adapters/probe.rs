//! Bounded parser selection and replay for byte slices and streams.
use crate::{FormatError, InputFormat};
use std::io::{self, Cursor, Read};
use tq_core::{JsonInput, JsonInputOptions, Number};

#[cfg(test)]
mod tests;
mod utf8;

/// Observable bounded auto-detection decision.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ProbeReport {
    /// Parser selected at the commitment point.
    pub selected: InputFormat,
    /// Prefix bytes inspected, bounded by the configured lookahead.
    pub lookahead_bytes: usize,
    /// Byte offset after which faildown is no longer permitted.
    pub commitment_bytes: usize,
    /// Earlier candidate rejections in probe order.
    pub rejections: Vec<(InputFormat, String)>,
}

/// Reader that replays the bounded detection prefix before continuing with the
/// untouched source.
#[derive(Debug)]
pub struct ReplayReader<R> {
    prefix: Cursor<Vec<u8>>,
    reader: R,
}

impl<R: Read> Read for ReplayReader<R> {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        let replayed = self.prefix.read(buffer)?;
        if replayed == 0 {
            self.reader.read(buffer)
        } else {
            Ok(replayed)
        }
    }
}

const JSON_WHITESPACE: [char; 4] = [' ', '\t', '\r', '\n'];

/// Selects a parser from a bounded prefix and records the commitment point.
///
/// # Errors
///
/// Returns combined bounded context when no candidate can safely inspect the
/// prefix, such as invalid UTF-8 shared by every structured parser.
pub fn probe_format(
    bytes: &[u8],
    maximum_lookahead_bytes: usize,
) -> Result<ProbeReport, FormatError> {
    let inspected = bytes.len().min(maximum_lookahead_bytes);
    // A leading RS commits at the byte boundary; payload errors belong to
    // the sequence parser, not UTF-8 validation of the probe suffix.
    if let Some(position) = bytes
        .split_at(inspected)
        .0
        .iter()
        .position(|&byte| !matches!(byte, b' ' | b'\t' | b'\r' | b'\n'))
        && bytes.get(position) == Some(&0x1e)
    {
        return Ok(ProbeReport {
            selected: InputFormat::JsonSequence,
            lookahead_bytes: inspected,
            commitment_bytes: position.saturating_add(1),
            rejections: Vec::new(),
        });
    }
    let text = utf8::text(bytes, inspected)?;
    Content::new(text).report(text, inspected, maximum_lookahead_bytes)
}

struct Content<'a> {
    meaningful: &'a str,
    toon_preamble: bool,
}

impl<'a> Content<'a> {
    fn new(text: &'a str) -> Self {
        let mut meaningful = text.strip_prefix('\u{feff}').unwrap_or(text);
        let mut toon_preamble = meaningful.len() != text.len();
        for line in meaningful.split_inclusive('\n') {
            if line.trim_start_matches(' ').starts_with('#') {
                toon_preamble = true;
            } else if !line.trim().is_empty() {
                break;
            }
            meaningful = meaningful.split_at(line.len()).1;
        }
        Self {
            meaningful,
            toon_preamble,
        }
    }

    fn report(
        &self,
        text: &str,
        inspected: usize,
        maximum: usize,
    ) -> Result<ProbeReport, FormatError> {
        let trimmed = self.meaningful.trim_start_matches(JSON_WHITESPACE);
        let (selected, rejection) = self.select(trimmed, text, maximum)?;
        let start = text.len().saturating_sub(self.meaningful.len());
        let commitment = if trimmed.is_empty() {
            0
        } else {
            start.saturating_add(self.meaningful.find('\n').unwrap_or(self.meaningful.len()))
        };
        Ok(ProbeReport {
            selected,
            lookahead_bytes: inspected,
            commitment_bytes: commitment.min(inspected),
            rejections: rejection
                .map(|reason| (InputFormat::Toon, reason.to_owned()))
                .into_iter()
                .collect(),
        })
    }

    fn select(
        &self,
        trimmed: &str,
        text: &str,
        maximum: usize,
    ) -> Result<(InputFormat, Option<&'static str>), FormatError> {
        use InputFormat::{Toon, Yaml};
        if trimmed.starts_with("---") || trimmed.starts_with('%') {
            return Ok((Yaml, Some("YAML document or directive marker")));
        }
        if trimmed.starts_with("- ") {
            return Ok((Yaml, Some("YAML root-sequence marker")));
        }
        if self.toon_preamble {
            return Ok((Toon, None));
        }
        json_or_toon(trimmed, text, maximum)
    }

    fn can_commit(&self, text: &str, maximum: usize) -> bool {
        let trimmed = self.meaningful.trim_start();
        if trimmed.is_empty() {
            return false;
        }
        // Single scalars need LF or EOF. Avoid validating every growing token.
        let line_terminated = self.meaningful.contains('\n');
        if !line_terminated && !has_structural_prefix(trimmed) {
            return false;
        }
        let candidate = self.meaningful.trim_start_matches(JSON_WHITESPACE);
        let Ok((selected, _)) = self.select(candidate, text, maximum) else {
            return false;
        };
        // Counted arrays share their opener with JSON. Wait for the full header.
        let first = self.meaningful.lines().next().unwrap_or("");
        line_terminated
            || (selected != InputFormat::Toon && matches!(array_header(first), Header::Other))
    }
}

fn json_or_toon(
    trimmed: &str,
    text: &str,
    maximum: usize,
) -> Result<(InputFormat, Option<&'static str>), FormatError> {
    use InputFormat::{Json, Toon};
    if trimmed.starts_with('{') {
        return Ok((Json, Some("JSON object opener is not canonical TOON")));
    }
    if trimmed.starts_with('[') {
        return array_format(trimmed.lines().next().unwrap_or(""));
    }
    if prefixed_json_scalar(text, maximum) || json_scalar_stream_is_complete(trimmed) {
        return Ok((Json, Some("JSON scalar stream is not canonical TOON")));
    }
    Ok((Toon, None))
}

enum Header {
    Counted,
    Ambiguous,
    SingleNumber,
    Other,
}

fn array_header(line: &str) -> Header {
    let Some(rest) = line.trim_start().strip_prefix('[') else {
        return Header::Other;
    };
    if rest.is_empty() {
        return Header::Ambiguous;
    }
    let suffix = rest.trim_start_matches(|c: char| c.is_ascii_digit());
    if suffix.len() == rest.len() {
        return Header::Other;
    }
    header_suffix(suffix)
}

fn header_suffix(suffix: &str) -> Header {
    let (separators, after) = suffix
        .split_once(']')
        .map_or((suffix, None), |(s, after)| (s, Some(after)));
    if !separators
        .bytes()
        .all(|byte| matches!(byte, b':' | b',' | b'|' | b'\t'))
    {
        return Header::Other;
    }
    match after {
        None if separators.is_empty() || separators.contains(',') => Header::Ambiguous,
        Some("") if !separators.contains(':') => Header::SingleNumber,
        None | Some("") => Header::Counted,
        Some(rest) if rest.starts_with([':', '{']) => Header::Counted,
        _ => Header::Other,
    }
}

fn array_format(line: &str) -> Result<(InputFormat, Option<&'static str>), FormatError> {
    match array_header(line) {
        Header::Counted => Ok((InputFormat::Toon, None)),
        Header::Ambiguous => Err(FormatError::Probe {
            summary: "TOON/JSON root array prefix exhausted the configured lookahead".to_owned(),
        }),
        Header::SingleNumber | Header::Other => Ok((
            InputFormat::Json,
            Some("JSON array opener is not a TOON counted-array header"),
        )),
    }
}
fn has_structural_prefix(input: &str) -> bool {
    input.starts_with(['{', '[', '%']) || input.starts_with("---") || input.starts_with("- ")
}

fn prefixed_json_scalar(text: &str, maximum_lookahead_bytes: usize) -> bool {
    // At the lookahead limit a token like "\rnull" may still be part of a TOON key.
    if text.len() >= maximum_lookahead_bytes || !text.starts_with(JSON_WHITESPACE) {
        return false;
    }
    // Check the original prefix, including blank lines. The jq reader also accepts
    // extensions such as NaN that can be TOON strings.
    let token = text.trim_matches(JSON_WHITESPACE);
    matches!(token, "null" | "true" | "false") || Number::validate_literal(token).is_ok()
}

fn json_scalar_stream_is_complete(input: &str) -> bool {
    let first = input.as_bytes().first().copied();
    if !matches!(
        first,
        Some(
            b'"' | b'+' | b'-' | b'.' | b'0'
                ..=b'9' | b'I' | b'N' | b'S' | b'f' | b'i' | b'n' | b's' | b't',
        )
    ) {
        return false;
    }
    let mut reader = JsonInput::new(Cursor::new(input.as_bytes()), JsonInputOptions::default());
    let mut checkpoint = || Ok(());
    let mut count = 0_u8;
    loop {
        match reader.next_value(&mut checkpoint) {
            Ok(Some(_)) => count = count.saturating_add(1),
            Ok(None) => break,
            Err(_) => return false,
        }
    }
    count >= 2 || (count == 1 && (first == Some(b'"') || input.as_bytes().last() == Some(&b'\n')))
}

/// Reads bounded lookahead and preserves the inspected bytes for replay.
///
/// The configured lookahead is exact for ASCII. Only continuation bytes needed
/// to validate one UTF-8 scalar that starts inside the prefix may be read past
/// that boundary; they remain in the replay stream and do not extend reported
/// offsets.
///
/// # Errors
///
/// Returns lookahead I/O or the same combined rejection as [`probe_format`].
pub fn probe_reader<R: Read>(
    mut reader: R,
    maximum_lookahead_bytes: usize,
) -> Result<(ProbeReport, ReplayReader<R>), FormatError> {
    let mut prefix = Vec::with_capacity(maximum_lookahead_bytes);

    while prefix.len() < maximum_lookahead_bytes
        && utf8::read_char(&mut reader, &mut prefix, maximum_lookahead_bytes)?
    {
        if probe_commit_boundary(&prefix, maximum_lookahead_bytes) {
            break;
        }
    }
    let report = probe_format(&prefix, maximum_lookahead_bytes)?;
    Ok((
        report,
        ReplayReader {
            prefix: Cursor::new(prefix),
            reader,
        },
    ))
}

fn probe_commit_boundary(bytes: &[u8], maximum: usize) -> bool {
    std::str::from_utf8(bytes).is_ok_and(|text| Content::new(text).can_commit(text, maximum))
}
