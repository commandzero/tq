//! Release work owned by a failed branch and locate its recovery continuation.

use super::managed_paths::{PathWork, path_candidate_with_aliases, schedule_bind_alternative};
use super::managed_work::{
    GeneratorContinuation, GeneratorTask, GeneratorWork, task_owned_by_assignment_boundary,
    task_owned_by_bind_alternative, task_owned_by_catch, task_owned_by_label,
    task_owned_by_optional, task_owned_by_path_collection, task_owned_by_pull_consumer,
    task_owned_by_sql,
};
use super::origins::LexicalEnvironment;
use super::structured_paths::is_retryable_alternative_error;
use super::{UserFrames, catch_value, is_catchable_error};
use crate::{
    Bytecode, Path, Value, VmError, VmLimits, VmObservations, bytecode::BindingPatternOperand,
};
use std::sync::{Arc, atomic::AtomicBool};

pub(super) struct ErrorUnwind<'a> {
    pub(super) bytecode: &'a Bytecode,
    pub(super) limits: VmLimits,
    pub(super) cancellation: Option<&'a AtomicBool>,
    pub(super) stop: &'a AtomicBool,
    pub(super) pending: &'a mut Vec<GeneratorTask>,
    pub(super) observations: &'a mut VmObservations,
}

struct BindingRetry {
    boundary: u64,
    patterns: Arc<[BindingPatternOperand]>,
    next: usize,
    body: u32,
    value: Value,
    input: Value,
    environment: Arc<LexicalEnvironment>,
    prefix: Option<Path>,
}

impl ErrorUnwind<'_> {
    #[cold]
    pub(super) fn recover(
        mut self,
        mut frames: UserFrames,
        mut continuations: Vec<GeneratorContinuation>,
        mut error: VmError,
    ) -> Option<VmError> {
        while let Some(continuation) = continuations.pop() {
            let path_catch = matches!(&continuation, GeneratorContinuation::PathCatch { .. });
            let retry = match continuation {
                GeneratorContinuation::OptionalBoundary { boundary }
                    if is_catchable_error(&error) =>
                {
                    self.pending
                        .retain(|task| !task_owned_by_optional(task, boundary));
                    return None;
                }
                GeneratorContinuation::IgnoreError if is_catchable_error(&error) => return None,
                GeneratorContinuation::Catch {
                    boundary,
                    node,
                    origin,
                    environment,
                }
                | GeneratorContinuation::PathCatch {
                    boundary,
                    node,
                    origin,
                    environment,
                } if is_catchable_error(&error) => {
                    self.pending
                        .retain(|task| !task_owned_by_catch(task, boundary));
                    let work = GeneratorWork {
                        node: node?,
                        input: catch_value(&error),
                        origin,
                        environment,
                        frames,
                        continuations,
                    };
                    self.pending
                        .push(recovery_task(self.bytecode, work, path_catch));
                    return None;
                }
                GeneratorContinuation::BindAlternativeBody {
                    boundary,
                    patterns,
                    next,
                    body,
                    value,
                    input,
                    environment,
                } => BindingRetry {
                    boundary,
                    patterns,
                    next,
                    body,
                    value,
                    input,
                    environment,
                    prefix: None,
                },
                GeneratorContinuation::PathBindAlternativeBody {
                    boundary,
                    patterns,
                    next,
                    body,
                    value,
                    input,
                    environment,
                    prefix,
                } => BindingRetry {
                    boundary,
                    patterns,
                    next,
                    body,
                    value,
                    input,
                    environment,
                    prefix: Some(prefix),
                },
                GeneratorContinuation::Label(symbol) if matches!(error, VmError::Break { label } if label == symbol) =>
                {
                    self.pending
                        .retain(|task| !task_owned_by_label(task, symbol));
                    return None;
                }
                GeneratorContinuation::ReturnUser { frames: caller, .. } => {
                    frames = caller;
                    continue;
                }
                continuation => {
                    self.release_tasks(&continuation);
                    continue;
                }
            };
            match self.retry_binding(retry, &frames, &continuations, &error) {
                Ok(true) => return None,
                Ok(false) => {}
                Err(next_error) => error = next_error,
            }
        }
        Some(error)
    }

    fn retry_binding(
        &mut self,
        retry: BindingRetry,
        frames: &UserFrames,
        continuations: &[GeneratorContinuation],
        error: &VmError,
    ) -> Result<bool, VmError> {
        let BindingRetry {
            boundary,
            patterns,
            next,
            body,
            value,
            input,
            environment,
            prefix,
        } = retry;
        self.pending
            .retain(|task| !task_owned_by_bind_alternative(task, boundary));
        if !is_retryable_alternative_error(error) || next >= patterns.len() {
            return Ok(false);
        }
        let path_mode = prefix.is_some();
        schedule_bind_alternative(
            self.bytecode,
            patterns,
            next,
            value,
            input,
            environment,
            body,
            Arc::clone(frames),
            continuations.to_vec(),
            boundary,
            self.pending,
            self.limits,
            self.cancellation,
            self.stop,
            self.observations,
            path_mode,
            prefix.unwrap_or_else(Path::root),
        )?;
        Ok(true)
    }

    fn release_tasks(&mut self, continuation: &GeneratorContinuation) {
        match *continuation {
            GeneratorContinuation::AssignmentUpdateRhs { boundary, .. } => {
                self.pending
                    .retain(|task| !task_owned_by_assignment_boundary(task, boundary));
            }
            GeneratorContinuation::PullConsumer { ref state } => {
                self.pending
                    .retain(|task| !task_owned_by_pull_consumer(task, state.borrow().boundary));
            }
            GeneratorContinuation::PathCollect { boundary, .. } => {
                self.pending
                    .retain(|task| !task_owned_by_path_collection(task, boundary));
            }
            GeneratorContinuation::SqlInRight { boundary, .. }
            | GeneratorContinuation::SqlInLeft { boundary, .. }
            | GeneratorContinuation::SqlIndexRow { boundary, .. }
            | GeneratorContinuation::SqlIndexKey { boundary, .. }
            | GeneratorContinuation::SqlJoinIndex { boundary, .. }
            | GeneratorContinuation::SqlJoinRow { boundary, .. }
            | GeneratorContinuation::SqlJoinKey { boundary, .. }
            | GeneratorContinuation::SqlJoinCallback { boundary } => {
                self.pending
                    .retain(|task| !task_owned_by_sql(task, boundary));
            }
            // Other continuations own no work that must be cancelled here.
            _ => {}
        }
    }
}

fn recovery_task(bytecode: &Bytecode, work: GeneratorWork, path_catch: bool) -> GeneratorTask {
    if path_catch && path_candidate_with_aliases(bytecode, work.node, &work.continuations) {
        GeneratorTask::PathEval(PathWork {
            node: work.node,
            input: work.input,
            origin: work.origin,
            prefix: Path::root(),
            environment: work.environment,
            frames: work.frames,
            continuations: work.continuations,
        })
    } else {
        GeneratorTask::Eval(work)
    }
}
