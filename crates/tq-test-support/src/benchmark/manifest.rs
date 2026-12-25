//! Typed benchmark workload manifests.

use std::{fs, io, path::Path};

use serde::{Deserialize, Serialize};
use thiserror::Error;

/// One benchmark workload.
#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct BenchmarkCase {
    /// Schema version.
    pub schema_version: u32,
    /// Stable workload ID.
    pub id: String,
    /// Compatibility case that must pass first.
    pub compatibility_gate: String,
    /// Natural dataset selection.
    pub dataset_selector: DatasetSelector,
    /// Logical jq-like query.
    pub query: String,
    /// Streaming/blocking execution class.
    pub execution_class: ExecutionClass,
    /// Whether first-result latency is required.
    pub measure_first_result: bool,
    /// Warmup and tier sample counts.
    pub sampling: BenchmarkSampling,
    /// Per-invocation timeout.
    pub timeout_seconds: u64,
    /// Output and memory limits.
    pub limits: BenchmarkLimits,
    /// Correctness contract.
    pub output_contract: OutputContract,
    /// Explicit tool/format matrix.
    pub adapters: Vec<BenchmarkAdapter>,
}

/// Dataset family and natural tier selection.
#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct DatasetSelector {
    /// Source family.
    pub family: DatasetFamily,
    /// Natural tiers to run.
    pub tiers: Vec<DatasetTier>,
}

/// Dataset family.
#[derive(Clone, Copy, Debug, Deserialize, Eq, Ord, PartialEq, PartialOrd, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum DatasetFamily {
    /// Every configured natural dataset.
    Natural,
    /// USGS earthquake feeds.
    Usgs,
    /// Approximately-GiB natural dataset.
    LargeNatural,
    /// Deterministic startup/helper fixture.
    SyntheticHelper,
    /// Reviewed deterministic multi-document sequence for `inputs`.
    Issue5InputSequence,
    /// Deterministic recursive object-merge fixture.
    DeepMergeHelper,
    /// Reviewed flat rows shared by JSON sequences and delimited inputs.
    NativeRowSequence,
}

/// Natural, non-resized dataset category.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum DatasetTier {
    /// Natural small feed.
    Small,
    /// Natural medium feed.
    Medium,
    /// Natural large source.
    Large,
    /// Trivial startup fixture.
    Startup,
}

/// Workload materialization behavior.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum ExecutionClass {
    /// Process startup and compilation.
    Startup,
    /// Incremental processing is possible.
    Streaming,
    /// One document is materialized.
    Document,
    /// Whole collection/input is required.
    Blocking,
}

/// Default sample policy.
#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct BenchmarkSampling {
    /// Untimed warmups.
    pub warmups: usize,
    /// Small/startup measured samples.
    pub small: usize,
    /// Medium measured samples.
    pub medium: usize,
    /// Large measured samples.
    pub large: usize,
}

impl BenchmarkSampling {
    /// Sample count for a dataset tier.
    #[must_use]
    pub const fn measured(&self, tier: DatasetTier) -> usize {
        match tier {
            DatasetTier::Small | DatasetTier::Startup => self.small,
            DatasetTier::Medium => self.medium,
            DatasetTier::Large => self.large,
        }
    }
}

/// Per-process resource limits.
#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct BenchmarkLimits {
    /// Maximum stdout bytes written before the harness stops the process.
    pub output_bytes: u64,
    /// Peak RSS objective, when applicable.
    pub rss_bytes: Option<u64>,
}

/// Correctness gate shape.
#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct OutputContract {
    /// Comparison mode.
    pub kind: OutputContractKind,
    /// Adapter that establishes the result.
    pub reference_adapter: String,
}

/// Correctness comparison mode.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum OutputContractKind {
    /// Compare ordered structured result values.
    SemanticSequence,
    /// Compare ordered JSON values after validating and removing ANSI SGR escapes.
    #[serde(rename = "colored-semantic-sequence")]
    ColoredSemanticSequence,
    /// Compare exact output bytes.
    RawBytes,
    /// Compare exit behavior only.
    ExitOnly,
}

/// One direct tool/format command adapter.
#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct BenchmarkAdapter {
    /// Stable row adapter ID.
    pub id: String,
    /// Executable role.
    pub tool: BenchmarkTool,
    /// Exact on-disk representation.
    pub input_format: InputFormat,
    /// Whether the parser/execution combination applies.
    pub applicable: bool,
    /// Why this adapter is excluded when it is not applicable.
    #[serde(
        default,
        deserialize_with = "deserialize_unsupported_reason",
        skip_serializing_if = "Option::is_none"
    )]
    pub unsupported_reason: Option<String>,
    /// Tool arguments before the query.
    pub args: Vec<String>,
    /// Tool-specific expression when its language differs from jq syntax.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub query: Option<String>,
    /// Report comparison group membership.
    pub comparison_families: Vec<ComparisonFamily>,
}

fn deserialize_unsupported_reason<'de, D>(deserializer: D) -> Result<Option<String>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    String::deserialize(deserializer)
        .map(Some)
        .map_err(|error| serde::de::Error::custom(format!("unsupported_reason: {error}")))
}

/// Benchmark tool.
#[derive(Clone, Copy, Debug, Deserialize, Eq, Ord, PartialEq, PartialOrd, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum BenchmarkTool {
    /// jq.
    Jq,
    /// yq.
    Yq,
    /// tq.
    Tq,
}

/// Input representation.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum InputFormat {
    /// JSON.
    Json,
    /// YAML.
    Yaml,
    /// TOON.
    Toon,
    /// RFC 7464 JSON Text Sequences.
    #[serde(rename = "json-seq")]
    JsonSequence,
    /// Header-based CSV row Documents.
    Csv,
    /// Header-based TSV row Documents.
    Tsv,
}

/// Report comparison family.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum ComparisonFamily {
    /// Identical format across tools.
    SameFormat,
    /// Each tool's native format.
    NativeFormat,
    /// tq parser-to-parser view.
    ParserSpecific,
}

/// Loaded sorted benchmark manifest.
#[derive(Clone, Debug)]
pub struct BenchmarkCatalog {
    /// Workloads sorted by ID.
    pub cases: Vec<BenchmarkCase>,
}

/// Benchmark manifest loading failures.
#[derive(Debug, Error)]
pub enum BenchmarkCatalogError {
    /// Filesystem failure.
    #[error("benchmark catalog I/O failed: {0}")]
    Io(#[from] io::Error),
    /// Invalid JSONL line.
    #[error("invalid benchmark case at {path}:{line}: {source}")]
    Json {
        /// Source path.
        path: String,
        /// One-based line.
        line: usize,
        /// JSON failure.
        source: serde_json::Error,
    },
    /// Adapter applicability and exclusion reason disagree.
    #[error("invalid benchmark adapter {adapter_id} at {path}:{line}: {message}")]
    InvalidAdapter {
        /// Source path.
        path: String,
        /// One-based line.
        line: usize,
        /// Adapter with an invalid exclusion reason.
        adapter_id: String,
        /// Violated adapter contract.
        message: &'static str,
    },
    /// The correctness reference does not name an applicable adapter.
    #[error("invalid benchmark reference adapter {adapter_id} at {path}:{line}: {message}")]
    InvalidReferenceAdapter {
        /// Source path.
        path: String,
        /// One-based line.
        line: usize,
        /// Adapter selected by the correctness contract.
        adapter_id: String,
        /// Violated reference contract.
        message: &'static str,
    },
    /// Duplicate ID.
    #[error("duplicate benchmark case ID: {0}")]
    DuplicateId(String),
}

/// Loads sorted JSONL benchmark cases.
///
/// # Errors
///
/// Returns I/O and duplicate-ID errors, or source-positioned JSON and adapter errors.
pub fn load_benchmark_catalog(directory: &Path) -> Result<BenchmarkCatalog, BenchmarkCatalogError> {
    let mut paths = fs::read_dir(directory)?
        .map(|entry| entry.map(|value| value.path()))
        .collect::<Result<Vec<_>, _>>()?;
    paths.retain(|path| {
        path.extension()
            .is_some_and(|extension| extension == "jsonl")
    });
    paths.sort();
    let mut ids = std::collections::BTreeSet::new();
    let mut cases = Vec::new();
    for path in paths {
        for (line_number, line) in (1_usize..).zip(fs::read(&path)?.split(|byte| *byte == b'\n')) {
            if line.iter().all(u8::is_ascii_whitespace) {
                continue;
            }
            let case: BenchmarkCase =
                serde_json::from_slice(line).map_err(|source| BenchmarkCatalogError::Json {
                    path: path.display().to_string(),
                    line: line_number,
                    source,
                })?;
            for adapter in &case.adapters {
                let message = match (adapter.applicable, adapter.unsupported_reason.as_deref()) {
                    (true, Some(_)) => Some("applicable adapters must omit unsupported_reason"),
                    (false, reason) if reason.is_none_or(|reason| reason.trim().is_empty()) => {
                        Some("inapplicable adapters require a nonempty unsupported_reason")
                    }
                    _ => None,
                };
                if let Some(message) = message {
                    return Err(BenchmarkCatalogError::InvalidAdapter {
                        path: path.display().to_string(),
                        line: line_number,
                        adapter_id: adapter.id.clone(),
                        message,
                    });
                }
            }
            let reference_error = match case
                .adapters
                .iter()
                .find(|adapter| adapter.id == case.output_contract.reference_adapter)
            {
                None => Some("output_contract.reference_adapter must name an existing adapter"),
                Some(adapter) if !adapter.applicable => {
                    Some("output_contract.reference_adapter must name an applicable adapter")
                }
                Some(_) => None,
            };
            if let Some(message) = reference_error {
                return Err(BenchmarkCatalogError::InvalidReferenceAdapter {
                    path: path.display().to_string(),
                    line: line_number,
                    adapter_id: case.output_contract.reference_adapter.clone(),
                    message,
                });
            }
            if !ids.insert(case.id.clone()) {
                return Err(BenchmarkCatalogError::DuplicateId(case.id));
            }
            cases.push(case);
        }
    }
    cases.sort_by(|left, right| left.id.cmp(&right.id));
    Ok(BenchmarkCatalog { cases })
}
