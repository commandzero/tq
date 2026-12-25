//! Sealed typestate query lifecycle and mode-safe plans.

use std::{collections::BTreeMap, marker::PhantomData, sync::Arc};

use serde::Serialize;

use crate::{
    Bytecode, Diagnostic, DiagnosticClass, PathComponent, SourceFile, Span, Value,
    ast::{self, Access, Expr, ExprKind},
    resolve::ResolveOptions,
};

mod sealed {
    pub trait Sealed {}
}

/// Marker implemented only by tq query phases.
pub trait QueryPhase: sealed::Sealed {
    /// Stable phase name used by explain output.
    const NAME: &'static str;
}

/// Parsed but unresolved query.
#[derive(Clone, Copy, Debug)]
pub struct Parsed;
/// Names and lexical bindings resolved.
#[derive(Clone, Copy, Debug)]
pub struct Resolved;
/// Capabilities and effects analyzed.
#[derive(Clone, Copy, Debug)]
pub struct Analyzed;
/// Validated bytecode compiled.
#[derive(Clone, Copy, Debug)]
pub struct Compiled;

impl sealed::Sealed for Parsed {}
impl sealed::Sealed for Resolved {}
impl sealed::Sealed for Analyzed {}
impl sealed::Sealed for Compiled {}
impl QueryPhase for Parsed {
    const NAME: &'static str = "parsed";
}
impl QueryPhase for Resolved {
    const NAME: &'static str = "resolved";
}
impl QueryPhase for Analyzed {
    const NAME: &'static str = "analyzed";
}
impl QueryPhase for Compiled {
    const NAME: &'static str = "compiled";
}

/// Pre-input execution requirements.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Serialize)]
#[allow(
    clippy::struct_excessive_bools,
    reason = "orthogonal analysis effects intentionally compose independently"
)]
pub struct Capabilities {
    /// Proven to return each input unchanged exactly once.
    pub semantic_identity: bool,
    /// Can consume event path/value records.
    pub event_stream: bool,
    /// Requires a complete subtree.
    pub subtree: bool,
    /// Requires a complete document.
    pub document: bool,
    /// Requires all input documents.
    pub whole_input: bool,
    /// Contains a blocking operator.
    pub blocking: bool,
    /// Can update paths.
    pub mutation: bool,
    /// May emit more than one result.
    pub generator: bool,
    /// May fail at runtime.
    pub possible_failure: bool,
    /// Retains one managed fold accumulator.
    pub fold_state: bool,
}

/// One analyzed capability and the syntax that caused it.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
pub struct CapabilityCause {
    /// Effect being introduced.
    pub effect: Effect,
    /// Query syntax range.
    pub span: Span,
}

/// Stable analysis effect name.
#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum Effect {
    /// Returns each input unchanged exactly once.
    SemanticIdentity,
    /// Event-stream compatible.
    EventStream,
    /// Retains a subtree.
    Subtree,
    /// Requires one document.
    Document,
    /// Requires all input documents.
    WholeInput,
    /// Blocks on complete input/collection.
    Blocking,
    /// Captures or updates paths.
    Mutation,
    /// May produce multiple values.
    Generator,
    /// May fail at runtime.
    PossibleFailure,
    /// Retains one managed fold accumulator frame.
    FoldState,
    /// Proves a static decoder path prefix.
    PathPrefix,
    /// Proves that one complete bounded subtree is sufficient.
    SubtreeComplete,
    /// Describes whether a retained value can escape as output.
    Escape,
}

/// Stable pre-input execution classification.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum PlanKind {
    /// Query-independent structural identity transcode.
    Transcode,
    /// Decoder-event execution without retaining a complete value.
    Events,
    /// One independently bounded subtree at a time.
    Subtree,
    /// Decoder-backed collection feeding one blocking suffix.
    HybridBlocking,
    /// One complete input document.
    #[default]
    Document,
    /// Every input document.
    WholeInput,
    /// A complete document plus blocking operator state.
    Blocking,
}

impl std::fmt::Display for PlanKind {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(match self {
            Self::Transcode => "transcode",
            Self::Events => "events",
            Self::Subtree => "subtree",
            Self::HybridBlocking => "hybrid-streaming-blocking",
            Self::Document => "document",
            Self::WholeInput => "whole-input",
            Self::Blocking => "blocking-document",
        })
    }
}

/// Input syntax admitted by a structural transcode proof.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum TranscodeInput {
    /// JSON with jq-compatible duplicate object names.
    Json,
    /// Strict TOON with duplicate rejection.
    Toon,
}

/// Decoder duplicate behavior carried by a structural transcode plan.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum TranscodeDuplicatePolicy {
    /// A repeated object path rejects the current document.
    Reject,
    /// A repeated JSON name replaces its value and keeps its original position.
    LastValueFirstPosition,
}

impl TranscodeInput {
    /// Returns the duplicate-key behavior required by this input format.
    #[must_use]
    pub const fn duplicate_policy(self) -> TranscodeDuplicatePolicy {
        match self {
            Self::Json => TranscodeDuplicatePolicy::LastValueFirstPosition,
            Self::Toon => TranscodeDuplicatePolicy::Reject,
        }
    }
}

/// Output publication commitment carried by a transcode plan.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum TranscodeCommitment {
    /// Record-separator framing publishes each completed record independently.
    DirectSequence,
    /// LF-terminated values without RS framing.
    DirectValues,
    /// Bytes remain private until exactly one successful result is known.
    AtomicUnframed,
}

/// Finite resource proof attached before structural decoding begins.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
pub struct TranscodeLimits {
    /// Aggregate preparation memory.
    pub maximum_memory_bytes: u64,
    /// Aggregate temporary spool bytes.
    pub maximum_spool_bytes: u64,
    /// Aggregate rendered output bytes.
    pub maximum_output_bytes: u64,
    /// Maximum structural nesting.
    pub maximum_depth: usize,
    /// Maximum decoded bytes in one scalar or key token.
    pub maximum_token_bytes: usize,
}

/// Complete output-aware proof required to bypass jq bytecode execution.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
pub struct TranscodeProof {
    /// Proven source syntax and decoder semantics.
    pub input: TranscodeInput,
    /// Decoder duplicate-name behavior.
    pub duplicate_policy: TranscodeDuplicatePolicy,
    /// Whether structural failure may follow emitted events.
    pub late_errors: bool,
    /// Canonical TOON writer is selected.
    pub canonical_toon_writer: bool,
    /// Publication behavior selected for the output framing.
    pub commitment: TranscodeCommitment,
    /// Configured finite resource bounds.
    pub limits: TranscodeLimits,
}

/// Proof attached to an automatic bounded-retention plan.
#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
pub struct StreamProof {
    /// Static path whose direct children are independently processed.
    pub required_path_prefix: Vec<PathComponent>,
    /// Static path projected from each selected child, when proven.
    pub projected_path: Option<Vec<PathComponent>>,
    /// Whether each selected child must be complete before evaluation.
    pub subtree_complete: bool,
    /// Whether the selected value may escape as a result.
    pub value_escapes: bool,
    /// Syntax admitting the bounded plan.
    pub cause: Span,
    /// Stable HIR evaluated for each selected child.
    pub item_hir: String,
}

/// Preparation that a hybrid blocking plan may perform while decoding.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum HybridPreparation {
    /// Preserve producer encounter order and run the complete suffix later.
    #[default]
    Collect,
    /// Stable-sort bounded runs while the producer continues.
    StableSortRuns,
}

/// Proof attached to a decoder-backed collection and blocking suffix.
#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
pub struct HybridProof {
    /// Bounded producer proof reused from automatic stream planning.
    pub producer: StreamProof,
    /// Source span of the array collection boundary.
    pub collection: Span,
    /// Source span that causes blocking retention.
    pub blocking_cause: Span,
    /// Stable HIR executed once over the completed collection.
    pub suffix_hir: String,
    /// Parallel preparation admitted before suffix execution.
    pub preparation: HybridPreparation,
}

/// One semantics-preserving optimizer rewrite.
#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
pub struct OptimizerRewrite {
    /// Stable rewrite identifier.
    pub name: &'static str,
    /// Source span of the removed or replaced operation.
    pub span: Span,
}

/// Complete pre-input analysis report.
#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize)]
pub struct Analysis {
    /// Combined effect flags.
    pub capabilities: Capabilities,
    /// First-class syntax causes in source order.
    pub causes: Vec<CapabilityCause>,
    /// Selected execution class before input consumption.
    pub selected_plan: PlanKind,
    /// Automatic streaming proof, when one was established.
    pub stream_proof: Option<StreamProof>,
    /// Stable reason decoder-backed automatic planning was not selected.
    pub stream_rejection: Option<String>,
    /// Hybrid producer and suffix proof, when selected.
    pub hybrid_proof: Option<HybridProof>,
    /// Semantics-preserving rewrites applied before capability analysis.
    pub optimizer_rewrites: Vec<OptimizerRewrite>,
    /// Output-aware structural transcode proof, when selected by the host.
    pub transcode_proof: Option<TranscodeProof>,
    /// Stable reason structural identity transcode was not selected.
    pub transcode_rejection: Option<String>,
}

/// One canonical module admitted during pre-input resolution.
#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
pub struct ModuleInfo {
    /// Import path used by the query or another module.
    pub name: String,
    /// Canonical filesystem path.
    pub canonical_path: String,
    /// Lowercase SHA-256 content digest.
    pub sha256: String,
    /// Constant module metadata.
    pub metadata: Value,
}

#[derive(Clone, Debug)]
struct QueryInner {
    source: SourceFile,
    auxiliary_sources: BTreeMap<crate::SourceId, SourceFile>,
    ast: Arc<Expr>,
    analysis: Analysis,
    observes_input_line_number: bool,
    modules: Vec<ModuleInfo>,
    resolve_options: ResolveOptions,
}

/// Query in one sealed compilation phase.
#[derive(Clone, Debug)]
pub struct Query<P: QueryPhase> {
    inner: Arc<QueryInner>,
    phase: PhantomData<P>,
}

impl Query<Parsed> {
    pub(crate) fn from_ast(source: SourceFile, ast: Expr) -> Self {
        Self::from_ast_with_sources(source, ast, BTreeMap::new())
    }

    pub(crate) fn from_ast_with_sources(
        source: SourceFile,
        ast: Expr,
        sources: BTreeMap<crate::SourceId, SourceFile>,
    ) -> Self {
        Self {
            inner: Arc::new(QueryInner {
                source,
                auxiliary_sources: sources,
                ast: Arc::new(ast),
                analysis: Analysis::default(),
                observes_input_line_number: false,
                modules: Vec::new(),
                resolve_options: ResolveOptions::default(),
            }),
            phase: PhantomData,
        }
    }

    pub(crate) fn into_resolved(self) -> Query<Resolved> {
        self.change_phase()
    }

    pub(crate) fn ast_mut(&mut self) -> &mut Expr {
        let inner = Arc::make_mut(&mut self.inner);
        Arc::make_mut(&mut inner.ast)
    }

    pub(crate) fn set_modules(&mut self, modules: Vec<ModuleInfo>) {
        Arc::make_mut(&mut self.inner).modules = modules;
    }

    pub(crate) fn set_resolve_options(&mut self, options: ResolveOptions) {
        Arc::make_mut(&mut self.inner).resolve_options = options;
    }
}

impl Query<Resolved> {
    pub(crate) fn ast_mut(&mut self) -> &mut Expr {
        let inner = Arc::make_mut(&mut self.inner);
        Arc::make_mut(&mut inner.ast)
    }

    pub(crate) fn with_analysis(
        mut self,
        analysis: Analysis,
        observes_input_line_number: bool,
    ) -> Query<Analyzed> {
        let inner = Arc::make_mut(&mut self.inner);
        inner.analysis = analysis;
        inner.observes_input_line_number = observes_input_line_number;
        self.change_phase()
    }
}

impl<P: QueryPhase> Query<P> {
    /// Query source.
    #[must_use]
    pub fn source(&self) -> &SourceFile {
        &self.inner.source
    }

    /// Looks up a retained query source by its invocation-local identity.
    #[must_use]
    pub fn source_by_id(&self, id: crate::SourceId) -> Option<&SourceFile> {
        if id == self.inner.source.id() {
            Some(&self.inner.source)
        } else {
            self.inner.auxiliary_sources.get(&id)
        }
    }

    pub(crate) fn sources(&self) -> impl Iterator<Item = &SourceFile> {
        std::iter::once(&self.inner.source).chain(self.inner.auxiliary_sources.values())
    }

    /// Capabilities known at this phase.
    #[must_use]
    pub fn capabilities(&self) -> Capabilities {
        self.inner.analysis.capabilities
    }

    /// Stable source-spanned HIR explanation.
    #[must_use]
    pub fn hir(&self) -> String {
        ast::display(&self.inner.ast)
    }

    /// Complete capability analysis known at this phase.
    #[must_use]
    pub fn analysis(&self) -> &Analysis {
        &self.inner.analysis
    }

    /// Canonical modules loaded before input consumption.
    #[must_use]
    pub fn modules(&self) -> &[ModuleInfo] {
        &self.inner.modules
    }

    /// Human-readable HIR and capability explanation.
    #[must_use]
    pub fn explain(&self) -> String {
        let mut output = format!(
            "phase: {}\nspan: {}..{}\nhir: {}\n",
            P::NAME,
            self.inner.ast.span.start,
            self.inner.ast.span.end,
            self.hir()
        );
        if self.inner.analysis.causes.is_empty() {
            output.push_str("effects: none\n");
        } else {
            output.push_str("effects:\n");
            for cause in &self.inner.analysis.causes {
                use std::fmt::Write as _;
                #[allow(
                    clippy::expect_used,
                    reason = "Writing these display fields into a String cannot produce a formatting error."
                )]
                writeln!(
                    output,
                    "- {:?} at {}..{}",
                    cause.effect, cause.span.start, cause.span.end
                )
                .expect("writing to String cannot fail");
            }
        }
        if !self.inner.modules.is_empty() {
            output.push_str("modules:\n");
            for module in &self.inner.modules {
                use std::fmt::Write as _;
                #[allow(
                    clippy::expect_used,
                    reason = "Writing these display fields into a String cannot produce a formatting error."
                )]
                writeln!(
                    output,
                    "- {} {} sha256={}",
                    module.name, module.canonical_path, module.sha256
                )
                .expect("writing to String cannot fail");
            }
        }
        output
    }

    /// Machine-readable HIR and capability explanation.
    #[must_use]
    pub fn explain_json(&self) -> serde_json::Value {
        serde_json::json!({
            "schema_version": 1,
            "phase": P::NAME,
            "span": self.inner.ast.span,
            "hir": self.hir(),
            "analysis": self.analysis(),
            "modules": self.modules(),
        })
    }

    pub(crate) fn ast(&self) -> &Expr {
        &self.inner.ast
    }

    fn change_phase<N: QueryPhase>(self) -> Query<N> {
        Query {
            inner: self.inner,
            phase: PhantomData,
        }
    }
}

/// Immutable compiled program constructible only through analyzed compilation.
#[derive(Clone, Debug)]
pub struct Program<P: QueryPhase> {
    inner: Arc<QueryInner>,
    bytecode: Arc<Bytecode>,
    phase: PhantomData<P>,
}

impl Query<Analyzed> {
    /// Reports whether the query references the builtin input line counter.
    #[must_use]
    pub fn observes_input_line_number(&self) -> bool {
        self.inner.observes_input_line_number
    }

    /// Compiles analyzed HIR and mandates bytecode validation.
    ///
    /// # Errors
    ///
    /// Returns a source-spanned compile/resource diagnostic when lowering or
    /// mandatory validation fails.
    pub fn compile(self) -> Result<Program<Compiled>, Box<Diagnostic>> {
        let bytecode = Bytecode::compile(
            &self.inner.ast,
            &self.inner.modules,
            &self.inner.resolve_options,
        )?;
        if let Some(span) = crate::eval::user_execution_gap(&bytecode) {
            return Err(Box::new(
                Diagnostic::new(
                    "TQ-CAP-USER-FUNCTIONS",
                    DiagnosticClass::Unsupported,
                    "user filter composition is not executable by the managed runtime",
                )
                .at(
                    span,
                    "this operation has no managed user-filter execution path",
                ),
            ));
        }
        Ok(Program {
            inner: self.inner,
            bytecode: Arc::new(bytecode),
            phase: PhantomData,
        })
    }
}

impl Program<Compiled> {
    /// Pre-input capability metadata.
    #[must_use]
    pub fn capabilities(&self) -> Capabilities {
        self.inner.analysis.capabilities
    }

    /// Validated immutable bytecode.
    #[must_use]
    pub fn bytecode(&self) -> &Bytecode {
        &self.bytecode
    }

    pub(crate) fn bytecode_arc(&self) -> Arc<Bytecode> {
        Arc::clone(&self.bytecode)
    }

    /// Stable source-annotated disassembly.
    #[must_use]
    pub fn disassemble(&self) -> String {
        format!(
            "capabilities={:?}\n{}",
            self.capabilities(),
            self.bytecode.disassemble()
        )
    }

    /// Selects the analyzed execution plan before input consumption.
    ///
    /// # Errors
    ///
    /// Returns a compile diagnostic if an analyzed automatic lowering cannot
    /// be reconstructed or validated.
    pub fn automatic_plan(self) -> Result<AutomaticPlan, Box<Diagnostic>> {
        match self.inner.analysis.selected_plan {
            PlanKind::Transcode => Err(plan_error(
                "TQ-CAP-TRANSCODE-002",
                "transcode selection requires an output-aware proof",
            )),
            PlanKind::Events | PlanKind::Subtree => {
                let lowering = automatic_lowering(&self.inner.ast).ok_or_else(|| {
                    plan_error(
                        "TQ-CAP-AUTO-001",
                        "automatic stream proof could not be lowered",
                    )
                })?;
                let CompiledAutomaticParts {
                    item: item_bytecode,
                    base: base_bytecode,
                    prefix_accesses: prefix_access_bytecode,
                } = compile_automatic_parts(&lowering, &self.inner.resolve_options)?;
                let execution = Some(AutomaticExecution {
                    prefix: lowering.prefix,
                    projection: lowering.projection,
                    capture_paths: lowering.capture_paths,
                    item_bytecode,
                    base_bytecode,
                    prefix_access_bytecode,
                    scalar_events_only: self.inner.analysis.selected_plan == PlanKind::Events,
                    suffix_bytecode: None,
                    preparation: HybridPreparation::Collect,
                });
                let plan = Plan {
                    program: self,
                    automatic: execution,
                    transcode: None,
                    mode: PhantomData,
                };
                Ok(
                    if plan.program.inner.analysis.selected_plan == PlanKind::Events {
                        AutomaticPlan::Events(plan)
                    } else {
                        AutomaticPlan::Subtree(Plan {
                            program: plan.program,
                            automatic: plan.automatic,
                            transcode: None,
                            mode: PhantomData,
                        })
                    },
                )
            }
            PlanKind::HybridBlocking => {
                let lowering = hybrid_lowering(&self.inner.ast).ok_or_else(|| {
                    plan_error(
                        "TQ-CAP-HYBRID-001",
                        "hybrid stream proof could not be lowered",
                    )
                })?;
                let CompiledAutomaticParts {
                    item: item_bytecode,
                    base: base_bytecode,
                    prefix_accesses: prefix_access_bytecode,
                } = compile_automatic_parts(&lowering.producer, &self.inner.resolve_options)?;
                let suffix_bytecode = Arc::new(Bytecode::compile(
                    &lowering.suffix,
                    &[],
                    &self.inner.resolve_options,
                )?);
                Ok(AutomaticPlan::HybridBlocking(Plan {
                    program: self,
                    automatic: Some(AutomaticExecution {
                        prefix: lowering.producer.prefix,
                        projection: lowering.producer.projection,
                        capture_paths: lowering.producer.capture_paths,
                        item_bytecode,
                        base_bytecode,
                        prefix_access_bytecode,
                        scalar_events_only: lowering.producer.scalar_events_only,
                        suffix_bytecode: Some(suffix_bytecode),
                        preparation: lowering.preparation,
                    }),
                    transcode: None,
                    mode: PhantomData,
                }))
            }
            PlanKind::WholeInput => self.whole_input_plan().map(AutomaticPlan::WholeInput),
            PlanKind::Blocking => self.blocking_plan().map(AutomaticPlan::Blocking),
            PlanKind::Document => Ok(AutomaticPlan::Document(self.document_plan())),
        }
    }

    /// Converts a compatible program to a document plan.
    #[must_use]
    pub fn document_plan(self) -> Plan<Compiled, Document> {
        Plan {
            program: self,
            automatic: None,
            transcode: None,
            mode: PhantomData,
        }
    }

    /// Converts a compatible program to an event plan.
    ///
    /// # Errors
    ///
    /// Returns a pre-input capability diagnostic for document-only programs.
    pub fn event_plan(self) -> Result<Plan<Compiled, Events>, Box<Diagnostic>> {
        let capabilities = self.capabilities();
        if capabilities.document || capabilities.whole_input || capabilities.mutation {
            return Err(Box::new(Diagnostic::new(
                "TQ-CAP-EVENT-001",
                DiagnosticClass::Compile,
                "query requires document values and cannot run in event mode",
            )));
        }
        Ok(Plan {
            program: self,
            automatic: None,
            transcode: None,
            mode: PhantomData,
        })
    }

    /// Converts a subtree-requiring program to its explicit typed plan.
    ///
    /// # Errors
    ///
    /// Returns a pre-input diagnostic when analysis did not require a subtree
    /// or when the query instead requires all input documents.
    pub fn subtree_plan(self) -> Result<Plan<Compiled, Subtree>, Box<Diagnostic>> {
        let capabilities = self.capabilities();
        if !capabilities.subtree || capabilities.whole_input {
            return Err(plan_error(
                "TQ-CAP-SUBTREE-001",
                "query does not admit the requested subtree plan",
            ));
        }
        Ok(Plan {
            program: self,
            automatic: None,
            transcode: None,
            mode: PhantomData,
        })
    }

    /// Converts a whole-input program to its explicit typed plan.
    ///
    /// # Errors
    ///
    /// Returns a pre-input diagnostic unless analysis requires all documents.
    pub fn whole_input_plan(self) -> Result<Plan<Compiled, WholeInput>, Box<Diagnostic>> {
        if !self.capabilities().whole_input {
            return Err(plan_error(
                "TQ-CAP-WHOLE-001",
                "query does not require a whole-input plan",
            ));
        }
        Ok(Plan {
            program: self,
            automatic: None,
            transcode: None,
            mode: PhantomData,
        })
    }

    /// Converts a blocking program to a typed blocking document plan.
    ///
    /// # Errors
    ///
    /// Returns a pre-input diagnostic unless analysis contains a blocking
    /// operator.
    pub fn blocking_plan(self) -> Result<Plan<Compiled, Blocking<Document>>, Box<Diagnostic>> {
        if !self.capabilities().blocking {
            return Err(plan_error(
                "TQ-CAP-BLOCKING-001",
                "query does not require a blocking plan",
            ));
        }
        Ok(Plan {
            program: self,
            automatic: None,
            transcode: None,
            mode: PhantomData,
        })
    }

    /// Constructs an output-aware identity transcode plan.
    ///
    /// # Errors
    ///
    /// Returns a pre-input diagnostic unless identity, decoder, writer, framing,
    /// and finite resource properties have all been proved.
    pub fn transcode_plan(
        self,
        proof: TranscodeProof,
    ) -> Result<Plan<Compiled, Transcode>, Box<Diagnostic>> {
        if !self.capabilities().semantic_identity {
            return Err(plan_error(
                "TQ-CAP-TRANSCODE-001",
                "query is not proven to emit its input unchanged exactly once",
            ));
        }
        if !proof.canonical_toon_writer {
            return Err(plan_error(
                "TQ-CAP-TRANSCODE-003",
                "writer options do not admit canonical structural transcode",
            ));
        }
        if proof.duplicate_policy != proof.input.duplicate_policy() {
            return Err(plan_error(
                "TQ-CAP-TRANSCODE-004",
                "decoder or resource proof is inconsistent",
            ));
        }
        Ok(Plan {
            program: self,
            automatic: None,
            transcode: Some(proof),
            mode: PhantomData,
        })
    }
}

fn plan_error(code: &'static str, message: &'static str) -> Box<Diagnostic> {
    Box::new(Diagnostic::new(code, DiagnosticClass::Compile, message))
}

/// Document execution marker.
#[derive(Clone, Copy, Debug)]
pub struct Document;
/// Event-stream execution marker.
#[derive(Clone, Copy, Debug)]
pub struct Events;
/// Complete-subtree execution marker.
#[derive(Clone, Copy, Debug)]
pub struct Subtree;
/// All-documents execution marker.
#[derive(Clone, Copy, Debug)]
pub struct WholeInput;
/// Query-independent structural identity transcode marker.
#[derive(Clone, Copy, Debug)]
pub struct Transcode;
/// Decoder-backed producer and blocking suffix marker.
#[derive(Clone, Copy, Debug)]
pub struct HybridBlocking;
/// Blocking execution wrapper around another input mode.
#[derive(Clone, Copy, Debug)]
pub struct Blocking<M>(PhantomData<M>);

/// Mode-safe compiled execution plan.
#[derive(Clone, Debug)]
pub struct Plan<P: QueryPhase, M> {
    program: Program<P>,
    automatic: Option<AutomaticExecution>,
    transcode: Option<TranscodeProof>,
    mode: PhantomData<M>,
}

#[derive(Clone, Debug)]
struct AutomaticExecution {
    prefix: Vec<PathComponent>,
    projection: Option<Vec<PathComponent>>,
    /// Object-only field paths that the automatic item proof allows the CLI
    /// to retain. `None` means the item's complete shape is observable.
    capture_paths: Option<Vec<Vec<PathComponent>>>,
    item_bytecode: Arc<Bytecode>,
    base_bytecode: Arc<Bytecode>,
    /// One-step bytecode for each static prefix access. Prefix recovery runs
    /// these shared operations before the single producer bytecode, avoiding
    /// a cloned producer for every possible boundary.
    prefix_access_bytecode: Vec<Arc<Bytecode>>,
    scalar_events_only: bool,
    suffix_bytecode: Option<Arc<Bytecode>>,
    preparation: HybridPreparation,
}

/// One of the typed plans selected by automatic analysis.
#[derive(Clone, Debug)]
pub enum AutomaticPlan {
    /// Decoder-event plan.
    Events(Plan<Compiled, Events>),
    /// Independently bounded subtree plan.
    Subtree(Plan<Compiled, Subtree>),
    /// Decoder-backed producer feeding one blocking suffix.
    HybridBlocking(Plan<Compiled, HybridBlocking>),
    /// Eager document plan.
    Document(Plan<Compiled, Document>),
    /// All-input plan.
    WholeInput(Plan<Compiled, WholeInput>),
    /// Blocking document plan.
    Blocking(Plan<Compiled, Blocking<Document>>),
}

impl<M> Plan<Compiled, M> {
    /// Compiled program admitted by this typed plan.
    #[must_use]
    pub fn program(&self) -> &Program<Compiled> {
        &self.program
    }

    /// Static decoder path prefix used by an automatic bounded plan.
    #[must_use]
    pub fn automatic_prefix(&self) -> Option<&[PathComponent]> {
        self.automatic.as_ref().map(|plan| plan.prefix.as_slice())
    }

    /// Static path projected from each selected value without running the VM.
    #[must_use]
    pub fn automatic_projection(&self) -> Option<&[PathComponent]> {
        self.automatic
            .as_ref()
            .and_then(|plan| plan.projection.as_deref())
    }

    /// Returns a conservative object-field footprint for automatic item
    /// retention. The paths are relative to each selected item.
    #[must_use]
    pub fn automatic_capture_paths(&self) -> Option<&[Vec<PathComponent>]> {
        self.automatic
            .as_ref()
            .and_then(|plan| plan.capture_paths.as_deref())
    }

    pub(crate) fn automatic_item_bytecode(&self) -> Option<Arc<Bytecode>> {
        self.automatic
            .as_ref()
            .map(|plan| Arc::clone(&plan.item_bytecode))
    }

    pub(crate) fn automatic_base_bytecode(&self) -> Option<Arc<Bytecode>> {
        self.automatic
            .as_ref()
            .map(|plan| Arc::clone(&plan.base_bytecode))
    }

    pub(crate) fn automatic_prefix_access_bytecode(
        &self,
        component: usize,
    ) -> Option<Arc<Bytecode>> {
        self.automatic
            .as_ref()
            .and_then(|plan| plan.prefix_access_bytecode.get(component).cloned())
    }

    /// Whether this automatic event plan only admits scalar child values.
    #[must_use]
    pub fn scalar_events_only(&self) -> bool {
        self.automatic
            .as_ref()
            .is_some_and(|plan| plan.scalar_events_only)
    }

    pub(crate) fn hybrid_suffix_bytecode(&self) -> Option<Arc<Bytecode>> {
        self.automatic
            .as_ref()
            .and_then(|plan| plan.suffix_bytecode.as_ref().map(Arc::clone))
    }

    /// Parallel preparation admitted by a hybrid plan.
    #[must_use]
    pub fn hybrid_preparation(&self) -> HybridPreparation {
        self.automatic
            .as_ref()
            .map_or(HybridPreparation::Collect, |plan| plan.preparation)
    }

    /// Output-aware proof attached to a structural transcode plan.
    #[must_use]
    pub const fn transcode_proof(&self) -> Option<&TranscodeProof> {
        self.transcode.as_ref()
    }
}

#[derive(Clone)]
struct AutomaticLowering {
    prefix: Vec<PathComponent>,
    projection: Option<Vec<PathComponent>>,
    capture_paths: Option<Vec<Vec<PathComponent>>>,
    item: Expr,
    base: Expr,
    prefix_accesses: Vec<(Access, Span)>,
    scalar_events_only: bool,
}

#[derive(Clone)]
struct HybridLowering {
    producer: AutomaticLowering,
    suffix: Expr,
    collection: Span,
    blocking_cause: Span,
    preparation: HybridPreparation,
}

struct CompiledAutomaticParts {
    item: Arc<Bytecode>,
    base: Arc<Bytecode>,
    prefix_accesses: Vec<Arc<Bytecode>>,
}

fn compile_automatic_parts(
    lowering: &AutomaticLowering,
    options: &ResolveOptions,
) -> Result<CompiledAutomaticParts, Box<Diagnostic>> {
    let item_bytecode = Arc::new(Bytecode::compile(&lowering.item, &[], options)?);
    let base_bytecode = Arc::new(Bytecode::compile(&lowering.base, &[], options)?);
    let prefix_access_bytecode = compile_prefix_accesses(&lowering.prefix_accesses, options)?;
    Ok(CompiledAutomaticParts {
        item: item_bytecode,
        base: base_bytecode,
        prefix_accesses: prefix_access_bytecode,
    })
}

pub(crate) fn hybrid_stream_proof(expr: &Expr) -> Option<HybridProof> {
    let lowering = hybrid_lowering(expr)?;
    let producer_kind = if lowering.producer.scalar_events_only {
        PlanKind::Events
    } else {
        PlanKind::Subtree
    };
    Some(HybridProof {
        producer: StreamProof {
            required_path_prefix: lowering.producer.prefix,
            projected_path: lowering.producer.projection,
            subtree_complete: producer_kind == PlanKind::Subtree,
            value_escapes: true,
            cause: expr.span,
            item_hir: ast::display(&lowering.producer.item),
        },
        collection: lowering.collection,
        blocking_cause: lowering.blocking_cause,
        suffix_hir: ast::display(&lowering.suffix),
        preparation: lowering.preparation,
    })
}

fn hybrid_lowering(expr: &Expr) -> Option<HybridLowering> {
    let mut stages = Vec::new();
    flatten_pipe(expr, &mut stages);
    let ExprKind::Array(producer) = &stages.first()?.kind else {
        return None;
    };
    let producer = automatic_lowering(producer)?;
    producer.projection.as_ref()?;
    let (collection_stage, mut suffix_stages) = stages.split_first()?;
    let collection = collection_stage.span;
    let (preparation, blocking_cause) = if suffix_stages
        .first()
        .is_some_and(|stage| is_builtin_call(stage, "sort", 0))
    {
        let (stage, rest) = suffix_stages.split_first()?;
        let span = stage.span;
        suffix_stages = rest;
        (HybridPreparation::StableSortRuns, span)
    } else {
        (HybridPreparation::Collect, collection)
    };
    let suffix = pipe_from_stages(suffix_stages, collection);
    Some(HybridLowering {
        producer,
        suffix,
        collection,
        blocking_cause,
        preparation,
    })
}

fn is_builtin_call(expr: &Expr, expected: &str, arity: usize) -> bool {
    matches!(
        &expr.kind,
        ExprKind::Call {
            name,
            arguments,
            target: Some(ast::CallTarget::Builtin),
        } if &**name == expected && arguments.len() == arity
    )
}

fn pipe_from_stages(stages: &[&Expr], fallback_span: Span) -> Expr {
    let Some((first, tail)) = stages.split_first() else {
        return Expr::new(ExprKind::Identity, fallback_span);
    };
    tail.iter().fold((*first).clone(), |left, right| {
        let span = Span::new(left.span.source, left.span.start, right.span.end);
        Expr::new(
            ExprKind::Pipe(Box::new(left), Box::new((*right).clone())),
            span,
        )
    })
}

pub(crate) fn automatic_stream_proof(expr: &Expr) -> Option<(StreamProof, PlanKind)> {
    let lowering = automatic_lowering(expr)?;
    let kind = if lowering.scalar_events_only {
        PlanKind::Events
    } else {
        PlanKind::Subtree
    };
    Some((
        StreamProof {
            required_path_prefix: lowering.prefix,
            projected_path: lowering.projection,
            subtree_complete: kind == PlanKind::Subtree,
            value_escapes: kind == PlanKind::Subtree,
            cause: expr.span,
            item_hir: ast::display(&lowering.item),
        },
        kind,
    ))
}

fn compile_prefix_accesses(
    accesses: &[(Access, Span)],
    options: &ResolveOptions,
) -> Result<Vec<Arc<Bytecode>>, Box<Diagnostic>> {
    accesses
        .iter()
        .map(|(access, span)| {
            let expression = Expr::new(
                ExprKind::Access {
                    base: Box::new(Expr::new(ExprKind::Identity, *span)),
                    access: access.clone(),
                },
                *span,
            );
            Bytecode::compile(&expression, &[], options).map(Arc::new)
        })
        .collect()
}

fn automatic_lowering(expr: &Expr) -> Option<AutomaticLowering> {
    let mut stages = Vec::new();
    flatten_pipe(expr, &mut stages);
    let (first, remaining) = stages.split_first()?;
    let mut accesses = Vec::new();
    navigation(first, &mut accesses)?;
    let iterate = accesses
        .iter()
        .position(|(access, _)| matches!(access, Access::Iterate))?;
    let (before, tail) = accesses.split_at(iterate);
    let ((_, identity_span), after) = tail.split_first()?;
    if after
        .iter()
        .any(|(access, _)| matches!(access, Access::Iterate))
    {
        return None;
    }
    let prefix = before
        .iter()
        .map(|(access, _)| static_component(access))
        .collect::<Option<Vec<_>>>()?;
    let projection = projection_path(after, remaining);
    let identity_span = *identity_span;
    let mut item = Expr::new(ExprKind::Identity, identity_span);
    for (access, span) in after {
        item = Expr::new(
            ExprKind::Access {
                base: Box::new(item),
                access: access.clone(),
            },
            *span,
        );
    }
    for stage in remaining {
        let span = Span::new(item.span.source, item.span.start, stage.span.end);
        item = Expr::new(
            ExprKind::Pipe(Box::new(item), Box::new((*stage).clone())),
            span,
        );
    }
    let iterate_expr = Expr::new(
        ExprKind::Access {
            base: Box::new(Expr::new(ExprKind::Identity, identity_span)),
            access: Access::Iterate,
        },
        identity_span,
    );
    let base = Expr::new(
        ExprKind::Pipe(Box::new(iterate_expr), Box::new(item.clone())),
        expr.span,
    );
    Some(AutomaticLowering {
        prefix,
        projection,
        capture_paths: object_capture_paths(&item),
        scalar_events_only: scalar_event_filter(&item),
        item,
        base,
        prefix_accesses: before.to_vec(),
    })
}

/// Computes a deliberately narrow object-field footprint for an automatic
/// item. This proof reduces retained input shape only; the original item
/// bytecode still executes against the retained value. Any construct whose
/// result or input shape could be observed falls back to full retention.
fn object_capture_paths(item: &Expr) -> Option<Vec<Vec<PathComponent>>> {
    let mut stages = Vec::new();
    flatten_pipe(item, &mut stages);
    let mut input_stage = true;
    let mut selected_field = false;
    let mut paths = Vec::new();

    for stage in stages {
        match &stage.kind {
            ExprKind::Identity if input_stage => {}
            ExprKind::Call {
                name,
                arguments,
                target: Some(ast::CallTarget::Builtin),
            } if input_stage && &**name == "select" && arguments.len() == 1 => {
                collect_object_paths(arguments.first()?, &mut paths)?;
            }
            ExprKind::Access { .. } if input_stage => {
                let path = static_object_path(stage)?;
                if path.is_empty() {
                    return None;
                }
                push_unique_object_path(&mut paths, path);
                selected_field = true;
                input_stage = false;
            }
            ExprKind::Call {
                name,
                arguments,
                target: Some(ast::CallTarget::Builtin),
            } if !input_stage
                && selected_field
                && &**name == "test"
                && !arguments.is_empty()
                && arguments
                    .iter()
                    .all(|argument| matches!(argument.kind, ExprKind::Literal(_))) =>
            {
                // `test` consumes only the scalar produced by the preceding
                // static field access. Keep the original bytecode so its
                // type errors, steps, and regex argument semantics remain.
            }
            _ => return None,
        }
    }

    if !selected_field || paths.is_empty() {
        return None;
    }
    Some(paths)
}

fn push_unique_object_path(paths: &mut Vec<Vec<PathComponent>>, path: Vec<PathComponent>) {
    if !paths.iter().any(|candidate| candidate == &path) {
        paths.push(path);
    }
}

fn static_object_path(expr: &Expr) -> Option<Vec<PathComponent>> {
    match &expr.kind {
        ExprKind::Identity => Some(Vec::new()),
        ExprKind::Access {
            base,
            access: Access::Field(key),
        } => {
            let mut path = static_object_path(base)?;
            path.push(PathComponent::Key(Arc::clone(key)));
            Some(path)
        }
        _ => None,
    }
}

fn collect_object_paths(expr: &Expr, paths: &mut Vec<Vec<PathComponent>>) -> Option<()> {
    match &expr.kind {
        ExprKind::Literal(_) => Some(()),
        ExprKind::Access { .. } => {
            let path = static_object_path(expr)?;
            if path.is_empty() {
                return None;
            }
            push_unique_object_path(paths, path);
            Some(())
        }
        ExprKind::Optional(expression) | ExprKind::Unary { expression, .. } => {
            collect_object_paths(expression, paths)
        }
        ExprKind::Binary { left, right, .. } => {
            collect_object_paths(left, paths)?;
            collect_object_paths(right, paths)
        }
        _ => None,
    }
}

fn projection_path(
    first_tail: &[(Access, Span)],
    remaining_stages: &[&Expr],
) -> Option<Vec<PathComponent>> {
    let mut projection = first_tail
        .iter()
        .map(|(access, _)| static_component(access))
        .collect::<Option<Vec<_>>>()?;
    for stage in remaining_stages {
        let mut accesses = Vec::new();
        navigation(stage, &mut accesses)?;
        projection.extend(
            accesses
                .iter()
                .map(|(access, _)| static_component(access))
                .collect::<Option<Vec<_>>>()?,
        );
    }
    (!projection.is_empty()).then_some(projection)
}

fn flatten_pipe<'a>(expr: &'a Expr, stages: &mut Vec<&'a Expr>) {
    if let ExprKind::Pipe(left, right) = &expr.kind {
        flatten_pipe(left, stages);
        flatten_pipe(right, stages);
    } else {
        stages.push(expr);
    }
}

fn navigation(expr: &Expr, accesses: &mut Vec<(Access, Span)>) -> Option<()> {
    match &expr.kind {
        ExprKind::Identity => Some(()),
        ExprKind::Access { base, access } => {
            navigation(base, accesses)?;
            accesses.push((access.clone(), expr.span));
            Some(())
        }
        _ => None,
    }
}

fn static_component(access: &Access) -> Option<PathComponent> {
    match access {
        Access::Field(key) => Some(PathComponent::Key(Arc::clone(key))),
        Access::Index(index) => match &index.kind {
            ExprKind::Literal(Value::Number(number)) => number
                .to_string()
                .parse::<usize>()
                .ok()
                .map(PathComponent::Index),
            ExprKind::Literal(Value::String(key)) => Some(PathComponent::Key(Arc::clone(key))),
            _ => None,
        },
        Access::Iterate | Access::Slice { .. } => None,
    }
}

fn scalar_event_filter(expr: &Expr) -> bool {
    let filter = match &expr.kind {
        ExprKind::Pipe(left, right) if matches!(left.kind, ExprKind::Identity) => right.as_ref(),
        _ => expr,
    };
    matches!(
        &filter.kind,
        ExprKind::Call {
            name, arguments, ..
        }
            if arguments.is_empty()
                && matches!(&**name, "scalars" | "booleans" | "numbers" | "strings" | "nulls")
    )
}

#[cfg(test)]
mod tests {
    use crate::{
        AnalysisContext, PathComponent, ResolveOptions, analyze_with_context, parse, resolve,
    };

    use super::{
        Analysis, AutomaticPlan, Capabilities, PlanKind, TranscodeCommitment,
        TranscodeDuplicatePolicy, TranscodeInput, TranscodeLimits, TranscodeProof,
    };

    fn json_transcode_proof() -> TranscodeProof {
        TranscodeProof {
            input: TranscodeInput::Json,
            duplicate_policy: TranscodeDuplicatePolicy::LastValueFirstPosition,
            late_errors: true,
            canonical_toon_writer: true,
            commitment: TranscodeCommitment::DirectSequence,
            limits: TranscodeLimits {
                maximum_memory_bytes: 1024,
                maximum_spool_bytes: 4096,
                maximum_output_bytes: 4096,
                maximum_depth: 16,
                maximum_token_bytes: 1024,
            },
        }
    }

    #[test]
    fn document_requirement_rejects_event_plan_before_input() {
        let resolved = resolve(parse("sort").unwrap(), &ResolveOptions::default()).unwrap();
        let program = resolved
            .with_analysis(
                Analysis {
                    capabilities: Capabilities {
                        document: true,
                        blocking: true,
                        ..Capabilities::default()
                    },
                    causes: Vec::new(),
                    ..Analysis::default()
                },
                false,
            )
            .compile()
            .unwrap();
        assert!(program.event_plan().is_err());
    }

    #[test]
    fn analyzed_effects_admit_only_matching_typed_plans() {
        let event = analyze_with_context(
            resolve(parse(".").unwrap(), &ResolveOptions::default()).unwrap(),
            AnalysisContext {
                event_input: true,
                whole_input: false,
                automatic_streaming: false,
            },
        )
        .compile()
        .unwrap();
        assert!(event.event_plan().is_ok());

        let whole = analyze_with_context(
            resolve(parse(".").unwrap(), &ResolveOptions::default()).unwrap(),
            AnalysisContext {
                event_input: false,
                whole_input: true,
                automatic_streaming: false,
            },
        )
        .compile()
        .unwrap();
        assert!(whole.whole_input_plan().is_ok());

        let blocking = analyze_with_context(
            resolve(parse("sort").unwrap(), &ResolveOptions::default()).unwrap(),
            AnalysisContext::default(),
        )
        .compile()
        .unwrap();
        assert!(blocking.blocking_plan().is_ok());
    }

    #[test]
    fn automatic_analysis_selects_every_typed_retention_class() {
        let automatic = |source| {
            crate::analyze(resolve(parse(source).unwrap(), &ResolveOptions::default()).unwrap())
                .compile()
                .unwrap()
                .automatic_plan()
                .unwrap()
        };
        assert!(matches!(
            automatic(".items[] | numbers"),
            AutomaticPlan::Events(_)
        ));
        assert!(matches!(
            automatic(".items[] | select(.active) | .id"),
            AutomaticPlan::Subtree(_)
        ));
        assert!(matches!(automatic("."), AutomaticPlan::Document(_)));
        assert!(matches!(automatic("sort"), AutomaticPlan::Blocking(_)));
        let hybrid = automatic("[.items[].value] | sort");
        let AutomaticPlan::HybridBlocking(plan) = hybrid else {
            panic!("expected typed hybrid plan");
        };
        assert_eq!(
            plan.hybrid_preparation(),
            super::HybridPreparation::StableSortRuns
        );
        assert!(plan.hybrid_suffix_bytecode().is_some());

        let whole = analyze_with_context(
            resolve(parse(".").unwrap(), &ResolveOptions::default()).unwrap(),
            AnalysisContext {
                whole_input: true,
                ..AnalysisContext::default()
            },
        );
        assert_eq!(whole.analysis().selected_plan, PlanKind::WholeInput);
        assert!(matches!(
            whole.compile().unwrap().automatic_plan().unwrap(),
            AutomaticPlan::WholeInput(_)
        ));
    }

    #[test]
    fn automatic_capture_proof_keeps_only_static_object_reads() {
        let automatic = |source| {
            crate::analyze(resolve(parse(source).unwrap(), &ResolveOptions::default()).unwrap())
                .compile()
                .unwrap()
                .automatic_plan()
                .unwrap()
        };
        let AutomaticPlan::Subtree(select_plan) =
            automatic(".features[] | select(.properties.mag >= 2) | .id")
        else {
            panic!("expected subtree plan for select")
        };
        let select_paths = select_plan.automatic_capture_paths().unwrap();
        assert!(select_paths.contains(&vec![
            PathComponent::Key("properties".into()),
            PathComponent::Key("mag".into()),
        ]));
        assert!(select_paths.contains(&vec![PathComponent::Key("id".into())]));

        let AutomaticPlan::Subtree(regex_plan) = automatic(r#".features[].id | test("^[a-z]+")"#)
        else {
            panic!("expected subtree plan for regex")
        };
        assert_eq!(
            regex_plan.automatic_capture_paths(),
            Some(&[vec![PathComponent::Key("id".into())]][..])
        );
    }

    #[test]
    fn automatic_capture_proof_rejects_shape_alias_and_user_filter_observers() {
        let automatic = |source| {
            crate::analyze(resolve(parse(source).unwrap(), &ResolveOptions::default()).unwrap())
                .compile()
                .unwrap()
                .automatic_plan()
                .unwrap()
        };
        if let AutomaticPlan::Subtree(shape_plan) =
            automatic(".features[] | select(keys | length > 0) | .id")
        {
            assert_eq!(shape_plan.automatic_capture_paths(), None);
        }

        if let AutomaticPlan::Subtree(alias_plan) =
            automatic(".features[] | (. as $feature | select(.properties.mag >= 2)) | .id")
        {
            assert_eq!(alias_plan.automatic_capture_paths(), None);
        }

        if let AutomaticPlan::Subtree(user_plan) =
            automatic("def select(f): f; .features[] | select(.properties.mag >= 2) | .id")
        {
            assert_eq!(user_plan.automatic_capture_paths(), None);
        }

        if let AutomaticPlan::Subtree(select_plan) =
            automatic(".features[] | select(.properties.mag >= 2)")
        {
            assert_eq!(select_plan.automatic_capture_paths(), None);
        }
    }

    #[test]
    fn typed_transcode_requires_identity_and_consistent_io_proofs() {
        let identity =
            crate::analyze(resolve(parse(".").unwrap(), &ResolveOptions::default()).unwrap())
                .compile()
                .unwrap();
        let plan = identity.transcode_plan(json_transcode_proof()).unwrap();
        assert_eq!(plan.transcode_proof(), Some(&json_transcode_proof()));

        let non_identity =
            crate::analyze(resolve(parse(".x").unwrap(), &ResolveOptions::default()).unwrap())
                .compile()
                .unwrap();
        assert!(non_identity.transcode_plan(json_transcode_proof()).is_err());

        let identity =
            crate::analyze(resolve(parse(".").unwrap(), &ResolveOptions::default()).unwrap())
                .compile()
                .unwrap();
        let mut inconsistent = json_transcode_proof();
        inconsistent.canonical_toon_writer = false;
        assert!(identity.transcode_plan(inconsistent).is_err());
    }
}
