//! jq-compatible positions for syntax errors and truncated numeric roots.
use super::{record::Record, scan::Invalid};

fn line_break(byte: u8) -> bool {
    matches!(byte, b'\n' | b'\r' | b'\x0b' | b'\x0c')
}

impl Record {
    fn position(&self, end: usize) -> (u64, u64) {
        let mut line = self.line;
        let mut column = self.column;
        for byte in self.bytes.split_at(end).0 {
            if line_break(*byte) {
                line = line.saturating_add(1);
                column = 1;
            } else {
                column = column.saturating_add(1);
            }
        }
        (line, column)
    }

    fn invalid_position(&self, offset: usize) -> (u64, u64) {
        let remaining = self.bytes.split_at(offset).1;
        let newline = if matches!(remaining.first(), Some(b'\x0b' | b'\x0c')) {
            Some(0)
        } else {
            remaining
                .iter()
                .position(|byte| matches!(byte, b'\n' | b'\r'))
        };
        if let Some(relative) = newline {
            let (line, _) = self.position(offset.saturating_add(relative).saturating_add(1));
            (line, 0)
        } else {
            self.position(offset)
        }
    }

    pub(super) fn scan_position(&self, offset: usize, boundary: bool) -> Option<(u64, u64)> {
        let known = boundary
            || self
                .bytes
                .split_at(offset)
                .1
                .iter()
                .copied()
                .any(line_break);
        known.then(|| self.invalid_position(offset))
    }

    pub(super) fn truncated_number(&self, end: usize, eof: bool) -> String {
        let (line, mut column) = self.position(end);
        // RS counts as an extra column on a single-line numeric record.
        if !eof
            && !self
                .bytes
                .split_at(end)
                .0
                .iter()
                .any(|b| matches!(b, b'\n' | b'\r'))
        {
            column = column.saturating_add(1);
        }
        let suffix = eof_suffix(eof);
        format!(
            "Potentially truncated top-level numeric value{suffix} at line {line}, column {column}"
        )
    }

    pub(super) fn structured_error(&self, start: usize, end: usize, error: &str) -> String {
        let detail = error.rsplit_once(": ").map_or(error, |(_, detail)| detail);
        let (line, column) = self.position(end);
        let value = self.bytes.split_at(end).0.split_at(start).1;
        let label = structured_label(detail, value);
        format!("{label} at line {line}, column {column} (need RS to resync)")
    }
}

fn structured_label(detail: &str, value: &[u8]) -> &'static str {
    if detail.starts_with("expected ':' after object key") {
        return "Expected separator between values";
    }
    if detail.starts_with("expected JSON value") || detail.starts_with("expected object key") {
        return match value {
            [.., b',', b']'] => "Expected another array element",
            [.., b',', b'}'] => "Expected another key-value pair",
            [.., b':', b'}'] => "Unmatched '}'",
            _ => "Invalid numeric literal",
        };
    }
    "Invalid JSON value"
}

fn eof_suffix(eof: bool) -> &'static str {
    if eof { " at EOF" } else { "" }
}

pub(super) fn scan_error(
    kind: Invalid,
    position: Option<(u64, u64)>,
    eof: bool,
    physical_line: u64,
    record_index: u64,
) -> String {
    let label = match kind {
        Invalid::Generic => {
            return format!(
                "record {}: Invalid JSON value",
                record_index.saturating_sub(1)
            );
        }
        Invalid::Literal => "Invalid literal",
        Invalid::Numeric => "Invalid numeric literal",
    };
    let (line, column) = position.unwrap_or((physical_line, 0));
    let suffix = eof_suffix(eof);
    format!("{label}{suffix} at line {line}, column {column} (need RS to resync)")
}
