//! Automatic scalar detection across JSON and TOON input modes.

use tq_cli::{ExitStatus, RunError, parse_args, run_with_io};

fn output(args: &[&str], input: &str) -> Vec<u8> {
    let mut stdout = Vec::new();
    let mut stderr = Vec::new();
    let status = parse_args(args)
        .map_err(RunError::from)
        .and_then(|command| run_with_io(command, &mut input.as_bytes(), &mut stdout, &mut stderr));
    assert!(
        matches!(status, Ok(ExitStatus::Success)),
        "{args:?} {input:?}: {status:?}"
    );
    assert!(stderr.is_empty(), "{args:?} {input:?}: {stderr:?}");
    stdout
}

#[test]
fn prefixed_json_scalars_reach_the_filter_once_with_or_without_final_lf() {
    for (literal, kind) in [
        ("null", "null"),
        ("true", "boolean"),
        ("false", "boolean"),
        ("0", "number"),
        ("-1.25e+2", "number"),
    ] {
        for prefix in [" ", "\t", "\r", " \t\r", "\t\n"] {
            for suffix in ["", "\n", " \t"] {
                assert_scalar_type(&format!("{prefix}{literal}{suffix}"), kind);
            }
        }
    }
}

fn assert_scalar_type(input: &str, kind: &str) {
    let expected = format!("\"{kind}\"\n");
    for args in [
        ["-c", "type"].as_slice(),
        &["-x", "-c", "type"],
        &["-ijson", "-c", "type"],
        &["-ijson", "-x", "-c", "type"],
    ] {
        assert_eq!(
            output(args, input),
            expected.as_bytes(),
            "{args:?} {input:?}"
        );
    }
}

#[test]
fn scalar_lookalikes_keep_toon_semantics() {
    for input in [
        "null: 1",
        "\u{a0}null",
        "true\u{2003}",
        "\rtrue\u{2003}",
        "\r01",
        "\rNaN",
        "\r-Infinity",
    ] {
        assert_matches_toon(&["-c", "."], input);
    }
}

#[test]
fn exhausted_lookahead_does_not_turn_a_toon_prefix_into_a_json_scalar() {
    for input in ["\rnull: 1", "\rnull\u{a0}"] {
        assert_matches_toon(&["--max-lookahead-bytes", "5", "-c", "."], input);
    }
}

fn assert_matches_toon(args: &[&str], input: &str) {
    let explicit = output(&["-itoon", "-c", "."], input);
    assert_eq!(output(args, input), explicit, "{input:?}");
}

#[test]
fn scalar_passthrough_respects_rejection_and_explicit_toon() {
    assert_eq!(output(&["-x", "-c", "type"], " nul"), b" nul");
    assert_eq!(output(&["-itoon", "-c", "type"], "\rnull"), b"\"string\"\n");
}
