#![cfg(test)]

//! Closing brackets outside root array headers must survive input detection.

use tq_cli::{ExitStatus, parse_args, run_with_io};

fn assert_compact_output(input: &str, expected: &str) {
    let modes: [&[&str]; 3] = [&["-i", "toon", "-c", "."], &["-c", "."], &["-x", "-c", "."]];
    for args in modes {
        let mut stdout = Vec::new();
        let mut stderr = Vec::new();
        let command = parse_args(args).unwrap();
        let status = run_with_io(command, &mut input.as_bytes(), &mut stdout, &mut stderr).unwrap();
        assert_eq!(status, ExitStatus::Success, "{input:?} {args:?}");
        assert_eq!(stdout, expected.as_bytes(), "{input:?} {args:?}");
        assert!(stderr.is_empty(), "{input:?} {args:?}: {stderr:?}");
    }
}

#[test]
fn unicode_keys_with_empty_arrays_match_explicit_toon() {
    for key in ["é", "猫", "😀"] {
        assert_compact_output(&format!("{key}: []"), &format!("{{\"{key}\":[]}}\n"));
    }
}

#[test]
fn a_lone_closing_bracket_is_a_toon_string_even_in_proxy_mode() {
    assert_compact_output("]", "\"]\"\n");
}
