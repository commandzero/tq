//! Cross-tool result-sequence and failure normalization.

use serde::{Deserialize, Serialize};
use serde_json::Value;
use thiserror::Error;

use crate::corpus::uniform_object_values;

use super::{ProcessOutcome, ProcessStatus, ToolKind};

/// Stable compatibility error taxonomy.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum ErrorClass {
    /// Invalid command-line usage or option combination.
    CliUsage,
    /// Query parsing, resolution, analysis, or compilation failed.
    QueryCompile,
    /// Structured input could not be decoded.
    InputParse,
    /// Evaluation encountered an invalid type, path, or explicit error.
    RuntimeTypePath,
    /// Evaluation rejected a numeric value outside its portable range.
    RuntimeRange,
    /// Evaluation denied ambient access under the active capability policy.
    RuntimePolicy,
    /// A configured resource limit was exceeded.
    Resource,
    /// Harness wall-time limit was exceeded.
    Timeout,
    /// Process terminated from a signal.
    Signal,
    /// Recognized capability is intentionally unsupported.
    UnsupportedCapability,
    /// Tool output could not satisfy its declared result contract.
    MalformedOutput,
}

/// Metadata retained for intentional normalization boundaries.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum NormalizationNote {
    /// YAML presentation details are outside the ordered JSON-shaped model.
    YamlPresentationNotRetained,
    /// stderr was retained independently and not folded into result data.
    StderrCaptured,
}

/// Normalized cross-tool observation.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct NormalizedObservation {
    /// Ordered zero-or-more structured results.
    pub results: Vec<Value>,
    /// Exact raw bytes for raw-output contracts.
    pub raw_bytes: Option<Vec<u8>>,
    /// Exact stderr bytes.
    pub stderr: Vec<u8>,
    /// Process completion class.
    pub process_status: ProcessStatus,
    /// Exit code, when available.
    pub exit_code: Option<i32>,
    /// Stable classified failure, when one occurred.
    pub error_class: Option<ErrorClass>,
    /// Explicit normalization-boundary notes.
    pub notes: Vec<NormalizationNote>,
}

/// Stable structured-output normalization failures.
#[derive(Debug, Error)]
pub enum NormalizationError {
    /// jq emitted bytes that were not a sequence of JSON texts.
    #[error("malformed jq JSON result sequence: {0}")]
    Jq(String),
    /// yq emitted bytes that were not a sequence of YAML documents.
    #[error("malformed yq YAML result sequence: {0}")]
    Yq(String),
    /// tq output was not a valid TOON Text Sequence.
    #[error("malformed TOON Text Sequence: {0}")]
    ToonSequence(String),
    /// tq output was not a valid standalone TOON document.
    #[error("malformed standalone TOON document: {0}")]
    Toon(String),
}

/// Normalizes zero-or-more jq JSON result texts without sorting.
///
/// # Errors
///
/// Returns a jq normalization error when stdout contains malformed JSON.
pub fn normalize_jq(outcome: &ProcessOutcome) -> Result<NormalizedObservation, NormalizationError> {
    let results = serde_json::Deserializer::from_slice(&outcome.stdout)
        .into_iter::<Value>()
        .collect::<Result<Vec<_>, _>>()
        .map_err(|error| NormalizationError::Jq(error.to_string()))?
        .into_iter()
        .map(canonicalize_numbers)
        .collect();
    Ok(observation(
        ToolKind::Jq,
        outcome,
        results,
        None,
        Vec::new(),
    ))
}

/// Normalizes zero-or-more yq YAML documents into ordered JSON-model values.
///
/// # Errors
///
/// Returns a yq normalization error when stdout contains malformed YAML.
pub fn normalize_yq(outcome: &ProcessOutcome) -> Result<NormalizedObservation, NormalizationError> {
    if outcome.stdout.is_empty() {
        return Ok(observation(
            ToolKind::Yq,
            outcome,
            Vec::new(),
            None,
            vec![NormalizationNote::YamlPresentationNotRetained],
        ));
    }
    // Compatibility and benchmark adapters request compact JSON from yq.
    // Its stdout is a JSON text sequence, just like jq's. Prefer that strict
    // framing so adjacent scalar results cannot collapse into one YAML plain
    // scalar (for example `1\n2\n`). Retain YAML-document decoding for the
    // explicitly exercised YAML presentation boundary.
    if let Ok(results) = serde_json::Deserializer::from_slice(&outcome.stdout)
        .into_iter::<Value>()
        .collect::<Result<Vec<_>, _>>()
    {
        return Ok(observation(
            ToolKind::Yq,
            outcome,
            results.into_iter().map(canonicalize_numbers).collect(),
            None,
            vec![NormalizationNote::YamlPresentationNotRetained],
        ));
    }
    let text = String::from_utf8_lossy(&outcome.stdout);
    let results = yaml_serde::Deserializer::from_str(&text)
        .map(Value::deserialize)
        .collect::<Result<Vec<_>, _>>()
        .map_err(|error| NormalizationError::Yq(error.to_string()))?
        .into_iter()
        .map(canonicalize_numbers)
        .collect();
    Ok(observation(
        ToolKind::Yq,
        outcome,
        results,
        None,
        vec![NormalizationNote::YamlPresentationNotRetained],
    ))
}

/// Normalizes an RS-prefixed, LF-suffixed TOON Text Sequence.
///
/// # Errors
///
/// Returns a framing or TOON decoding error. Empty stdout is zero results.
pub fn normalize_toon_sequence(
    outcome: &ProcessOutcome,
) -> Result<NormalizedObservation, NormalizationError> {
    let complete_stdout =
        if outcome.exit_code.is_some_and(|code| code != 0) && !outcome.stdout.ends_with(b"\n") {
            outcome
                .stdout
                .iter()
                .rposition(|byte| *byte == b'\n')
                .and_then(|index| outcome.stdout.get(..=index))
                .unwrap_or_default()
        } else {
            outcome.stdout.as_slice()
        };
    let results = tq_formats::decode_toon_sequence(
        complete_stdout,
        "<tq-compatibility-output>",
        tq_toon::DecoderConfig::default(),
    )
    .map_err(|error| NormalizationError::ToonSequence(error.to_string()))?
    .into_iter()
    .map(|document| {
        document
            .value
            .to_json()
            .map(canonicalize_numbers)
            .map_err(|error| NormalizationError::ToonSequence(error.to_string()))
    })
    .collect::<Result<Vec<_>, _>>()?;
    Ok(observation(
        ToolKind::Tq,
        outcome,
        results,
        None,
        Vec::new(),
    ))
}

/// Normalizes one standalone TOON document, or zero output from a tq process.
/// Empty stdout is retained as zero normalized results. The comparison layer
/// uses the independently captured JSON results to preserve TOON's empty
/// object encoding when its LF-terminated empty object was actually emitted.
///
/// # Errors
///
/// Returns a TOON decoding error when non-empty stdout is not one document.
pub fn normalize_toon_document(
    outcome: &ProcessOutcome,
) -> Result<NormalizedObservation, NormalizationError> {
    if outcome.stdout.is_empty() {
        return Ok(observation(
            ToolKind::Tq,
            outcome,
            Vec::new(),
            None,
            Vec::new(),
        ));
    }
    let results = tq_formats::decode_toon(
        &outcome.stdout,
        "<tq-compatibility-output>",
        tq_toon::DecoderConfig::default(),
    )
    .map_err(|error| NormalizationError::Toon(error.to_string()))?
    .into_iter()
    .map(|document| {
        document
            .value
            .to_json()
            .map(canonicalize_numbers)
            .map_err(|error| NormalizationError::Toon(error.to_string()))
    })
    .collect::<Result<Vec<_>, _>>()?;
    Ok(observation(
        ToolKind::Tq,
        outcome,
        results,
        None,
        Vec::new(),
    ))
}

/// Uses independently observed JSON values to resolve TOON result boundaries.
/// Every result must end with LF and every captured byte must be consumed.
#[must_use]
pub fn toon_values_match(stdout: &[u8], expected: &[Value]) -> bool {
    if stdout.is_empty() {
        return expected.is_empty();
    }
    let mut start = 0;
    for expected_value in expected {
        let end = stdout
            .split_at(start)
            .1
            .iter()
            .enumerate()
            .filter(|(_, byte)| **byte == b'\n')
            .filter_map(|(offset, _)| start.checked_add(offset)?.checked_add(1))
            .find(|end| {
                tq_formats::decode_toon(
                    stdout.split_at(*end).0.split_at(start).1,
                    "<tq-result>",
                    tq_toon::DecoderConfig::default(),
                )
                .is_ok_and(|documents| {
                    let [document] = documents.as_slice() else {
                        return false;
                    };
                    document
                        .value
                        .to_json()
                        .is_ok_and(|actual| toon_value_equal(expected_value, &actual, false, true))
                })
            });
        let Some(end) = end else {
            return false;
        };
        start = end;
    }
    start == stdout.len()
}

fn toon_value_equal(
    expected: &Value,
    actual: &Value,
    header_order_allowed: bool,
    layout_allowed: bool,
) -> bool {
    match (expected, actual) {
        (Value::Null, Value::Null) => true,
        (Value::Bool(left), Value::Bool(right)) => left == right,
        (Value::String(left), Value::String(right)) => left == right,
        (Value::Number(left), Value::Number(right)) => {
            match (
                crate::benchmark::canonical_number(&left.to_string()),
                crate::benchmark::canonical_number(&right.to_string()),
            ) {
                (Ok(left), Ok(right)) => left == right,
                _ => false,
            }
        }
        (Value::Array(left), Value::Array(right)) => {
            if left.len() != right.len() {
                return false;
            }
            let table_rows = layout_allowed
                && uniform_object_values(left.iter())
                && uniform_object_values(right.iter());
            left.iter()
                .zip(right)
                .all(|(left, right)| toon_value_equal(left, right, table_rows, false))
        }
        (Value::Object(left), Value::Object(right)) => {
            let keys_match = if header_order_allowed {
                left.len() == right.len() && left.keys().all(|key| right.contains_key(key))
            } else {
                left.keys().eq(right.keys())
            };
            if left.len() != right.len() || !keys_match {
                return false;
            }
            let keyed_rows = layout_allowed
                && left.len() >= 2
                && uniform_object_values(left.values())
                && uniform_object_values(right.values());
            left.iter().all(|(key, value)| {
                toon_value_equal(value, &right[key], header_order_allowed || keyed_rows, true)
            })
        }
        _ => false,
    }
}

/// Matches one unframed TOON document against the companion JSON value.
///
/// Unlike a normal TOON stream, an unframed document has no required trailing
/// LF. The encoder also represents one empty object with zero bytes, so that
/// representation is accepted only when the companion proves exactly one
/// empty-object result.
#[must_use]
pub(crate) fn toon_unframed_value_match(stdout: &[u8], expected: &[Value]) -> bool {
    let [expected] = expected else {
        return false;
    };
    if stdout.is_empty() {
        return *expected == serde_json::json!({});
    }
    tq_formats::decode_toon(
        stdout,
        "<tq-unframed-result>",
        tq_toon::DecoderConfig::default(),
    )
    .is_ok_and(|documents| {
        let [document] = documents.as_slice() else {
            return false;
        };
        document
            .value
            .to_json()
            .ok()
            .map(canonicalize_numbers)
            .is_some_and(|actual| toon_value_equal(expected, &actual, false, true))
    })
}

/// Preserves exact stdout bytes for a raw-output contract.
#[must_use]
pub fn normalize_raw(tool: ToolKind, outcome: &ProcessOutcome) -> NormalizedObservation {
    observation(
        tool,
        outcome,
        Vec::new(),
        Some(outcome.stdout.clone()),
        Vec::new(),
    )
}

/// Classifies process failures without changing their captured bytes.
#[must_use]
pub fn classify_process(tool: ToolKind, outcome: &ProcessOutcome) -> Option<ErrorClass> {
    match outcome.status {
        ProcessStatus::TimedOut => return Some(ErrorClass::Timeout),
        ProcessStatus::Signaled => return Some(ErrorClass::Signal),
        ProcessStatus::Exited => {}
    }
    let code = outcome.exit_code.unwrap_or(1);
    if code == 0 {
        return None;
    }
    let stderr = String::from_utf8_lossy(&outcome.stderr).to_ascii_lowercase();
    let unsupported = stderr.contains("unsupported")
        || stderr.contains("not supported")
        || stderr.contains("not implemented");
    if code == 2 && matches!(tool, ToolKind::Jq | ToolKind::Yq | ToolKind::Tq) {
        if tool == ToolKind::Tq
            && unsupported
            && (stderr.contains("bytecode operation is not executable")
                || stderr.contains("unsupported mode:"))
        {
            return Some(ErrorClass::UnsupportedCapability);
        }
        return Some(ErrorClass::CliUsage);
    }
    if unsupported {
        return Some(ErrorClass::UnsupportedCapability);
    }
    if stderr.contains("resource")
        || stderr.contains("memory limit")
        || stderr.contains("step limit")
    {
        return Some(ErrorClass::Resource);
    }
    if stderr.contains("numeric range error") {
        return Some(ErrorClass::RuntimeRange);
    }
    if stderr.contains("capability policy") {
        return Some(ErrorClass::RuntimePolicy);
    }
    if stderr.contains("parse error") && (tool == ToolKind::Jq || stderr.contains("input")) {
        return Some(ErrorClass::InputParse);
    }
    if tool == ToolKind::Tq
        && (stderr.contains(" input rejected")
            || stderr.contains("input rejected")
            || stderr.contains("input i/o")
            || stderr.contains("input resource"))
    {
        return Some(ErrorClass::InputParse);
    }
    if stderr.contains("compile error") || stderr.contains("syntax error") {
        return Some(ErrorClass::QueryCompile);
    }
    if stderr.contains("cannot index")
        || stderr.contains("type error")
        || stderr.contains("runtime error")
        || tool == ToolKind::Jq
            && stderr
                .lines()
                .any(|line| line.starts_with("jq: error (at "))
    {
        return Some(ErrorClass::RuntimeTypePath);
    }
    match (tool, code) {
        (ToolKind::Jq, 2 | 4) | (ToolKind::Yq | ToolKind::Tq, 2) | (ToolKind::Tq, 4) => {
            Some(ErrorClass::CliUsage)
        }
        (ToolKind::Jq | ToolKind::Tq, 3) => Some(ErrorClass::QueryCompile),
        _ => Some(ErrorClass::RuntimeTypePath),
    }
}

fn canonicalize_numbers(value: Value) -> Value {
    match value {
        Value::Number(number) => tq_core::Number::canonicalize_literal_numeric(&number.to_string())
            .ok()
            .and_then(|number| number.parse().ok())
            .map(Value::Number)
            .unwrap_or(Value::Number(number)),
        Value::Array(values) => {
            Value::Array(values.into_iter().map(canonicalize_numbers).collect())
        }
        Value::Object(values) => Value::Object(
            values
                .into_iter()
                .map(|(key, value)| (key, canonicalize_numbers(value)))
                .collect(),
        ),
        other => other,
    }
}

fn observation(
    tool: ToolKind,
    outcome: &ProcessOutcome,
    results: Vec<Value>,
    raw_bytes: Option<Vec<u8>>,
    mut notes: Vec<NormalizationNote>,
) -> NormalizedObservation {
    if !outcome.stderr.is_empty() {
        notes.push(NormalizationNote::StderrCaptured);
    }
    NormalizedObservation {
        results,
        raw_bytes,
        stderr: outcome.stderr.clone(),
        process_status: outcome.status,
        exit_code: outcome.exit_code,
        error_class: classify_process(tool, outcome),
        notes,
    }
}

#[cfg(test)]
mod tests {
    use super::{
        ProcessOutcome, ProcessStatus, normalize_toon_document, normalize_toon_sequence,
        toon_unframed_value_match, toon_values_match,
    };

    fn outcome(stdout: &[u8]) -> ProcessOutcome {
        ProcessOutcome {
            status: ProcessStatus::Exited,
            exit_code: Some(0),
            signal: None,
            stdout: stdout.to_vec(),
            stderr: Vec::new(),
            wall_time_micros: 1,
            recorded_command: Vec::new(),
        }
    }

    #[test]
    fn ordinary_toon_results_use_expected_boundaries_and_preserve_all_bytes() {
        let values = vec![serde_json::json!({"a": 1}), serde_json::json!({"b": 2})];
        assert!(super::toon_values_match(b"a: 1\nb: 2\n", &values));
        assert!(!super::toon_values_match(b"a: 1\nb: 2", &values));
        assert!(!super::toon_values_match(b"a: 1\nb: 2\n3\n", &values));
        assert!(super::toon_values_match(b"", &[]));
        assert!(!super::toon_values_match(b"", &[serde_json::json!({})]));
        assert!(!super::toon_values_match(b"\n", &[]));
        assert!(super::toon_values_match(b"\n", &[serde_json::json!({})]));
        assert!(super::toon_values_match(
            b"0\n1e3\n",
            &[serde_json::json!(0), serde_json::json!(1000)]
        ));
    }

    #[test]
    fn default_toon_boundaries_cover_empty_keyed_nested_and_string_values() {
        let values = [
            serde_json::json!([]),
            serde_json::json!({"users":{"alice":{"id":1,"profile":{"name":"A","active":true}},"bob":{"id":2,"profile":{"name":"B","active":false}}}}),
            serde_json::json!({"rows":[{"id":1,"meta":{"left":"x","right":"y"}},{"id":2,"meta":{"left":"u","right":"v"}}]}),
            serde_json::json!("001"),
            serde_json::json!({}),
        ];
        let stdout = b"[]\nusers[2:]{profile{active,name},id}:\n  alice: true,A,1\n  bob: false,B,2\nrows[2]{meta{right,left},id}:\n  y,x,1\n  v,u,2\n\"001\"\n\n";
        assert!(toon_values_match(stdout, &values));
        assert!(toon_values_match(b"", &[]));
        assert!(toon_values_match(b"[]\n", &[serde_json::json!([])]));
        assert!(toon_values_match(b"\"001\"\n", &[serde_json::json!("001")]));
        assert!(!toon_values_match(stdout, &values[..values.len() - 1]));
        assert!(!toon_values_match(
            b"[]\nmalformed[2]{id}:\n  1",
            &[
                serde_json::json!([]),
                serde_json::json!({"malformed":[{"id":1}]})
            ]
        ));
        assert!(!toon_values_match(
            b"[]\ntrailing malformed bytes\n",
            &[serde_json::json!([])]
        ));

        let keyed = normalize_toon_document(&outcome(
            b"users[2:]{profile{active,name},id}:\n  alice: true,A,1\n  bob: false,B,2",
        ))
        .unwrap();
        assert_eq!(
            keyed.results,
            [
                serde_json::json!({"users":{"alice":{"id":1,"profile":{"name":"A","active":true}},"bob":{"id":2,"profile":{"name":"B","active":false}}}})
            ]
        );
        assert_eq!(
            normalize_toon_document(&outcome(b"[]")).unwrap().results,
            [serde_json::json!([])]
        );
        assert!(normalize_toon_document(&outcome(b"[]\ntrailing")).is_err());
        assert!(!super::toon_value_equal(
            &serde_json::json!({"left":1,"right":2}),
            &serde_json::json!({"right":2,"left":1}),
            false,
            true,
        ));
        assert!(!toon_values_match(
            b"outer:\n  right: 2\n  left: 1\n",
            &[serde_json::json!({"outer":{"left":1,"right":2}})]
        ));
        assert!(!super::toon_value_equal(
            &serde_json::json!([{"a":[],"b":1}]),
            &serde_json::json!([{"b":1,"a":[]}]),
            false,
            true,
        ));
        assert!(!super::toon_value_equal(
            &serde_json::json!([[{"a":1,"b":2},{"a":3,"b":4}]]),
            &serde_json::json!([[{"b":2,"a":1},{"b":4,"a":3}]]),
            false,
            true,
        ));
        assert!(!super::toon_value_equal(
            &serde_json::json!([{"x":{"a":1,"b":2},"y":{"a":3,"b":4}},{}]),
            &serde_json::json!([{"x":{"b":2,"a":1},"y":{"b":4,"a":3}},{}]),
            false,
            true,
        ));
        assert!(super::toon_value_equal(
            &serde_json::json!([{"a":1,"b":2},{"a":3,"b":4}]),
            &serde_json::json!([{"b":2,"a":1},{"b":4,"a":3}]),
            false,
            true,
        ));
        assert!(super::toon_value_equal(
            &serde_json::json!({"x":{"a":1,"b":2},"y":{"a":3,"b":4}}),
            &serde_json::json!({"x":{"b":2,"a":1},"y":{"b":4,"a":3}}),
            false,
            true,
        ));
        assert!(!toon_values_match(
            b"left: 1\nright: 2\n",
            &[serde_json::json!({"right":2,"left":1})]
        ));
        assert!(!toon_values_match(b"1\n", &[serde_json::json!("1")]));
    }

    #[test]
    fn unframed_toon_matching_requires_one_value_and_allows_no_lf() {
        assert!(toon_unframed_value_match(b"1", &[serde_json::json!(1)]));
        assert!(toon_unframed_value_match(b"", &[serde_json::json!({})]));
        assert!(!toon_unframed_value_match(b"", &[]));
        assert!(!toon_unframed_value_match(
            b"1",
            &[serde_json::json!(1), serde_json::json!(2)]
        ));
        assert!(!toon_unframed_value_match(b"1\n2", &[serde_json::json!(1)]));
        assert!(!super::toon_values_match(b"1", &[serde_json::json!(1)]));
    }

    #[test]
    fn failed_tq_process_ignores_only_its_incomplete_final_frame() {
        let outcome = ProcessOutcome {
            status: ProcessStatus::Exited,
            exit_code: Some(5),
            signal: None,
            stdout: b"\x1e1\n\x1e".to_vec(),
            stderr: b"tq: JSON input rejected".to_vec(),
            wall_time_micros: 1,
            recorded_command: Vec::new(),
        };

        let normalized = normalize_toon_sequence(&outcome).unwrap();
        assert_eq!(normalized.results, [serde_json::json!(1)]);
        assert!(normalized.error_class.is_some());
    }

    #[test]
    fn successful_tq_process_rejects_an_incomplete_final_frame() {
        let outcome = ProcessOutcome {
            status: ProcessStatus::Exited,
            exit_code: Some(0),
            signal: None,
            stdout: b"\x1e".to_vec(),
            stderr: Vec::new(),
            wall_time_micros: 1,
            recorded_command: Vec::new(),
        };

        assert!(normalize_toon_sequence(&outcome).is_err());
    }

    #[test]
    fn successful_empty_toon_sequence_has_no_results() {
        let outcome = ProcessOutcome {
            status: ProcessStatus::Exited,
            exit_code: Some(0),
            signal: None,
            stdout: Vec::new(),
            stderr: Vec::new(),
            wall_time_micros: 1,
            recorded_command: Vec::new(),
        };

        let normalized = normalize_toon_sequence(&outcome).unwrap();
        assert_eq!(normalized.results, <[serde_json::Value; 0]>::default());
    }

    #[test]
    fn standalone_toon_output_is_normalized_without_sequence_framing() {
        let outcome = ProcessOutcome {
            status: ProcessStatus::Exited,
            exit_code: Some(0),
            signal: None,
            stdout: b"a: 1".to_vec(),
            stderr: Vec::new(),
            wall_time_micros: 1,
            recorded_command: Vec::new(),
        };

        let normalized = normalize_toon_document(&outcome).unwrap();
        assert_eq!(normalized.results, [serde_json::json!({"a": 1})]);
        assert_eq!(normalized.error_class, None);
    }

    #[test]
    fn successful_empty_standalone_toon_document_has_no_results() {
        let outcome = ProcessOutcome {
            status: ProcessStatus::Exited,
            exit_code: Some(0),
            signal: None,
            stdout: Vec::new(),
            stderr: Vec::new(),
            wall_time_micros: 1,
            recorded_command: Vec::new(),
        };

        let normalized = normalize_toon_document(&outcome).unwrap();
        assert_eq!(normalized.results, <[serde_json::Value; 0]>::default());
    }

    #[test]
    fn failed_empty_standalone_toon_output_has_no_results() {
        let outcome = ProcessOutcome {
            status: ProcessStatus::Exited,
            exit_code: Some(5),
            signal: None,
            stdout: Vec::new(),
            stderr: b"runtime error".to_vec(),
            wall_time_micros: 1,
            recorded_command: Vec::new(),
        };

        let normalized = normalize_toon_document(&outcome).unwrap();
        assert_eq!(normalized.results, <[serde_json::Value; 0]>::default());
        assert!(normalized.error_class.is_some());
    }
}
