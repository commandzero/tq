//! Retained bytes and source coordinates for one RS segment.
use super::scan::{Scan, Scanner};
use crate::count_u64;
use tq_core::JsonInputOptions;

#[derive(Default)]
pub(super) struct Record {
    pub(super) bytes: Vec<u8>,
    pub(super) line: u64,
    pub(super) column: u64,
    newlines: Vec<usize>,
    scanner: Scanner,
}

impl Record {
    pub(super) fn reset(&mut self, line: u64) {
        self.bytes.clear();
        self.newlines.clear();
        self.scanner = Scanner::default();
        self.line = line;
        self.column = 1;
    }

    pub(super) fn push(&mut self, byte: u8) {
        self.bytes.push(byte);
        if byte == b'\n' {
            self.newlines.push(self.bytes.len());
        }
    }

    pub(super) fn scan(&mut self, boundary: bool, options: JsonInputOptions) -> Scan {
        let result = self.scanner.resume(&self.bytes, boundary, options);
        if matches!(result, Scan::NeedMore) && self.scanner.between_values() {
            self.compact();
        }
        result
    }

    pub(super) fn consume(&mut self, end: usize) -> u64 {
        let line = self.line.saturating_add(count_u64(
            self.newlines.partition_point(|&offset| offset < end),
        ));
        self.scanner = Scanner::after(end);
        self.compact();
        line
    }

    fn compact(&mut self) {
        const COMPACTION_THRESHOLD: usize = 64 * 1024;
        let consumed = self.scanner.consumed();
        if consumed < COMPACTION_THRESHOLD || consumed.saturating_mul(2) < self.bytes.len() {
            return;
        }
        let count = self.newlines.partition_point(|&offset| offset <= consumed);
        self.line = self.line.saturating_add(count_u64(count));
        self.column = self.newlines.split_at(count).0.last().map_or_else(
            || self.column.saturating_add(count_u64(consumed)),
            |newline| count_u64(consumed.saturating_sub(*newline).saturating_add(1)),
        );
        self.bytes.drain(..consumed);
        self.newlines.drain(..count);
        for newline in &mut self.newlines {
            *newline = newline.abs_diff(consumed);
        }
        self.scanner = Scanner::default();
    }
}
