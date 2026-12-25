//! Line-buffered input for queries that observe jq's input line counter.

use std::io::{self, BufRead, BufReader, Read};

// jq 1.8.2 reads at most this many bytes before checking for a newline.
const JQ_READ_BYTES: usize = 4091;

pub(crate) enum JsonSource<R: Read> {
    Direct(R),
    Counted(JqJsonReader<R>),
}

impl<R: Read> JsonSource<R> {
    pub(crate) fn new(reader: R, count_lines: bool) -> Self {
        if count_lines {
            Self::Counted(JqJsonReader {
                reader: BufReader::new(reader),
                chunk: Vec::new(),
                line_number: 0,
            })
        } else {
            Self::Direct(reader)
        }
    }

    pub(crate) fn line_number(&self) -> Option<u64> {
        match self {
            Self::Direct(_) => None,
            Self::Counted(source) => Some(source.line_number),
        }
    }
}

impl<R: Read> Read for JsonSource<R> {
    fn read(&mut self, output: &mut [u8]) -> io::Result<usize> {
        match self {
            Self::Direct(source) => source.read(output),
            Self::Counted(source) => source.read(output),
        }
    }
}

pub(crate) struct JqJsonReader<R> {
    reader: BufReader<R>,
    chunk: Vec<u8>,
    line_number: u64,
}

impl<R: Read> JqJsonReader<R> {
    fn read(&mut self, output: &mut [u8]) -> io::Result<usize> {
        self.chunk.clear();
        let limit = output.len().min(JQ_READ_BYTES);
        (&mut self.reader)
            .take(crate::count_u64(limit))
            .read_until(b'\n', &mut self.chunk)?;
        if self.chunk.len() == JQ_READ_BYTES {
            let available = output.len().saturating_sub(self.chunk.len());
            let continuation = utf8_continuation_bytes(&self.chunk).min(available);
            (&mut self.reader)
                .take(crate::count_u64(continuation))
                .read_to_end(&mut self.chunk)?;
        }
        if self.chunk.last() == Some(&b'\n') {
            self.line_number = self.line_number.saturating_add(1);
        }
        output
            .get_mut(..self.chunk.len())
            .ok_or_else(|| io::Error::other("JSON chunk exceeds read buffer"))?
            .copy_from_slice(&self.chunk);
        Ok(self.chunk.len())
    }
}

fn utf8_continuation_bytes(chunk: &[u8]) -> usize {
    let Some((present, lead)) = (1..=4)
        .zip(chunk.iter().rev().copied())
        .find(|(_, byte)| byte & 0xc0 != 0x80)
    else {
        return 0;
    };
    let width: usize = match lead {
        0xc2..=0xdf => 2,
        0xe0..=0xef => 3,
        0xf0..=0xf4 => 4,
        _ => 1,
    };
    width.saturating_sub(present)
}

#[cfg(test)]
mod tests {
    use super::utf8_continuation_bytes;

    #[test]
    fn only_incomplete_utf8_tails_request_more_bytes() {
        for (tail, missing) in [
            (b"".as_slice(), 0),
            (b"abc", 0),
            (b"abc\xc2", 1),
            (b"\xe2\x82", 1),
            (b"\xf0", 3),
            (b"\xf0\x9f", 2),
            (b"\xf0\x9f\x98", 1),
            (b"\xf0\x9f\x98\x80", 0),
            (b"\x80\x80\x80\x80", 0),
        ] {
            assert_eq!(utf8_continuation_bytes(tail), missing, "{tail:?}");
        }
    }
}
