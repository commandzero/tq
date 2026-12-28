//! RS framing, physical line tracking and per-frame accounting.
use super::record::Record;
use crate::{FormatError, InputFormat, count_u64};
use std::io::BufRead;

const RS: u8 = 0x1e;

#[derive(PartialEq, Eq)]
enum Phase {
    Prefix,
    Reading,
    Separator,
    Eof,
}

pub(super) struct Frames<R> {
    reader: R,
    phase: Phase,
    prefix_seen: bool,
    maximum: usize,
    remaining: usize,
    pub(super) line: u64,
    pub(super) index: u64,
}

impl<R: BufRead> Frames<R> {
    pub(super) fn new(reader: R, maximum: usize) -> Self {
        Self {
            reader,
            phase: Phase::Prefix,
            prefix_seen: false,
            maximum,
            remaining: maximum,
            line: 1,
            index: 0,
        }
    }

    pub(super) fn boundary(&self) -> bool {
        self.phase != Phase::Reading
    }
    pub(super) fn eof(&self) -> bool {
        self.phase == Phase::Eof
    }

    pub(super) fn start(
        &mut self,
        record: &mut Record,
        identity: &str,
    ) -> Result<Option<FormatError>, FormatError> {
        if self.phase == Phase::Prefix {
            self.skip_to_separator()?;
            if self.eof() && self.prefix_seen {
                return Ok(Some(FormatError::Parse {
                    format: InputFormat::JsonSequence,
                    message: format!(
                        "{identity}: sequence input ended before the first record separator"
                    ),
                }));
            }
        }
        if self.phase == Phase::Separator {
            self.next_frame(record);
        }
        Ok(None)
    }

    pub(super) fn next_frame(&mut self, record: &mut Record) {
        self.reader.consume(1);
        self.index = self.index.saturating_add(1);
        self.remaining = self.maximum;
        record.reset(self.line);
        self.phase = Phase::Reading;
    }

    // Read only the byte requested by the scanner. A complete root can be
    // returned on a live pipe before the next byte or RS is available.
    pub(super) fn read_byte(&mut self, record: &mut Record) -> Result<(), FormatError> {
        match self.reader.fill_buf()?.first().copied() {
            None => self.phase = Phase::Eof,
            Some(RS) => self.phase = Phase::Separator,
            Some(byte) => {
                self.charge(1)?;
                self.reader.consume(1);
                record.push(byte);
                if byte == b'\n' {
                    self.line = self.line.saturating_add(1);
                }
            }
        }
        Ok(())
    }

    fn charge(&mut self, count: usize) -> Result<(), FormatError> {
        self.remaining = self
            .remaining
            .checked_sub(count)
            .ok_or(FormatError::Resource("frame-bytes"))?;
        Ok(())
    }

    pub(super) fn skip_to_separator(&mut self) -> Result<(), FormatError> {
        while matches!(self.phase, Phase::Prefix | Phase::Reading) {
            let bytes = self.reader.fill_buf()?;
            match bytes.first() {
                None => {
                    self.phase = Phase::Eof;
                    break;
                }
                Some(&RS) => {
                    self.phase = Phase::Separator;
                    break;
                }
                _ => {}
            }
            let count = memchr::memchr(RS, bytes).unwrap_or(bytes.len());
            let lines = count_u64(memchr::memchr_iter(b'\n', bytes.split_at(count).0).count());
            if self.phase == Phase::Reading {
                self.charge(count)?;
            } else {
                self.prefix_seen = true;
            }
            self.line = self.line.saturating_add(lines);
            self.reader.consume(count);
        }
        Ok(())
    }
}
