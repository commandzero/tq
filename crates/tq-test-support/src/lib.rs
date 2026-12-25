//! Shared compatibility, corpus, and benchmark test support.

#[allow(
    clippy::as_conversions,
    reason = "The compile-time width check guarantees lossless widening of buffer lengths."
)]
const fn byte_count(value: usize) -> u64 {
    const { assert!(usize::BITS <= u64::BITS) }
    value as u64
}

/// Refreshable corpus acquisition and integrity primitives.
pub mod corpus;

/// Cross-tool executable, process, normalization, and reporting support.
pub mod compatibility;

/// Correctness-gated performance measurement and reporting.
pub mod benchmark;

/// Repository-owned TOON fixture storage and typed decoding.
pub mod fixture_data;
