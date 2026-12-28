#![no_main]

use libfuzzer_sys::fuzz_target;
use tq_core::Bytecode;

fuzz_target!(|data: &[u8]| {
    let words = data
        .as_chunks::<4>()
        .0
        .iter()
        .copied()
        .map(u32::from_le_bytes)
        .collect::<Vec<_>>();
    if let Ok(bytecode) = Bytecode::decode(&words) {
        assert!(bytecode.validate().is_ok());
        let _ = bytecode.disassemble();
        let _ = bytecode.encode_kernel();
    }
});
