//! Structured, raw, stderr, cardinality, and exit normalization tests.

use serde_json::json;
use tq_test_support::compatibility::{
    ErrorClass, NormalizationNote, ProcessOutcome, ProcessStatus, ToolKind, normalize_jq,
    normalize_raw, normalize_toon_sequence, normalize_yq,
};

fn outcome(stdout: &[u8]) -> ProcessOutcome {
    ProcessOutcome {
        status: ProcessStatus::Exited,
        exit_code: Some(0),
        signal: None,
        stdout: stdout.to_vec(),
        stderr: Vec::new(),
        wall_time_micros: 1,
        recorded_command: vec!["tool".to_owned()],
    }
}

#[test]
fn jq_distinguishes_zero_results_one_null_and_multiple_ordered_results() {
    assert_eq!(
        normalize_jq(&outcome(b"")).unwrap().results,
        <[serde_json::Value; 0]>::default()
    );
    assert_eq!(
        normalize_jq(&outcome(b"null\n")).unwrap().results,
        [json!(null)]
    );
    assert_eq!(
        normalize_jq(&outcome(b"1\nnull\n{\"z\":2,\"a\":3}\n"))
            .unwrap()
            .results,
        [json!(1), json!(null), json!({"z": 2, "a": 3})]
    );
}

#[test]
fn jq_accepts_multiline_structured_values_as_one_result() {
    let normalized = normalize_jq(&outcome(b"{\n  \"a\": [1, 2]\n}\n")).unwrap();
    assert_eq!(normalized.results, [json!({"a": [1, 2]})]);
}

#[test]
fn semantic_numbers_never_use_runtime_projection_or_binary64_rounding() {
    let normalized = |text: &str| normalize_jq(&outcome(text.as_bytes())).unwrap().results;
    for (left, right) in [
        ("1e1234567890", "2e1234567890"),
        ("-1e1234567890", "-2e1234567890"),
        ("1e-1234567890", "2e-1234567890"),
        ("1e9223372036854775808", "1e9223372036854775809"),
        ("1e-9223372036854775808", "1e-9223372036854775809"),
        ("0.1", "0.01"),
        ("0.01", "1"),
        ("0.00123", "123"),
        ("9007199254740992", "9007199254740993"),
        ("0.123456789012345678901", "0.123456789012345678902"),
    ] {
        assert_ne!(
            normalized(left),
            normalized(right),
            "distinct decimals: {left}, {right}"
        );
    }
    for (left, right) in [
        ("1", "1.000"),
        ("1000", "1e3"),
        ("-0", "0.000"),
        ("1e1234567890", "10e1234567889"),
        ("0.1", "1e-1"),
        ("0.01", "1e-2"),
        ("0.00123", "123e-5"),
    ] {
        assert_eq!(
            normalized(left),
            normalized(right),
            "equivalent decimals: {left}, {right}"
        );
    }
}

#[test]
fn yq_preserves_document_sequence_and_records_yaml_boundary() {
    let normalized = normalize_yq(&outcome(b"a: 1\n---\na: 2\n")).unwrap();
    assert_eq!(normalized.results, [json!({"a": 1}), json!({"a": 2})]);
    assert!(
        normalized
            .notes
            .contains(&NormalizationNote::YamlPresentationNotRetained)
    );
}

#[test]
fn yq_distinguishes_empty_output_and_compact_json_text_sequences() {
    assert_eq!(
        normalize_yq(&outcome(b"")).unwrap().results,
        <[serde_json::Value; 0]>::default()
    );
    assert_eq!(
        normalize_yq(&outcome(b"1\nnull\n{\"z\":2}\n"))
            .unwrap()
            .results,
        [json!(1), json!(null), json!({"z": 2})]
    );
}

#[test]
fn toon_text_sequence_preserves_zero_one_and_multiline_results() {
    assert_eq!(
        normalize_toon_sequence(&outcome(b"")).unwrap().results,
        <[serde_json::Value; 0]>::default()
    );
    let normalized =
        normalize_toon_sequence(&outcome(b"\x1ename: Alice\nage: 30\n\x1eitems[2]: 1,2\n"))
            .unwrap();
    assert_eq!(normalized.results.len(), 2);
    assert_eq!(normalized.results[0], json!({"name": "Alice", "age": 30}));
    assert_eq!(normalized.results[1], json!({"items": [1, 2]}));
}

#[test]
fn raw_bytes_stderr_and_exit_status_remain_independent() {
    let mut process = outcome(b"raw\0bytes\n");
    process.exit_code = Some(5);
    process.stderr = b"cannot index string with string".to_vec();
    let normalized = normalize_raw(ToolKind::Jq, &process);
    assert_eq!(normalized.raw_bytes, Some(b"raw\0bytes\n".to_vec()));
    assert_eq!(normalized.stderr, process.stderr);
    assert_eq!(normalized.exit_code, Some(5));
    assert_eq!(normalized.error_class, Some(ErrorClass::RuntimeTypePath));
    assert!(
        normalized
            .notes
            .contains(&NormalizationNote::StderrCaptured)
    );
}

#[test]
fn timeout_and_signal_are_stable_error_classes() {
    let mut process = outcome(b"");
    process.status = ProcessStatus::TimedOut;
    process.exit_code = None;
    assert_eq!(
        normalize_raw(ToolKind::Yq, &process).error_class,
        Some(ErrorClass::Timeout)
    );
    process.status = ProcessStatus::Signaled;
    process.signal = Some(9);
    assert_eq!(
        normalize_raw(ToolKind::Tq, &process).error_class,
        Some(ErrorClass::Signal)
    );
}

#[test]
fn tq_unsupported_range_and_policy_diagnostics_have_distinct_classes() {
    for (stderr, expected) in [
        (
            "bytecode operation is not executable in this language wave: regex syntax is not supported by the selected engine",
            ErrorClass::UnsupportedCapability,
        ),
        (
            "numeric range error: todateiso8601 timestamp is outside the supported range",
            ErrorClass::RuntimeRange,
        ),
        (
            "env requires environment access permitted by capability policy",
            ErrorClass::RuntimePolicy,
        ),
    ] {
        let mut process = outcome(b"");
        process.exit_code = Some(if expected == ErrorClass::UnsupportedCapability {
            2
        } else {
            5
        });
        process.stderr = stderr.as_bytes().to_vec();
        assert_eq!(
            normalize_raw(ToolKind::Tq, &process).error_class,
            Some(expected)
        );
    }

    let mut unsupported_option = outcome(b"");
    unsupported_option.exit_code = Some(2);
    unsupported_option.stderr = b"tq: unsupported option '--unknown'".to_vec();
    assert_eq!(
        normalize_raw(ToolKind::Tq, &unsupported_option).error_class,
        Some(ErrorClass::CliUsage)
    );
}

#[test]
fn jq_exit_four_preserves_an_earlier_runtime_diagnostic() {
    let mut process = outcome(b"");
    process.exit_code = Some(4);
    process.stderr =
        b"jq: error (at <stdin>:1): string (\"x\") and number (1) cannot be added\n".to_vec();
    let normalized = normalize_raw(ToolKind::Jq, &process);
    assert_eq!(normalized.exit_code, Some(4));
    assert_eq!(normalized.error_class, Some(ErrorClass::RuntimeTypePath));
    assert_eq!(normalized.stderr, process.stderr);
    process
        .stderr
        .extend_from_slice(b"jq: parse error: unfinished JSON term\n");
    assert_eq!(
        normalize_raw(ToolKind::Jq, &process).error_class,
        Some(ErrorClass::InputParse)
    );
}
