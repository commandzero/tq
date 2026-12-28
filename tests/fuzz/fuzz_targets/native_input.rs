#![no_main]

use libfuzzer_sys::fuzz_target;
use std::{
    io::{self, Read},
    ops::ControlFlow,
};
use tq_formats::{DecodeOptions, InputRepresentation, NativeFormat};

struct Chunks<'a>(&'a [u8], usize);

impl Read for Chunks<'_> {
    fn read(&mut self, output: &mut [u8]) -> io::Result<usize> {
        let count = output.len().min(self.0.len()).min(self.1);
        let (input, rest) = self
            .0
            .split_at_checked(count)
            .ok_or(io::ErrorKind::InvalidData)?;
        output
            .get_mut(..count)
            .ok_or(io::ErrorKind::InvalidData)?
            .copy_from_slice(input);
        self.0 = rest;
        Ok(count)
    }
}

fuzz_target!(|data: &[u8]| {
    let Some((&selector, bytes)) = data.split_first() else {
        return;
    };
    let format = match selector % 4 {
        0 => NativeFormat::JsonSequence,
        1 => NativeFormat::ToonSequence,
        2 => NativeFormat::Csv,
        _ => NativeFormat::Tsv,
    };
    let options = DecodeOptions {
        maximum_source_bytes: 65_536,
        maximum_frame_bytes: 4096,
        maximum_line_bytes: 4096,
        maximum_token_bytes: 1024,
        maximum_depth: 32,
        maximum_fields: 64,
        ..DecodeOptions::default()
    };
    let reader = || Chunks(bytes, 1 + usize::from(selector >> 2));
    #[allow(
        clippy::expect_used,
        reason = "These format and representation pairs are supported by construction. A selection failure is a fuzz finding."
    )]
    let mut input = format
        .select_input(options, InputRepresentation::Documents)
        .expect("supported fuzz format")
        .open(reader(), "fuzz");
    while matches!(input.next_observation(), Ok(Some(_))) {}
    if format == NativeFormat::JsonSequence {
        #[allow(
            clippy::expect_used,
            reason = "These format and representation pairs are supported by construction. A selection failure is a fuzz finding."
        )]
        let input = format
            .select_input(options, InputRepresentation::Events)
            .expect("supported fuzz format")
            .open(reader(), "fuzz");
        let mut remaining = 1..4096;
        let _ = input.consume_events(|_| {
            Ok::<_, io::Error>(if remaining.next().is_none() {
                ControlFlow::Break(())
            } else {
                ControlFlow::Continue(())
            })
        });
    }
});
