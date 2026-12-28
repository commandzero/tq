//! jq keyword field access through the CLI's raw-output mode.

use tq_cli::{ExitStatus, RunError, parse_args, run_with_io};

fn assert_raw(query: &str, input: &str, expected: &str) {
    let mut stdout = Vec::new();
    let mut stderr = Vec::new();
    let status = parse_args(["-r", query])
        .map_err(RunError::from)
        .and_then(|command| run_with_io(command, &mut input.as_bytes(), &mut stdout, &mut stderr));
    assert!(
        matches!(status, Ok(ExitStatus::Success)),
        "{query}: {status:?}"
    );
    assert_eq!(stdout, expected.as_bytes(), "{query}");
    assert!(stderr.is_empty(), "{query}: {stderr:?}");
}

#[test]
fn keywords_are_field_names_after_a_dot() {
    for word in [
        "if", "then", "elif", "else", "end", "and", "or", "not", "as", "try", "catch", "reduce",
        "foreach", "def", "include", "import", "module", "true", "false", "null", "label", "break",
    ] {
        let input = format!(r#"{{"{word}":"root","item":{{"{word}":"nested"}}}}"#);
        assert_raw(&format!(".{word}"), &input, "root\n");
        assert_raw(&format!(".item.{word}"), &input, "nested\n");

        let optional = format!(r#"(.{word}? // "a"), (.item.{word}? // "b")"#);
        assert_raw(&optional, &input, "root\nnested\n");
        assert_raw(&optional, r#"{"item":0}"#, "a\nb\n");

        let assign =
            format!(r#".{word} = "a" | .item.{word} = "b" | .["{word}"], .item["{word}"]"#);
        assert_raw(&assign, &input, "a\nb\n");
    }
}

#[test]
fn separate_keywords_keep_their_grammar_around_field_access() {
    assert_raw(". and false", "true", "false\n");
    assert_raw("..and false", "true", "false\n");
    assert_raw(". # gap\nor true", "false", "true\n");
    assert_raw(
        "label $out | .label, break $out, .break",
        r#"{"label":"first","break":"last"}"#,
        "first\n",
    );
}
