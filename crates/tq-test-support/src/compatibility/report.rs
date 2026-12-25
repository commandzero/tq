//! Stable compatibility campaign reports.

use std::{collections::BTreeMap, fmt::Write as _};

use serde::{Deserialize, Serialize};
use serde_json::Value;
use tq_formats::NativeFormat;

use super::{
    ErrorClass, ExecutionMode, FixtureFormat, ProcessStatus, ToolIdentity, ToolKind, TqContract,
};
use crate::corpus::ArtifactIdentity;

/// Report schema version.
pub const REPORT_SCHEMA_VERSION: u32 = 1;

/// Complete machine-readable campaign report.
#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct CompatibilityReport {
    /// Report schema version.
    pub schema_version: u32,
    /// Smoke or full campaign profile.
    pub profile: String,
    /// Compatibility catalog identity.
    pub corpus: ArtifactIdentity,
    /// Discovered executable identities.
    pub tools: Vec<ToolIdentity>,
    /// Reference stream configuration; absent in historical reports.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reference_execution: Option<ReferenceExecution>,
    /// Per-case observations.
    pub cases: Vec<CaseReport>,
    /// Aggregate capability coverage.
    pub coverage: BTreeMap<String, CoverageCount>,
    /// Generated tq disposition for every capability tag.
    #[serde(default)]
    pub capability_matrix: BTreeMap<String, CapabilityDisposition>,
    /// Aggregate counts from the generated capability matrix.
    #[serde(default)]
    pub capability_counts: CapabilityCounts,
    /// Final campaign result.
    pub final_status: FinalStatus,
}

/// Platform-specific jq invocation configuration, separate from binary identity.
#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct ReferenceExecution {
    /// Host architecture and OS.
    pub target: String,
    /// Options prepended only to structured-input semantic/error and compact
    /// program invocations. Raw-input programs and raw/exit-status CLI contracts
    /// retain authored arguments; all captured bytes remain verbatim.
    pub jq_structured_program_prefix_args: Vec<String>,
}

impl ReferenceExecution {
    pub(crate) fn for_host() -> Self {
        Self {
            target: super::manual_host_target(),
            jq_structured_program_prefix_args: if cfg!(windows) {
                vec!["--binary".to_owned()]
            } else {
                Vec::new()
            },
        }
    }
}

/// tq implementation disposition for a capability tag.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum CapabilityDisposition {
    /// Every applicable MVP case executes and has no jq-target difference.
    Supported,
    /// Some applicable MVP cases execute while others remain unsupported.
    Partial,
    /// An executed tq case differs from jq or violates its declared error contract.
    Divergent,
    /// MVP cases exist but none are supported by tq.
    Unsupported,
    /// Every case for this capability is intentionally deferred.
    Deferred,
    /// tq was unavailable, so support was not observed.
    Untested,
}

/// Counts of capability tags by tq disposition.
#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
pub struct CapabilityCounts {
    /// Fully supported capability tags.
    pub supported: usize,
    /// Partially supported capability tags.
    pub partial: usize,
    /// Capability tags with an observed jq-target divergence.
    pub divergent: usize,
    /// Unsupported MVP capability tags.
    pub unsupported: usize,
    /// Intentionally deferred capability tags.
    pub deferred: usize,
    /// Capability tags not exercised with tq available.
    pub untested: usize,
}

impl CapabilityCounts {
    #[allow(
        clippy::arithmetic_side_effects,
        reason = "The caller counts at most one disposition per entry in the allocated capability table."
    )]
    pub(crate) fn record(&mut self, disposition: CapabilityDisposition) {
        match disposition {
            CapabilityDisposition::Supported => self.supported += 1,
            CapabilityDisposition::Partial => self.partial += 1,
            CapabilityDisposition::Divergent => self.divergent += 1,
            CapabilityDisposition::Unsupported => self.unsupported += 1,
            CapabilityDisposition::Deferred => self.deferred += 1,
            CapabilityDisposition::Untested => self.untested += 1,
        }
    }
}

/// One logical case across tools.
#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct CaseReport {
    /// Stable case ID.
    pub id: String,
    /// Capability tags.
    pub capabilities: Vec<String>,
    /// Tool observations.
    pub observations: Vec<ToolObservation>,
    /// Pairwise semantic differences.
    pub semantic_diffs: Vec<SemanticDiff>,
    /// Declared error-contract failures, independent of reference applicability.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub contract_failures: Vec<ContractFailure>,
    /// Embedded tq observations use this host identity, not the process CLI in `tools`.
    /// Absent for process observations and historical reports.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tq_execution: Option<TqExecutionProvenance>,
}

/// Explicit embedded interface and the executable actually hosting it.
#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct TqExecutionProvenance {
    /// Selected embedded capability-denial mode.
    pub mode: ExecutionMode,
    /// Exact canonical path, executable hash, byte count, and version.
    pub host: ToolIdentity,
}

/// One observed execution that did not satisfy its declared error contract.
#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct ContractFailure {
    /// Tool whose observation violated the contract.
    pub tool: ToolKind,
    /// Physical input representation.
    pub input_format: Option<FixtureFormat>,
    /// Stable explanation, without captured input or ambient data.
    pub summary: String,
}

/// Execution, skip, or harness failure for one tool.
#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct ToolObservation {
    /// Tool role.
    pub tool: ToolKind,
    /// Physical input representation used for this observation.
    #[serde(default)]
    pub input_format: Option<FixtureFormat>,
    /// Observation state.
    pub state: ObservationState,
    /// Ordered structured values.
    pub results: Vec<Value>,
    /// Exact stdout bytes encoded as lowercase hexadecimal.
    pub stdout_hex: Option<String>,
    /// Exact raw bytes encoded as lowercase hexadecimal.
    pub raw_stdout_hex: Option<String>,
    /// Lossless stderr bytes encoded as lowercase hexadecimal.
    pub stderr_hex: Option<String>,
    /// Process status.
    pub process_status: Option<ProcessStatus>,
    /// Exit code.
    pub exit_code: Option<i32>,
    /// Stable error class.
    pub error_class: Option<ErrorClass>,
    /// Wall time in microseconds.
    pub wall_time_micros: Option<u128>,
    /// Adapter or harness explanation.
    pub note: Option<String>,
}

/// Observation disposition.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum ObservationState {
    /// Tool ran and produced a normalized observation.
    Executed,
    /// Adapter declares the case inapplicable.
    Unsupported,
    /// Executable was not available.
    Unavailable,
    /// Harness or normalization failed.
    HarnessError,
}

/// A semantic mismatch between two executed tools.
#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct SemanticDiff {
    /// Left tool.
    pub left: ToolKind,
    /// Left input representation.
    #[serde(default)]
    pub left_format: Option<FixtureFormat>,
    /// Right tool.
    pub right: ToolKind,
    /// Right input representation.
    #[serde(default)]
    pub right_format: Option<FixtureFormat>,
    /// Compact mismatch explanation.
    pub summary: String,
}

/// Per-capability counts.
#[derive(Clone, Debug, Default, Deserialize, Serialize)]
pub struct CoverageCount {
    /// Logical cases carrying this capability.
    pub cases: usize,
    /// Tool observations executed.
    pub executed: usize,
    /// Unsupported or unavailable observations.
    pub skipped: usize,
    /// Harness failures.
    pub harness_errors: usize,
}

/// Overall campaign status.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum FinalStatus {
    /// Campaign ran without harness errors or semantic differences.
    Passed,
    /// Campaign ran successfully and recorded reference differences.
    ObservedDifferences,
    /// Harness failures or declared-error-contract violations prevent acceptance.
    Failed,
}

impl CompatibilityReport {
    /// Renders a concise stable human report.
    #[must_use]
    pub fn render_human(&self) -> String {
        let executed = self
            .cases
            .iter()
            .flat_map(|case| &case.observations)
            .filter(|observation| observation.state == ObservationState::Executed)
            .count();
        let differences = self
            .cases
            .iter()
            .map(|case| case.semantic_diffs.len())
            .sum::<usize>();
        let mut output = format!(
            "compatibility {}: {:?}\ncases: {}  observations: {}  differences: {}\n",
            self.profile,
            self.final_status,
            self.cases.len(),
            executed,
            differences
        );
        if let Some(reference) = &self.reference_execution {
            #[allow(clippy::expect_used, reason = "The formatters only write primitive fields into a String, whose fmt::Write implementation cannot fail.")]
            writeln!(output, "jq reference ({}): structured-program prefix args {:?}; raw input and raw CLI arguments unchanged; captured bytes verbatim", reference.target, reference.jq_structured_program_prefix_args)
                .expect("write reference execution configuration");
        }
        for case in self.cases.iter().filter(|case| {
            !case.semantic_diffs.is_empty()
                || !case.contract_failures.is_empty()
                || case
                    .observations
                    .iter()
                    .any(|observation| observation.state == ObservationState::HarnessError)
        }) {
            #[allow(
                clippy::expect_used,
                reason = "The formatters only write primitive fields into a String, whose fmt::Write implementation cannot fail."
            )]
            writeln!(output, "- {}", case.id).expect("write report to string");
            for difference in &case.semantic_diffs {
                #[allow(
                    clippy::expect_used,
                    reason = "The formatters only write primitive fields into a String, whose fmt::Write implementation cannot fail."
                )]
                writeln!(
                    output,
                    "  {:?}/{} vs {:?}/{}: {}",
                    difference.left,
                    format_name(difference.left_format),
                    difference.right,
                    format_name(difference.right_format),
                    difference.summary
                )
                .expect("write report to string");
            }
            for failure in &case.contract_failures {
                #[allow(
                    clippy::expect_used,
                    reason = "The formatters only write primitive fields into a String, whose fmt::Write implementation cannot fail."
                )]
                writeln!(
                    output,
                    "  {:?}/{}: {}",
                    failure.tool,
                    format_name(failure.input_format),
                    failure.summary
                )
                .expect("write contract failure");
            }
            for observation in case
                .observations
                .iter()
                .filter(|value| value.state == ObservationState::HarnessError)
            {
                #[allow(
                    clippy::expect_used,
                    reason = "The formatters only write primitive fields into a String, whose fmt::Write implementation cannot fail."
                )]
                writeln!(
                    output,
                    "  {:?}/{}: {}",
                    observation.tool,
                    format_name(observation.input_format),
                    observation.note.as_deref().unwrap_or("harness error")
                )
                .expect("write report to string");
            }
        }
        output
    }
}

fn format_name(format: Option<FixtureFormat>) -> &'static str {
    match format {
        Some(FixtureFormat::Json) => "json",
        Some(FixtureFormat::Yaml) => "yaml",
        Some(FixtureFormat::Toon) => "toon",
        Some(FixtureFormat::Raw) => "raw",
        Some(FixtureFormat::None) => "none",
        None => "unspecified",
    }
}

/// Lowercase hexadecimal encoding used to preserve arbitrary report bytes.
#[must_use]
pub fn encode_hex(bytes: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut encoded = String::with_capacity(bytes.len());
    #[allow(
        clippy::indexing_slicing,
        reason = "Each nibble is in 0..16 and the hexadecimal alphabet contains sixteen bytes."
    )]
    for byte in bytes {
        encoded.push(char::from(HEX[usize::from(byte >> 4)]));
        encoded.push(char::from(HEX[usize::from(byte & 0x0f)]));
    }
    encoded
}

/// Checks one of the fixed tq-native identity contracts against an observation.
/// Stderr comparison is enforced separately when the case requests it.
#[must_use]
pub fn tq_contract_matches(contract: TqContract, observation: &ToolObservation) -> bool {
    let Some(stdout_hex) = observation.raw_stdout_hex.as_deref() else {
        return false;
    };
    let Some(stdout) = decode_hex(stdout_hex) else {
        return false;
    };
    let prefix: Option<&[u8]> = match contract {
        TqContract::Version => Some(b"tq "),
        TqContract::BuildConfiguration | TqContract::Help => None,
    };
    let needles: Vec<Vec<u8>> = match contract {
        TqContract::Version => vec![b"jq target 1.8.x".to_vec()],
        TqContract::BuildConfiguration => {
            vec![
                b"target=".to_vec(),
                b"formats=toon".to_vec(),
                b"jq-target=1.8.x".to_vec(),
            ]
        }
        TqContract::Help => {
            let names = NativeFormat::ALL
                .into_iter()
                .map(|format| format.descriptor().name)
                .collect::<Vec<_>>();
            let inputs = names.join("|");
            let outputs = NativeFormat::ALL
                .into_iter()
                .filter_map(|format| {
                    let descriptor = format.descriptor();
                    descriptor.output.map(|_| descriptor.name)
                })
                .collect::<Vec<_>>()
                .join("|");
            let mut needles = [
                &b"Usage: tq"[..],
                &b"-i, --input-format FORMAT"[..],
                &b"-o, --output-format FORMAT"[..],
                &b"-n, --null-input"[..],
                &b"-R, --raw-input"[..],
                &b"-s, --slurp"[..],
                &b"-c, --compact-output"[..],
                &b"-r, --raw-output"[..],
                &b"--raw-output0"[..],
                &b"-j, --join-output"[..],
                &b"-a, --ascii-output"[..],
                &b"-S, --sort-keys"[..],
                &b"-C, --color-output"[..],
                &b"-M, --monochrome-output"[..],
                &b"--tab"[..],
                &b"--indent N"[..],
                &b"--unbuffered"[..],
                &b"--allow-environment"[..],
                &b"--allow-platform"[..],
                &b"--stream"[..],
                &b"--stream-errors"[..],
                &b"-x, --proxy-on-error"[..],
                &b"--seq"[..],
                &b"-f, --from-file FILE"[..],
                &b"-L, --library-path DIR"[..],
                &b"--arg NAME VALUE"[..],
                &b"--argjson NAME JSON"[..],
                &b"--argtoon NAME TOON"[..],
                &b"--slurpfile NAME FILE"[..],
                &b"--rawfile NAME FILE"[..],
                &b"--args"[..],
                &b"--jsonargs"[..],
                &b"-e, --exit-status"[..],
                &b"-b, --binary"[..],
                &b"-V, --version"[..],
                &b"--build-configuration"[..],
                &b"--run-tests [FILE]"[..],
                &b"-h, --help"[..],
                &b"select TOON"[..],
                &b"emit compact JSON"[..],
            ]
            .into_iter()
            .map(<[u8]>::to_vec)
            .collect::<Vec<_>>();
            needles
                .push(format!("tq - jq-compatible queries over {}", names.join(", ")).into_bytes());
            needles.push(format!("Formats: -i, --input-format auto|{inputs}").into_bytes());
            needles.push(format!("-o, --output-format {outputs}").into_bytes());
            needles
        }
    };
    observation.state == ObservationState::Executed
        && observation.process_status == Some(ProcessStatus::Exited)
        && observation.exit_code == Some(0)
        && prefix.is_none_or(|prefix| stdout.starts_with(prefix))
        && needles.iter().all(|needle| {
            !needle.is_empty() && stdout.windows(needle.len()).any(|window| window == *needle)
        })
}

fn decode_hex(hex: &str) -> Option<Vec<u8>> {
    (0..hex.len())
        .step_by(2)
        .map(|index| u8::from_str_radix(hex.get(index..index.checked_add(2)?)?, 16).ok())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tq_contracts_require_successful_exit_even_with_matching_output() {
        let contracts = [
            (
                TqContract::Version,
                "tq 0.1.0 (jq target 1.8.x)\n".to_owned(),
            ),
            (
                TqContract::BuildConfiguration,
                "target=x\nformats=toon\njq-target=1.8.x\n".to_owned(),
            ),
            (TqContract::Help, help_output()),
        ];

        for (contract, stdout) in contracts {
            let mut observation = matching_observation(&stdout, 0);
            assert!(
                tq_contract_matches(contract, &observation),
                "valid {contract:?} output should match"
            );
            observation.exit_code = Some(1);
            assert!(
                !tq_contract_matches(contract, &observation),
                "{contract:?} output must not match after a nonzero exit"
            );
        }
    }

    fn matching_observation(stdout: &str, exit_code: i32) -> ToolObservation {
        ToolObservation {
            tool: ToolKind::Tq,
            input_format: None,
            state: ObservationState::Executed,
            results: Vec::new(),
            stdout_hex: Some(encode_hex(stdout.as_bytes())),
            raw_stdout_hex: Some(encode_hex(stdout.as_bytes())),
            stderr_hex: None,
            process_status: Some(ProcessStatus::Exited),
            exit_code: Some(exit_code),
            error_class: None,
            wall_time_micros: None,
            note: None,
        }
    }

    fn help_output() -> String {
        let names = NativeFormat::ALL
            .into_iter()
            .map(|format| format.descriptor().name)
            .collect::<Vec<_>>();
        let inputs = names.join("|");
        let outputs = NativeFormat::ALL
            .into_iter()
            .filter_map(|format| format.descriptor().output.map(|_| format.descriptor().name))
            .collect::<Vec<_>>()
            .join("|");
        let options = [
            "Usage: tq",
            "-i, --input-format FORMAT",
            "-o, --output-format FORMAT",
            "-n, --null-input",
            "-R, --raw-input",
            "-s, --slurp",
            "-c, --compact-output",
            "-r, --raw-output",
            "--raw-output0",
            "-j, --join-output",
            "-a, --ascii-output",
            "-S, --sort-keys",
            "-C, --color-output",
            "-M, --monochrome-output",
            "--tab",
            "--indent N",
            "--unbuffered",
            "--allow-environment",
            "--allow-platform",
            "--stream",
            "--stream-errors",
            "-x, --proxy-on-error",
            "--seq",
            "-f, --from-file FILE",
            "-L, --library-path DIR",
            "--arg NAME VALUE",
            "--argjson NAME JSON",
            "--argtoon NAME TOON",
            "--slurpfile NAME FILE",
            "--rawfile NAME FILE",
            "--args",
            "--jsonargs",
            "-e, --exit-status",
            "-b, --binary",
            "-V, --version",
            "--build-configuration",
            "--run-tests [FILE]",
            "-h, --help",
            "select TOON",
            "emit compact JSON",
        ];
        format!(
            "{}\ntq - jq-compatible queries over {}\nFormats: -i, --input-format auto|{}\n-o, --output-format {}\n",
            options.join("\n"),
            names.join(", "),
            inputs,
            outputs,
        )
    }
}
