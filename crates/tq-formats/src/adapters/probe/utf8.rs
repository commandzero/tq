//! Validate bounded prefixes, completing only the last UTF-8 code point.
use crate::FormatError;
use std::io::Read;

fn invalid_probe_utf8(offset: usize) -> FormatError {
    FormatError::Probe {
        summary: format!(
            "TOON: invalid UTF-8 at {offset}; YAML: invalid UTF-8; JSON: invalid UTF-8"
        ),
    }
}

fn valid_utf8_continuation(lead: u8, position: usize, byte: u8) -> bool {
    let (minimum, maximum) = match (lead, position) {
        (0xE0, 1) => (0xA0, 0xBF),
        (0xED, 1) => (0x80, 0x9F),
        (0xF0, 1) => (0x90, 0xBF),
        (0xF4, 1) => (0x80, 0x8F),
        (0xC2..=0xDF | 0xE1..=0xEC | 0xEE..=0xEF | 0xF1..=0xF3, 1)
        | (0xE0..=0xEF, 2)
        | (0xF0..=0xF4, 2..=3) => (0x80, 0xBF),
        _ => return false,
    };
    (minimum..=maximum).contains(&byte)
}

struct Partial {
    start: usize,
    end: usize,
    lead: u8,
}

impl Partial {
    fn check(&self, index: usize, byte: u8) -> Result<(), FormatError> {
        if valid_utf8_continuation(self.lead, index.abs_diff(self.start), byte) {
            Ok(())
        } else {
            Err(invalid_probe_utf8(index))
        }
    }
}

fn partial(prefix: &[u8]) -> Result<Option<Partial>, FormatError> {
    let Err(error) = std::str::from_utf8(prefix) else {
        return Ok(None);
    };
    let start = error.valid_up_to();
    let lead = *prefix.get(start).ok_or_else(|| invalid_probe_utf8(start))?;
    let width = match lead {
        0xC2..=0xDF => 2,
        0xE0..=0xEF => 3,
        0xF0..=0xF4 => 4,
        _ => return Err(invalid_probe_utf8(start)),
    };
    let tail = Partial {
        start,
        end: start.saturating_add(width),
        lead,
    };
    // Report the exact offending continuation byte, even inside the prefix.
    for (index, &byte) in prefix
        .iter()
        .enumerate()
        .take(tail.end)
        .skip(start.saturating_add(1))
    {
        tail.check(index, byte)?;
    }
    Ok(Some(tail))
}

pub(super) fn text(bytes: &[u8], inspected: usize) -> Result<&str, FormatError> {
    let prefix = bytes.split_at(inspected).0;
    let Some(tail) = partial(prefix)? else {
        return std::str::from_utf8(prefix).map_err(|e| invalid_probe_utf8(e.valid_up_to()));
    };
    let complete = bytes
        .get(..tail.end)
        .ok_or_else(|| invalid_probe_utf8(tail.start))?;
    for (index, &byte) in complete.iter().enumerate().skip(inspected) {
        tail.check(index, byte)?;
    }
    std::str::from_utf8(complete).map_err(|e| invalid_probe_utf8(e.valid_up_to()))
}

pub(super) fn read_char(
    reader: &mut impl Read,
    prefix: &mut Vec<u8>,
    maximum: usize,
) -> Result<bool, FormatError> {
    let mut byte = [0];
    if reader.read(&mut byte)? == 0 {
        return Ok(false);
    }
    prefix.push(byte[0]);
    let Some(tail) = partial(prefix)? else {
        return Ok(true);
    };
    while prefix.len() < tail.end {
        if reader.read(&mut byte)? == 0 {
            // Before the cap, an RS still commits even with a truncated payload.
            if prefix.len() < maximum {
                return Ok(false);
            }
            return Err(invalid_probe_utf8(tail.start));
        }
        tail.check(prefix.len(), byte[0])?;
        prefix.push(byte[0]);
    }
    Ok(true)
}
