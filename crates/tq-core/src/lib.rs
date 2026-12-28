//! Core query language types and execution machinery for `tq`.
//!
//! The public API makes compilation and execution phases explicit. A parsed
//! query cannot be executed, and an event plan cannot be passed to a document
//! executor:
//!
//! ```compile_fail
//! use tq_core::{Parsed, Query, Value, Vm, VmLimits, parse};
//!
//! let parsed: Query<Parsed> = parse(".").unwrap();
//! Vm::new(&parsed, Value::Null, VmLimits::default());
//! ```
//!
//! ```compile_fail
//! use tq_core::{Compiled, Events, Plan, Value, Vm, VmLimits};
//!
//! let event_plan: Plan<Compiled, Events> = todo!();
//! Vm::new(&event_plan, Value::Null, VmLimits::default());
//! ```

mod ast;
mod bytecode;
mod collection;
mod diagnostic;
mod eval;
mod format;
mod json_input;
mod lexer;
mod math;
mod number;
mod parser;
mod path;
mod phase;
pub mod presentation;
mod resolve;
mod stdlib;
mod string_compat;
mod value;
mod vm;

pub use bytecode::{Bytecode, BytecodeError};
pub use diagnostic::{
    Diagnostic, DiagnosticClass, Label, SourceFile, SourceId, SourcePosition, Span,
};
pub use eval::{
    StableSortPipeline, StableSortPipelineObservations, parallel_worker_count, stable_sort_values,
};
pub use json_input::{
    JsonEvent, JsonInput, JsonInputError, JsonInputOptions, JsonLimit, JsonPosition,
    parse_jq_number, parse_json, parse_json_bytes,
};
pub use number::{Number, NumberError, NumberLimits};
pub use parser::{parse, parse_bytes, parse_with_startup};
pub use path::{Path, PathComponent, PathError};
pub use phase::{
    Analysis, Analyzed, AutomaticPlan, Blocking, Capabilities, CapabilityCause, Compiled, Document,
    Effect, Events, HybridBlocking, HybridPreparation, HybridProof, ModuleInfo, OptimizerRewrite,
    Parsed, Plan, PlanKind, Program, Query, Resolved, StreamProof, Subtree, Transcode,
    TranscodeCommitment, TranscodeDuplicatePolicy, TranscodeInput, TranscodeLimits, TranscodeProof,
    WholeInput,
};
pub use resolve::{
    AnalysisContext, Builtin, BuiltinRegistry, ResolveOptions, analyze, analyze_with_context,
    resolve,
};
pub use value::{Object, ObjectReserveError, Value, ValueKind};
pub use vm::{EffectSink, InputCursor, InputValue, Vm, VmError, VmLimits, VmObservations};

#[allow(
    clippy::as_conversions,
    reason = "The compile-time width check guarantees every bytecode operand fits a slice index."
)]
const fn operand_index(value: u32) -> usize {
    const { assert!(usize::BITS >= u32::BITS) }
    value as usize
}

#[allow(
    clippy::as_conversions,
    reason = "The compile-time width check guarantees lossless widening of source offsets."
)]
const fn offset_u64(value: usize) -> u64 {
    const { assert!(usize::BITS <= u64::BITS) }
    value as u64
}
