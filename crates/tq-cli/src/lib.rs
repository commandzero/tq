//! Command parsing and execution boundary for `tq`.

#[allow(
    clippy::as_conversions,
    reason = "The compile-time width check guarantees lossless widening of memory charges and offsets."
)]
const fn byte_count(value: usize) -> u64 {
    const { assert!(usize::BITS <= u64::BITS) }
    value as u64
}

mod args;
mod memory_budget;
mod runner;
mod runtime_spool;

pub use args::{
    CapabilityPolicy, CliError, ColorMode, Command, ExecutionOverride, ExplainFormat,
    ExternalArgument, ExternalArgumentKind, FilterSource, PositionalArgument,
    PositionalArgumentKind, ResourceLimits, RunOptions, generated_help, parse_args,
    parse_args_with_policy,
};
pub use runner::{RunError, run, run_with_io};
pub use tq_formats::JsonIndent;

/// Stable process exit categories. Exact jq-aligned status selection is
/// performed by the command runner.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ExitStatus {
    /// Successful execution.
    Success,
    /// False/null last result under `--exit-status`.
    FalseOrNull,
    /// No result under `--exit-status`.
    NoResult,
    /// CLI usage failure.
    Usage,
    /// Query compilation failure.
    Compile,
    /// Structured or raw input failure.
    Input,
    /// Query runtime failure.
    Runtime,
    /// Configured resource limit failure.
    Resource,
    /// Recognized but intentionally unsupported capability.
    Unsupported,
    /// Execution interrupted by the user.
    Interrupted,
    /// jq's non-catchable `halt`/`halt_error` process status.
    Halt(u8),
}

impl ExitStatus {
    /// Numeric status code.
    #[must_use]
    pub const fn code(self) -> u8 {
        match self {
            Self::Success => 0,
            Self::FalseOrNull => 1,
            Self::Usage | Self::Unsupported => 2,
            Self::Compile => 3,
            Self::NoResult => 4,
            Self::Input | Self::Runtime | Self::Resource => 5,
            Self::Interrupted => 130,
            Self::Halt(status) => status,
        }
    }
}
