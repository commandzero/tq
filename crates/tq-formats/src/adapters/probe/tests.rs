use crate::InputFormat;
use crate::adapters::{DecodeOptions, decode_bytes, tests::BoundedReader};
use std::io::{BufReader, Read};
use tq_core::Value;
use tq_toon::DecoderConfig;
#[test]
fn fragmented_probe_distinguishes_root_toon_headers_from_json_arrays() {
    for (source, selected) in [
        (b"[2]: 1,2\n".as_slice(), InputFormat::Toon),
        (b"[2]{a}:\n  1\n  2\n".as_slice(), InputFormat::Toon),
        (b"[1,2]\n".as_slice(), InputFormat::Json),
    ] {
        let (report, mut replay) =
            super::probe_reader(BufReader::with_capacity(1, source), 64).unwrap();
        assert_eq!(report.selected, selected);
        let mut recovered = Vec::new();
        replay.read_to_end(&mut recovered).unwrap();
        assert_eq!(recovered, source);
    }
}

#[test]
fn bounded_probe_reads_no_extra_ascii_and_completes_only_trailing_unicode() {
    let bounded = BoundedReader::new(b"key: value\n", 4);
    let (report, _) = super::probe_reader(bounded, 4).unwrap();
    assert_eq!(report.lookahead_bytes, 4);

    let malformed = [0xF0, 0x9F, b'x', b'y'];
    let error = super::probe_format(&malformed, 2).unwrap_err().to_string();
    assert!(error.contains("invalid UTF-8 at 2"), "{error}");

    let incomplete = [0xF0, 0x9F];
    assert!(
        super::probe_format(&incomplete, 2)
            .unwrap_err()
            .to_string()
            .contains("invalid UTF-8 at 0")
    );
    assert!(super::probe_reader(BoundedReader::new(&incomplete, 3), 2).is_err());

    let source = "😀: value\n".as_bytes();
    let (report, replay) = super::probe_reader(BoundedReader::new(source, 4), 2).unwrap();
    assert_eq!(report.lookahead_bytes, 2);
    assert_eq!(replay.reader.offset, 4);
}

#[test]
fn exhausted_ambiguous_array_prefix_reports_probe_error_without_blocking_override() {
    let source = b"[2]: 1,2\n";
    assert!(matches!(
        super::probe_reader(BoundedReader::new(source, 2), 2),
        Err(crate::FormatError::Probe { .. })
    ));
    assert!(matches!(
        decode_bytes(
            source,
            "automatic",
            DecodeOptions {
                toon: DecoderConfig {
                    maximum_lookahead_bytes: 2,
                    ..DecoderConfig::default()
                },
                ..DecodeOptions::default()
            }
        ),
        Err(crate::FormatError::Probe { .. })
    ));

    let explicit = decode_bytes(
        source,
        "explicit.toon",
        DecodeOptions {
            format: InputFormat::Toon,
            toon: DecoderConfig {
                maximum_lookahead_bytes: 2,
                ..DecoderConfig::default()
            },
            ..DecodeOptions::default()
        },
    )
    .unwrap();
    assert_eq!(explicit[0].value.to_string(), "[1,2]");
}

#[test]
fn initial_bom_comments_do_not_commit_until_meaningful_toon_line() {
    let source = b"\xef\xbb\xbf  # first\r\n   # second\nvalue: 1\nrest: 2";
    let (report, replay) = super::probe_reader(BoundedReader::new(source, 64), 64).unwrap();
    assert_eq!(report.selected, InputFormat::Toon);
    assert_eq!(
        replay.reader.offset,
        b"\xef\xbb\xbf  # first\r\n   # second\nvalue: 1\n".len()
    );

    let documents = decode_bytes(source, "comments", DecodeOptions::default()).unwrap();
    assert_eq!(documents[0].value.to_string(), r#"{"value":1,"rest":2}"#);

    let (unfinished, _) = super::probe_reader(
        BoundedReader::new(b"  # unfinished comment\nvalue: 1", 8),
        8,
    )
    .unwrap();
    assert_eq!(unfinished.selected, InputFormat::Toon);
    assert_eq!(unfinished.commitment_bytes, 0);
    assert_eq!(unfinished.lookahead_bytes, 8);
}

#[test]
fn auto_detection_commits_keyed_root_headers_and_preserves_empty_array_tie_break() {
    for (source, expected) in [
        (
            b"[2:]{profile{name,city}}:\n  a: Ada,DK\n  b: Bob,US".as_slice(),
            r#"{"a":{"profile":{"name":"Ada","city":"DK"}},"b":{"profile":{"name":"Bob","city":"US"}}}"#,
        ),
        (
            b"[2:|]{profile{name|city}}:\n  a: Ada|DK\n  b: Bob|US".as_slice(),
            r#"{"a":{"profile":{"name":"Ada","city":"DK"}},"b":{"profile":{"name":"Bob","city":"US"}}}"#,
        ),
        (
            b"[2:\t]{profile{name\tcity}}:\n  a: Ada\tDK\n  b: Bob\tUS".as_slice(),
            r#"{"a":{"profile":{"name":"Ada","city":"DK"}},"b":{"profile":{"name":"Bob","city":"US"}}}"#,
        ),
    ] {
        let (report, mut replay) =
            super::probe_reader(BufReader::with_capacity(1, source), 64).unwrap();
        assert_eq!(report.selected, InputFormat::Toon);
        let mut bytes = Vec::new();
        replay.read_to_end(&mut bytes).unwrap();
        assert_eq!(bytes, source);
        let documents = decode_bytes(source, "keyed", DecodeOptions::default()).unwrap();
        assert_eq!(documents[0].value.to_string(), expected);
    }

    let report = super::probe_format(b"[]", 2).unwrap();
    assert_eq!(report.selected, InputFormat::Json);
    let automatic = decode_bytes(b"[]", "automatic", DecodeOptions::default()).unwrap();
    let explicit = decode_bytes(
        b"[]",
        "explicit.toon",
        DecodeOptions {
            format: InputFormat::Toon,
            ..DecodeOptions::default()
        },
    )
    .unwrap();
    assert_eq!(automatic[0].value, Value::array([]));
    assert_eq!(automatic[0].format, InputFormat::Json);
    assert_eq!(explicit[0].value, Value::array([]));
    assert_eq!(explicit[0].format, InputFormat::Toon);

    for source in [
        b"# TOON comment\n[]".as_slice(),
        b"\xef\xbb\xbf[]".as_slice(),
    ] {
        let report = super::probe_format(source, 64).unwrap();
        assert_eq!(report.selected, InputFormat::Toon);
        let documents = decode_bytes(source, "toon-empty", DecodeOptions::default()).unwrap();
        assert_eq!(documents[0].value, Value::array([]));
        assert_eq!(documents[0].format, InputFormat::Toon);
    }

    for (source, expected) in [
        (b"# comment\n\"hello\"".as_slice(), "\"hello\""),
        (b"\xef\xbb\xbftrue\n".as_slice(), "true"),
    ] {
        assert_eq!(
            super::probe_format(source, 64).unwrap().selected,
            InputFormat::Toon
        );
        let documents = decode_bytes(source, "toon-preamble", DecodeOptions::default()).unwrap();
        assert_eq!(documents[0].value.to_string(), expected);
    }
    assert_eq!(
        super::probe_format(b"# comment\n{\"value\":1}", 64)
            .unwrap()
            .selected,
        InputFormat::Toon
    );
}

#[test]
fn malformed_recognized_keyed_headers_remain_committed_to_toon() {
    for source in [
        b"[02:]{v}:\n  a: 1\n  b: 2".as_slice(),
        b"[2|:]{v}:\n  a: 1\n  b: 2".as_slice(),
        b"[2:]{v}: inline\n  a: 1\n  b: 2".as_slice(),
    ] {
        assert_eq!(
            super::probe_format(source, 64).unwrap().selected,
            InputFormat::Toon
        );
        assert!(matches!(
            decode_bytes(source, "committed", DecodeOptions::default()),
            Err(crate::FormatError::Parse {
                format: InputFormat::Toon,
                ..
            })
        ));
    }
}

#[test]
fn auto_probe_selects_json_string_scalars_with_unicode_escapes() {
    let report = super::probe_format(br#""\u03bc""#, 64).unwrap();
    assert_eq!(report.selected, InputFormat::Json);
    let documents = decode_bytes(br#""\u03bc""#, "scalar.json", DecodeOptions::default()).unwrap();
    assert_eq!(documents[0].value.to_string(), "\"μ\"");
}

#[test]
fn sequence_payload_truncation_before_cap_is_replayed() {
    let bytes = b"\x1e\xe2\x82";
    let (report, mut replay) = super::probe_reader(bytes.as_slice(), 4).unwrap();
    assert_eq!(
        (
            report.selected,
            report.lookahead_bytes,
            report.commitment_bytes
        ),
        (InputFormat::JsonSequence, 3, 1)
    );
    let mut recovered = Vec::new();
    replay.read_to_end(&mut recovered).unwrap();
    assert_eq!(recovered, bytes);
    assert!(super::probe_reader(bytes.as_slice(), 3).is_err());
    assert!(super::probe_reader(b"\x1e\xe2x".as_slice(), 4).is_err());
}
