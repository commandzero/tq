use super::JsonSequenceDocumentSource;
use crate::adapters::{DecodeOptions, tests::BoundedReader};
use crate::{FormatError, InputFormat};
use std::io::{BufRead, BufReader};
use tq_core::Value;

fn collect_records(reader: impl BufRead) -> (Vec<String>, Vec<String>) {
    let mut source = JsonSequenceDocumentSource::new(reader, "sequence");
    let mut values = Vec::new();
    let mut errors = Vec::new();
    while let Some(record) = source.next_record().unwrap() {
        match record {
            Ok(document) => values.push(document.value.to_string()),
            Err(error) => errors.push(error.to_string()),
        }
    }
    (values, errors)
}

#[test]
fn json_sequence_source_recovers_and_preserves_order() {
    let input = b"\x1e1 2\n\x1ebad\n\x1e3\n";
    let (values, errors) = collect_records(BufReader::new(&input[..]));
    assert_eq!(values, ["1", "2", "3"]);
    assert_eq!(errors.len(), 1);
    assert!(errors[0].contains("Invalid numeric literal at line 3, column 0"));
}

#[test]
fn json_sequence_rejects_adjacent_scalar_tokens_without_delimiter() {
    for (input, expected) in [
        (
            b"\x1etruefalse\n\x1e4\n".as_slice(),
            "Invalid literal at line 2, column 0",
        ),
        (
            b"\x1e1true\n\x1e4\n".as_slice(),
            "Invalid numeric literal at line 2, column 0",
        ),
    ] {
        let (values, errors) = collect_records(BufReader::with_capacity(1, input));
        assert_eq!(values, ["4"]);
        assert_eq!(errors.len(), 1);
        assert!(errors[0].contains(expected), "{}", errors[0]);
    }
}

#[test]
fn json_sequence_uses_shared_nonfinite_scalar_grammar() {
    let input = b"\x1eNaN\n\x1eInfinity\n\x1e-Infinity\n\x1e4\n";
    let mut source =
        JsonSequenceDocumentSource::new(BufReader::with_capacity(1, &input[..]), "sequence");
    let mut values = Vec::new();
    while let Some(record) = source.next_record().unwrap() {
        values.push(record.unwrap().value);
    }
    assert_eq!(values.len(), 4);
    assert!(matches!(
        values[0],
        Value::Number(ref number) if number.as_f64().is_nan()
    ));
    assert!(matches!(
        values[1],
        Value::Number(ref number) if number.as_f64().is_infinite() && number.as_f64().is_sign_positive()
    ));
    assert!(matches!(
        values[2],
        Value::Number(ref number) if number.as_f64().is_infinite() && number.as_f64().is_sign_negative()
    ));
    assert_eq!(values[3].to_string(), "4");
}

#[test]
fn json_sequence_marks_unterminated_nonfinite_and_extended_numeric_roots() {
    let input = b"\x1eNaN\x1eInfinity\x1e-Infinity\x1e+1\x1e.1";
    let mut source =
        JsonSequenceDocumentSource::new(BufReader::with_capacity(1, &input[..]), "sequence");
    let mut errors = Vec::new();
    while let Some(record) = source.next_record().unwrap() {
        if let Err(error) = record {
            errors.push(error.to_string());
        }
    }
    assert_eq!(errors.len(), 5);
    assert!(
        errors
            .iter()
            .all(|error| { error.contains("Potentially truncated top-level numeric value") })
    );
}

#[test]
fn json_sequence_matches_jq_eof_and_record_boundary_numeric_positions() {
    for (token, column) in [
        ("NaN", 4),
        ("Infinity", 9),
        ("-Inf", 5),
        ("+1", 3),
        (".1", 3),
    ] {
        let input = format!("\x1e{token}");
        let mut source = JsonSequenceDocumentSource::new(
            BufReader::with_capacity(1, input.as_bytes()),
            "sequence",
        );
        let error = source
            .next_record()
            .unwrap()
            .unwrap()
            .unwrap_err()
            .to_string();
        assert!(
            error.contains(&format!(
                "Potentially truncated top-level numeric value at EOF at line 1, column {column}"
            )),
            "{token}: {error}"
        );
        assert!(source.next_record().unwrap().is_none());
    }

    let mut source = JsonSequenceDocumentSource::new(
        BufReader::with_capacity(1, b"\x1e123\x1e4\n".as_slice()),
        "sequence",
    );
    let error = source
        .next_record()
        .unwrap()
        .unwrap()
        .unwrap_err()
        .to_string();
    assert!(
        error.contains("Potentially truncated top-level numeric value at line 1, column 5"),
        "{error}"
    );
    assert_eq!(
        source
            .next_record()
            .unwrap()
            .unwrap()
            .unwrap()
            .value
            .to_string(),
        "4"
    );
}

#[test]
fn json_sequence_allows_punctuation_adjacent_roots() {
    let input = b"\x1eNaN{}\n\x1e1{}\n\x1etrue{}\n";
    let mut source =
        JsonSequenceDocumentSource::new(BufReader::with_capacity(1, &input[..]), "sequence");
    let mut values = Vec::new();
    while let Some(record) = source.next_record().unwrap() {
        values.push(record.unwrap().value);
    }
    assert_eq!(values.len(), 6);
    assert!(matches!(values[0], Value::Number(ref number) if number.as_f64().is_nan()));
    for value in values.iter().skip(1).step_by(2) {
        assert!(matches!(value, Value::Object(_)));
    }
    assert_eq!(
        [values[2].to_string(), values[4].to_string()],
        ["1", "true"]
    );
}

#[test]
fn json_sequence_resource_limit_is_terminal_and_typed() {
    let input = b"\x1e123\x1e4\n";
    let options = tq_core::JsonInputOptions {
        maximum_depth: 256,
        maximum_token_bytes: 2,
    };
    let mut source = JsonSequenceDocumentSource::with_options(
        BufReader::with_capacity(1, &input[..]),
        "sequence",
        options,
    );
    let first = source.next_record().unwrap_err();
    assert_eq!(
        first.to_string(),
        "input resource limit exceeded: token-bytes"
    );
    assert!(source.next_record().unwrap().is_none());
}

#[test]
fn json_sequence_frame_limit_preserves_prior_frames_and_is_terminal() {
    let input = b"\x1e1\n\x1e12345\n\x1e2\n";
    let mut source = JsonSequenceDocumentSource::with_options_and_maximum_frame_bytes(
        BufReader::with_capacity(1, &input[..]),
        "sequence",
        tq_core::JsonInputOptions::default(),
        4,
    );

    let Some(Ok(document)) = source.next_record().unwrap() else {
        panic!("expected the valid frame before the limit");
    };
    assert_eq!(document.value.to_string(), "1");
    assert!(matches!(
        source.next_record(),
        Err(FormatError::Resource("frame-bytes"))
    ));
    assert!(source.next_record().unwrap().is_none());
}

#[test]
fn json_sequence_frame_limit_counts_bytes_after_compaction() {
    const FIRST_VALUE_BYTES: usize = 2 + 70 * 1024;

    let mut input = Vec::with_capacity(FIRST_VALUE_BYTES + 16);
    input.push(0x1e);
    input.push(b'"');
    input.extend(std::iter::repeat_n(b'a', 70 * 1024));
    input.extend_from_slice(b"\"\n\"b\"\x1e2\n");

    let mut source = JsonSequenceDocumentSource::with_options_and_maximum_frame_bytes(
        BufReader::with_capacity(1, input.as_slice()),
        "sequence",
        tq_core::JsonInputOptions::default(),
        FIRST_VALUE_BYTES + 3,
    );
    let Some(Ok(document)) = source.next_record().unwrap() else {
        panic!("expected the value before compaction");
    };
    assert_eq!(document.index, 0);
    assert!(matches!(
        source.next_record(),
        Err(FormatError::Resource("frame-bytes"))
    ));
    assert!(source.next_record().unwrap().is_none());
}

#[test]
fn decode_json_sequence_with_options_forwards_frame_limit() {
    let error = super::decode_json_sequence_with_options(
        b"\x1e1234\x1e2\n",
        "sequence",
        DecodeOptions {
            format: InputFormat::JsonSequence,
            maximum_frame_bytes: 3,
            ..DecodeOptions::default()
        },
    )
    .unwrap_err();
    assert!(matches!(error, FormatError::Resource("frame-bytes")));
}

#[test]
fn json_sequence_enforces_depth_before_reading_an_unterminated_record() {
    assert_early_limit(b"\x1e[[", 4, 1, 1024, "depth");
}
#[test]
fn json_sequence_enforces_scalar_limit_before_reading_to_record_end() {
    assert_early_limit(b"\x1e123456789", 5, 256, 3, "token-bytes");
}
#[test]
fn json_sequence_enforces_nested_scalar_limit_before_record_end() {
    assert_early_limit(b"\x1e[123456789", 6, 1, 3, "token-bytes");
}

fn assert_early_limit(
    bytes: &[u8],
    reads: usize,
    maximum_depth: usize,
    maximum_token_bytes: usize,
    expected: &str,
) {
    let reader = BufReader::with_capacity(1, BoundedReader::new(bytes, reads));
    let mut source = JsonSequenceDocumentSource::with_options(
        reader,
        "sequence",
        tq_core::JsonInputOptions {
            maximum_depth,
            maximum_token_bytes,
        },
    );
    assert!(matches!(source.next_record(),Err(FormatError::Resource(limit)) if limit==expected));
    assert!(source.next_record().unwrap().is_none());
}

#[test]
fn sequence_emits_escaped_roots_before_the_next_read() {
    for root in [r#""a\"b""#, r#"["\"}]",{"a":"\\"}]"#] {
        let input = format!("\x1e{root}7\n");
        let reader = BufReader::with_capacity(
            1,
            BoundedReader::new(input.as_bytes(), root.len().saturating_add(1)),
        );
        let mut source = JsonSequenceDocumentSource::new(reader, "sequence");
        assert_eq!(
            source
                .next_record()
                .unwrap()
                .unwrap()
                .unwrap()
                .value
                .to_string(),
            root
        );
        let (values, errors) = collect_records(BufReader::with_capacity(1, input.as_bytes()));
        assert_eq!(values, [root, "7"]);
        assert_eq!(errors, Vec::<String>::new());
    }
}

#[test]
fn recovery_charges_discarded_bytes_and_stops_on_frame_overflow() {
    let mut source = JsonSequenceDocumentSource::with_options_and_maximum_frame_bytes(
        b"\x1ebad input\x1e1\n".as_slice(),
        "sequence",
        tq_core::JsonInputOptions::default(),
        4,
    );
    assert!(matches!(
        source.next_record(),
        Err(FormatError::Resource("frame-bytes"))
    ));
    assert!(source.next_record().unwrap().is_none());
}

#[test]
fn json_sequence_rejects_non_json_whitespace_as_a_delimiter() {
    for (input, expected) in [
        (
            b"\x1e1\x0c2\n\x1e3\n".as_slice(),
            "Invalid numeric literal at line 2, column 0",
        ),
        (
            b"\x1etrue\x0bfalse\n\x1e3\n".as_slice(),
            "Invalid literal at line 2, column 0",
        ),
    ] {
        let (values, errors) = collect_records(BufReader::with_capacity(1, input));
        assert_eq!(values, ["3"]);
        assert_eq!(errors.len(), 1);
        assert!(errors[0].contains(expected), "{}", errors[0]);
    }
}

#[test]
fn json_sequence_rejects_truncated_numeric_after_prior_value() {
    let input = b"\x1e1\n2\x1e4\n";
    let (values, errors) = collect_records(BufReader::with_capacity(1, &input[..]));
    assert_eq!(values, ["1", "4"]);
    assert_eq!(errors.len(), 1);
    assert!(
        errors[0].contains("Potentially truncated top-level numeric value at line 2, column 2"),
        "{}",
        errors[0]
    );
}

#[test]
fn json_sequence_reports_jq_positions_for_structured_and_truncated_records() {
    for (input, expected) in [
        (
            b"\x1e{\"x\":1}\n\x1e[bad]\n\x1e2\n".as_slice(),
            "Invalid numeric literal at line 2, column 6",
        ),
        (
            b"\x1e1\x0c2\n\x1e3\n".as_slice(),
            "Invalid numeric literal at line 2, column 0",
        ),
    ] {
        let mut source =
            JsonSequenceDocumentSource::new(BufReader::with_capacity(1, input), "sequence");
        let mut errors = Vec::new();
        while let Some(record) = source.next_record().unwrap() {
            if let Err(error) = record {
                errors.push(error.to_string());
            }
        }
        assert_eq!(errors.len(), 1);
        assert!(errors[0].contains(expected), "{}", errors[0]);
    }
}

#[test]
fn json_sequence_reports_jq_structured_recovery_diagnostics() {
    for (input, expected) in [
        (
            b"\x1e{\"a\":}\n\x1e2\n".as_slice(),
            "Unmatched '}' at line 1, column 7 (need RS to resync)",
        ),
        (
            b"\x1e[1,]\n\x1e2\n".as_slice(),
            "Expected another array element at line 1, column 5 (need RS to resync)",
        ),
        (
            b"\x1e{\"a\":1,}\n\x1e2\n".as_slice(),
            "Expected another key-value pair at line 1, column 9 (need RS to resync)",
        ),
        (
            b"\x1e{\"a\" 1}\n\x1e2\n".as_slice(),
            "Expected separator between values at line 1, column 8 (need RS to resync)",
        ),
    ] {
        let (values, errors) = collect_records(BufReader::with_capacity(1, input));
        assert_eq!(values, ["2"]);
        assert_eq!(errors, [format!("JsonSequence input rejected: {expected}")]);
    }
}

#[test]
fn json_sequence_classifies_unknown_tokens_like_jq() {
    let input = b"\x1e1\n\x1ebad\n\x1e2\n";
    let (values, errors) = collect_records(BufReader::with_capacity(1, &input[..]));
    assert_eq!(values, ["1", "2"]);
    assert_eq!(
        errors,
        [
            "JsonSequence input rejected: Invalid numeric literal at line 3, column 0 (need RS to resync)"
        ]
    );
}

#[test]
fn json_sequence_tiny_buffer_matches_default_and_compacts_large_record() {
    let mut input = b"\x1e{\"value\":\"".to_vec();
    input.extend(std::iter::repeat_n(b'a', 70 * 1024));
    input.extend_from_slice(b"\"}\n\x1e[1,2]\n3\n");

    let collect = |reader| {
        let mut source = JsonSequenceDocumentSource::new(reader, "sequence");
        let mut documents = Vec::new();
        while let Some(record) = source.next_record().unwrap() {
            let document = record.unwrap();
            documents.push((
                document.value.to_string(),
                document.index,
                document.line_number,
            ));
        }
        documents
    };
    let default = collect(BufReader::new(&input[..]));
    let tiny = collect(BufReader::with_capacity(1, &input[..]));

    assert_eq!(tiny, default);
    assert_eq!(
        tiny.iter().map(|(_, index, _)| *index).collect::<Vec<_>>(),
        [0, 1, 2]
    );
}

#[test]
fn json_sequence_compaction_preserves_physical_line_numbers() {
    let mut input = Vec::from(*b"\x1e");
    for _ in 0..40_000 {
        input.extend_from_slice(b"0\n");
    }
    let mut source =
        JsonSequenceDocumentSource::new(BufReader::with_capacity(1, &input[..]), "sequence");
    let mut lines = Vec::new();
    while let Some(record) = source.next_record().unwrap() {
        lines.push(record.unwrap().line_number);
    }
    assert!(lines.into_iter().eq(1..=40_000));
}

#[test]
fn json_sequence_compaction_preserves_same_line_diagnostic_column() {
    let mut input = Vec::from(*b"\x1e");
    input.extend(std::iter::repeat_n(b' ', 70 * 1024));
    input.extend_from_slice(b"[bad]\x1e2\n");
    let (values, errors) = collect_records(BufReader::with_capacity(1, &input[..]));
    assert_eq!(values, ["2"]);
    assert_eq!(errors.len(), 1);
    assert!(
        errors[0].contains("Invalid numeric literal at line 1, column 71686"),
        "{}",
        errors[0]
    );
}
