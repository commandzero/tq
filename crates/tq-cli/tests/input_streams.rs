#![cfg(test)]

//! Process-level jq input cursor and JSON decoder contracts.

use std::{
    fs,
    io::Write,
    process::{Child, Command, Stdio},
    thread,
    time::{Duration, Instant},
};

use tempfile::tempdir;
use tq_formats::InputFormat;

struct Outcome {
    code: i32,
    stdout: Vec<u8>,
    stderr: Vec<u8>,
}

fn tq(arguments: &[&str], stdin: &[u8]) -> Outcome {
    let mut child = Command::new(env!("CARGO_BIN_EXE_tq"))
        .args(arguments)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn tq");
    child
        .stdin
        .take()
        .expect("stdin")
        .write_all(stdin)
        .expect("write stdin");
    let output = child.wait_with_output().expect("wait for tq");
    Outcome {
        code: output.status.code().expect("ordinary exit"),
        stdout: output.stdout,
        stderr: output.stderr,
    }
}

fn tq_bounded(arguments: &[&str], stdin: &[u8]) -> Outcome {
    let mut child = Command::new(env!("CARGO_BIN_EXE_tq"))
        .args(arguments)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn tq");
    child
        .stdin
        .take()
        .expect("stdin")
        .write_all(stdin)
        .expect("write stdin");
    wait_for_tq_bounded(child)
}

fn wait_for_tq_bounded(mut child: Child) -> Outcome {
    let deadline = Instant::now()
        .checked_add(Duration::from_secs(2))
        .expect("test timeout fits the monotonic clock");
    loop {
        if child.try_wait().expect("poll tq").is_some() {
            break;
        }
        if Instant::now() >= deadline {
            let _ = child.kill();
            let output = child
                .wait_with_output()
                .expect("collect timed-out tq output");
            panic!(
                "tq did not exit within the bounded test deadline; stdout={:?}, stderr={:?}",
                output.stdout, output.stderr
            );
        }
        thread::sleep(Duration::from_millis(10));
    }
    let output = child.wait_with_output().expect("collect tq output");
    Outcome {
        code: output.status.code().expect("ordinary exit"),
        stdout: output.stdout,
        stderr: output.stderr,
    }
}

fn tq_fragments(arguments: &[&str], fragments: &[&[u8]]) -> Outcome {
    let mut child = Command::new(env!("CARGO_BIN_EXE_tq"))
        .args(arguments)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn tq");
    let mut stdin = child.stdin.take().expect("stdin");
    for fragment in fragments {
        stdin.write_all(fragment).expect("write stdin fragment");
        stdin.flush().expect("flush stdin fragment");
    }
    drop(stdin);
    let output = child.wait_with_output().expect("wait for tq");
    Outcome {
        code: output.status.code().expect("ordinary exit"),
        stdout: output.stdout,
        stderr: output.stderr,
    }
}

#[test]
fn input_and_inputs_share_the_ordered_cursor() {
    let output = tq(&["-ijson", "-ojsonl", "[., input, inputs]"], b"1 2 3\n");
    assert_eq!(
        output.code,
        0,
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(output.stdout, b"[1,2,3]\n");
}

#[test]
fn managed_input_sources_apply_depth_limits_before_materialization() {
    let document = tq(
        &["-ijson", "-ojsonl", "--max-depth", "1", "[., inputs]"],
        b"0\n[[1]]\n",
    );
    assert_eq!(document.code, 5);
    assert_eq!(document.stdout, <[u8; 0]>::default());
    assert!(String::from_utf8_lossy(&document.stderr).contains("depth"));

    let sequence = tq(
        &["--seq", "-c", "--max-depth", "1", "."],
        b"\x1e0\n\x1e[[1]]\n",
    );
    assert_eq!(sequence.code, 5);
    assert_eq!(sequence.stdout, b"\x1e0\n");
    assert!(String::from_utf8_lossy(&sequence.stderr).contains("depth"));
}

#[test]
fn managed_input_sources_apply_token_limits_before_materialization() {
    let document = tq(
        &["-ijson", "-ojsonl", "--max-token-bytes", "1", "[., inputs]"],
        b"0\n123\n",
    );
    assert_eq!(document.code, 5);
    assert_eq!(document.stdout, <[u8; 0]>::default());
    assert!(String::from_utf8_lossy(&document.stderr).contains("token-bytes"));

    let sequence = tq(
        &["--seq", "-c", "--max-token-bytes", "1", "."],
        b"\x1e0\n\x1e123\n",
    );
    assert_eq!(sequence.code, 5);
    assert_eq!(sequence.stdout, b"\x1e0\n");
    assert!(String::from_utf8_lossy(&sequence.stderr).contains("token-bytes"));
}

#[test]
fn null_input_suppresses_only_the_initial_pull() {
    let output = tq(&["-n", "-ijson", "-ojsonl", "[., inputs]"], b"1 2\n");
    assert_eq!(
        output.code,
        0,
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(output.stdout, b"[null,1,2]\n");
}

#[test]
fn input_line_number_tracks_null_and_physical_values() {
    let output = tq(
        &[
            "--allow-platform",
            "-n",
            "-ijson",
            "-ojsonl",
            "[input_line_number, input, input_line_number, input]",
        ],
        b"\n\n1 2\n",
    );
    assert_eq!(
        output.code,
        0,
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(output.stdout, b"[0,1,3,2]\n");
}

#[test]
fn input_line_number_matches_multiline_and_adjacent_json_values() {
    let multiline = tq(
        &[
            "--allow-platform",
            "-ijson",
            "-ojsonl",
            "[input_line_number, ., inputs]",
        ],
        b"[\n1\n]\n",
    );
    assert_eq!(
        multiline.code,
        0,
        "{}",
        String::from_utf8_lossy(&multiline.stderr)
    );
    assert_eq!(multiline.stdout, b"[3,[1]]\n");

    let adjacent = tq(
        &[
            "--allow-platform",
            "-ijson",
            "-ojsonl",
            "[input_line_number, ., inputs]",
        ],
        b"1 2\n3\n",
    );
    assert_eq!(
        adjacent.code,
        0,
        "{}",
        String::from_utf8_lossy(&adjacent.stderr)
    );
    assert_eq!(adjacent.stdout, b"[1,1,2,3]\n");
}

#[test]
fn json_input_line_number_counts_terminated_lines() {
    for (input, expected) in [
        (b"1\n2".as_slice(), b"1\n1\n".as_slice()),
        (b"1\n2\n", b"1\n2\n"),
        (b"1 2", b"0\n0\n"),
        (b"{\n  \"a\": 1\n}", b"2\n"),
        (b"{\n  \"a\": 1\n}\n", b"3\n"),
    ] {
        let result = tq(&["-ijson", "-c", "input_line_number"], input);
        assert_eq!(result.code, 0);
        assert_eq!(result.stdout, expected, "{input:?}");
        assert_eq!(result.stderr, <[u8; 0]>::default());
    }
}

#[test]
fn json_line_numbers_follow_stdin_and_input_cursor() {
    let input = b"{\"a\":1}\n{\"a\":2}";
    let automatic = tq(&["-c", "input_line_number"], input);
    assert_eq!(automatic.code, 0);
    assert_eq!(automatic.stdout, b"1\n1\n");
    let proxy = tq(&["-xc", "input_line_number"], input);
    assert_eq!((proxy.code, proxy.stdout), (0, b"1\n1\n".to_vec()));
    let cursor = tq(
        &[
            "-n",
            "-ijson",
            "-c",
            "def line: input_line_number; [input, line, input, line]",
        ],
        input,
    );
    assert_eq!(cursor.code, 0);
    assert_eq!(cursor.stdout, b"[{\"a\":1},1,{\"a\":2},1]\n");
}

#[test]
fn input_eof_is_an_error() {
    let output = tq(&["-n", "-ijson", "-ojsonl", "input"], b"");
    assert_ne!(output.code, 0);
    assert!(String::from_utf8_lossy(&output.stderr).contains("break"));
    assert_eq!(output.stdout, <[u8; 0]>::default());
}

#[cfg(unix)]
#[test]
fn finite_input_consumer_exits_before_stdin_eof() {
    let mut child = Command::new(env!("CARGO_BIN_EXE_tq"))
        .args(["-n", "-ijson", "-ojsonl", "input"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn tq");
    child
        .stdin
        .as_mut()
        .expect("stdin")
        .write_all(b"1\n")
        .expect("write one value without closing stdin");

    let deadline = Instant::now()
        .checked_add(Duration::from_secs(2))
        .expect("test timeout fits the monotonic clock");
    loop {
        if let Some(status) = child.try_wait().expect("poll tq") {
            assert!(status.success(), "tq exited with {status}");
            break;
        }
        if Instant::now() >= deadline {
            let _ = child.kill();
            let _ = child.wait();
            panic!("finite input consumer waited for stdin EOF");
        }
        thread::sleep(Duration::from_millis(10));
    }

    let output = child.wait_with_output().expect("collect tq output");
    assert_eq!(output.stdout, b"1\n");
    assert_eq!(output.stderr, <[u8; 0]>::default());
}

#[test]
fn null_input_metadata_and_empty_input_eof_match_jq() {
    let output = tq(
        &[
            "--allow-platform",
            "-n",
            "-ijson",
            "-ojsonl",
            "[input_line_number, try input catch .]",
        ],
        b"",
    );
    assert_eq!(
        output.code,
        0,
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(output.stdout, b"[0,\"break\"]\n");
}

#[test]
fn raw_input_null_mode_uses_the_shared_cursor() {
    let output = tq(&["-Rn", "-ojsonl", "[inputs]"], b"a\nb\n");
    assert_eq!(
        output.code,
        0,
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(output.stdout, b"[\"a\",\"b\"]\n");

    let output = tq(&["-Rn", "-ojsonl", "[input,inputs]"], b"a\nb\n");
    assert_eq!(
        output.code,
        0,
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(output.stdout, b"[\"a\",\"b\"]\n");

    let output = tq(&["-R", "-ojsonl", "[input,inputs]"], b"a\nb\n");
    assert_eq!(
        output.code,
        0,
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(output.stdout, b"[\"b\"]\n");
}

#[test]
fn raw_slurp_concatenates_files_and_keeps_last_source_metadata() {
    let directory = tempdir().expect("temporary source directory");
    let first = directory.path().join("first.txt");
    let second = directory.path().join("second.txt");
    fs::write(&first, b"alpha\n").expect("first source write");
    fs::write(&second, b"beta\ngamma\n").expect("second source write");

    let output = tq(
        &[
            "-R",
            "-s",
            "-ojson",
            "-c",
            "[., input_filename, input_line_number]",
            first.to_str().expect("first path"),
            second.to_str().expect("second path"),
        ],
        b"",
    );
    assert_eq!(
        output.code,
        0,
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let expected = serde_json::to_vec(&serde_json::json!([
        "alpha\nbeta\ngamma\n",
        second.to_str().expect("second path"),
        2,
    ]))
    .expect("expected JSON");
    assert_eq!(output.stdout, [expected.as_slice(), b"\n"].concat());
    assert_eq!(output.stderr, <[u8; 0]>::default());
}

#[test]
fn raw_slurp_null_mode_exposes_one_concatenated_cursor_value() {
    let directory = tempdir().expect("temporary source directory");
    let first = directory.path().join("first.txt");
    let second = directory.path().join("second.txt");
    fs::write(&first, b"alpha\n").expect("first source write");
    fs::write(&second, b"beta\n").expect("second source write");

    let output = tq(
        &[
            "-R",
            "-s",
            "-n",
            "-ojson",
            "-c",
            "[., input, inputs]",
            first.to_str().expect("first path"),
            second.to_str().expect("second path"),
        ],
        b"",
    );
    assert_eq!(
        output.code,
        0,
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let expected = serde_json::to_vec(&serde_json::json!([
        serde_json::Value::Null,
        "alpha\nbeta\n",
    ]))
    .expect("expected JSON");
    assert_eq!(output.stdout, [expected.as_slice(), b"\n"].concat());
    assert_eq!(output.stderr, <[u8; 0]>::default());
}

#[test]
fn raw_slurp_line_number_counts_newlines_not_unterminated_text() {
    for (input, expected) in [
        (b"".as_slice(), b"0\n".as_slice()),
        (b"abc", b"0\n"),
        (b"abc\n", b"1\n"),
        (b"a\nb", b"1\n"),
        (b"a\nb\n", b"2\n"),
    ] {
        let output = tq_bounded(&["-R", "-s", "-c", "input_line_number"], input);
        assert_eq!(output.code, 0, "{input:?}");
        assert_eq!(output.stdout, expected, "{input:?}");
        assert_eq!(output.stderr, <[u8; 0]>::default());
    }
}

#[test]
fn raw_slurp_applies_input_bytes_limit_to_the_aggregate() {
    let directory = tempdir().expect("temporary source directory");
    let first = directory.path().join("first.txt");
    let second = directory.path().join("second.txt");
    fs::write(&first, b"ab").expect("first source write");
    fs::write(&second, b"cd").expect("second source write");

    let output = tq(
        &[
            "-R",
            "-s",
            "-ojson",
            "--max-input-bytes",
            "3",
            ".",
            first.to_str().expect("first path"),
            second.to_str().expect("second path"),
        ],
        b"",
    );
    assert_eq!(output.code, 5);
    assert_eq!(output.stdout, <[u8; 0]>::default());
    assert!(String::from_utf8_lossy(&output.stderr).contains("input-bytes"));
}

#[test]
fn slurp_null_mode_exposes_one_shared_array_input() {
    let output = tq(&["-sn", "-ijson", "-ojsonl", "[input,inputs]"], b"1 2\n");
    assert_eq!(
        output.code,
        0,
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(output.stdout, b"[[1,2]]\n");
}

#[test]
fn remaining_files_share_order_and_source_metadata() {
    let directory = tempdir().expect("temporary directory");
    let first = directory.path().join("first.json");
    let second = directory.path().join("second.json");
    fs::write(&first, "[\n1\n]\n").expect("first input");
    fs::write(&second, "2\n").expect("second input");
    let output = tq(
        &[
            "--allow-platform",
            "-ojsonl",
            "[input_filename, input_line_number, input, input_filename, input_line_number]",
            first.to_str().expect("first path"),
            second.to_str().expect("second path"),
        ],
        b"",
    );
    assert_eq!(
        output.code,
        0,
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let mut expected = serde_json::to_vec(&serde_json::json!([
        first.to_str().expect("first path"),
        3,
        2,
        second.to_str().expect("second path"),
        1,
    ]))
    .expect("source metadata serializes");
    expected.push(b'\n');
    assert_eq!(output.stdout, expected);
}

#[test]
fn proxy_on_error_keeps_malformed_files_in_the_shared_input_cursor_order() {
    let directory = tempdir().expect("temporary directory");
    let first = directory.path().join("first.json");
    let rejected = directory.path().join("rejected.json");
    let last = directory.path().join("last.json");
    fs::write(&first, b"{\"id\":1}\n").expect("first input");
    let rejected_bytes = b"\xffnot-json\0\n";
    fs::write(&rejected, rejected_bytes).expect("rejected input");
    fs::write(&last, b"{\"id\":3}\n").expect("last input");

    let output = tq(
        &[
            "-nx",
            "-ijson",
            "-ojsonl",
            "inputs | .id",
            first.to_str().expect("first path"),
            rejected.to_str().expect("rejected path"),
            last.to_str().expect("last path"),
        ],
        b"",
    );
    assert_eq!(
        output.code,
        0,
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(output.stdout, b"1\n\xffnot-json\0\n3\n");
    assert_eq!(output.stderr, <[u8; 0]>::default());
}

#[test]
fn proxy_on_error_input_and_inputs_share_values_without_double_consumption() {
    let directory = tempdir().expect("temporary directory");
    let first = directory.path().join("first.json");
    let rejected = directory.path().join("rejected.json");
    let last = directory.path().join("last.json");
    fs::write(&first, b"{\"id\":1}\n").expect("first input");
    fs::write(&rejected, b"not-json\n").expect("rejected input");
    fs::write(&last, b"{\"id\":3}\n").expect("last input");

    let output = tq(
        &[
            "-nx",
            "-ijson",
            "-ojsonl",
            "[input.id, [inputs | .id]]",
            first.to_str().expect("first path"),
            rejected.to_str().expect("rejected path"),
            last.to_str().expect("last path"),
        ],
        b"",
    );
    assert_eq!(
        output.code,
        0,
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(output.stdout, b"not-json\n[1,[3]]\n");
    assert_eq!(output.stderr, <[u8; 0]>::default());
}

#[test]
fn proxy_on_error_null_input_preserves_rejected_source_before_later_inputs() {
    let directory = tempdir().expect("temporary directory");
    let first = directory.path().join("first.json");
    let rejected = directory.path().join("rejected.json");
    let last = directory.path().join("last.json");
    fs::write(&first, b"{\"id\":1}\n").expect("first input");
    let rejected_bytes = b"\xffnot-json\0\n";
    fs::write(&rejected, rejected_bytes).expect("rejected input");
    fs::write(&last, b"{\"id\":3}\n").expect("last input");

    let output = tq_bounded(
        &[
            "-nx",
            "-ijson",
            "-ojsonl",
            "[inputs]",
            first.to_str().expect("first path"),
            rejected.to_str().expect("rejected path"),
            last.to_str().expect("last path"),
        ],
        b"",
    );
    assert_eq!(
        output.code,
        0,
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(output.stdout, b"\xffnot-json\0\n[{\"id\":1},{\"id\":3}]\n");
    assert_eq!(output.stderr, <[u8; 0]>::default());
}

#[test]
fn proxy_on_error_shared_input_resource_limits_are_not_proxied() {
    let output = tq(
        &[
            "-nx",
            "-ijson",
            "-ojsonl",
            "--max-input-bytes",
            "4",
            "[inputs]",
        ],
        b"invalid",
    );
    assert_eq!(output.code, 5);
    assert_eq!(output.stdout, <[u8; 0]>::default());
    assert!(String::from_utf8_lossy(&output.stderr).contains("input-bytes"));
}

#[test]
fn proxy_on_error_flushes_adjacent_rejected_sources_at_cursor_eof() {
    let directory = tempdir().expect("temporary directory");
    let first = directory.path().join("first.json");
    let second = directory.path().join("second.json");
    fs::write(&first, b"first-invalid\n").expect("first input");
    fs::write(&second, b"second-invalid\n").expect("second input");

    let output = tq(
        &[
            "-nx",
            "-ijson",
            "-ojsonl",
            "[inputs]",
            first.to_str().expect("first path"),
            second.to_str().expect("second path"),
        ],
        b"",
    );
    assert_eq!(
        output.code,
        0,
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(output.stdout, b"first-invalid\nsecond-invalid\n[]\n");
    assert_eq!(output.stderr, <[u8; 0]>::default());
}

#[test]
fn proxy_on_error_non_null_outer_cursor_publishes_each_rejected_source() {
    let directory = tempdir().expect("temporary directory");
    let valid = directory.path().join("valid.json");
    let leading = directory.path().join("leading.json");
    let trailing = directory.path().join("trailing.json");
    fs::write(&valid, b"{\"id\":2}\n").expect("valid input");
    fs::write(&leading, b"leading-invalid\n").expect("leading input");
    fs::write(&trailing, b"trailing-invalid\n").expect("trailing input");

    let leading_output = tq_bounded(
        &[
            "-x",
            "-ijson",
            "-ojsonl",
            "inputs | .id",
            leading.to_str().expect("leading path"),
            valid.to_str().expect("valid path"),
        ],
        b"",
    );
    assert_eq!(leading_output.code, 0);
    assert_eq!(leading_output.stdout, b"leading-invalid\n");
    assert_eq!(leading_output.stderr, <[u8; 0]>::default());

    let all_rejected_output = tq_bounded(
        &[
            "-x",
            "-ijson",
            "-ojsonl",
            "inputs | .id",
            leading.to_str().expect("leading path"),
            trailing.to_str().expect("trailing path"),
        ],
        b"",
    );
    assert_eq!(all_rejected_output.code, 0);
    assert_eq!(
        all_rejected_output.stdout,
        b"leading-invalid\ntrailing-invalid\n"
    );
    assert_eq!(all_rejected_output.stderr, <[u8; 0]>::default());

    let trailing_output = tq_bounded(
        &[
            "-x",
            "-ijson",
            "-ojsonl",
            "inputs | .id",
            valid.to_str().expect("valid path"),
            trailing.to_str().expect("trailing path"),
        ],
        b"",
    );
    assert_eq!(trailing_output.code, 0);
    assert_eq!(trailing_output.stdout, b"trailing-invalid\n");
    assert_eq!(trailing_output.stderr, <[u8; 0]>::default());
}

#[test]
fn proxy_on_error_non_null_cursor_preserves_prior_output_before_late_failures() {
    let directory = tempdir().expect("temporary directory");
    let valid = directory.path().join("valid.json");
    let oversized = directory.path().join("oversized.json");
    let missing = directory.path().join("missing.json");
    fs::write(&valid, b"{\"id\":2}\n{\"id\":4}\n").expect("valid input");
    fs::write(&oversized, b"123456789\n").expect("oversized input");

    let late_io = tq_bounded(
        &[
            "-x",
            "-ijson",
            "-ojsonl",
            "inputs | .id",
            valid.to_str().expect("valid path"),
            missing.to_str().expect("missing path"),
        ],
        b"",
    );
    assert_eq!(late_io.code, 5);
    assert_eq!(late_io.stdout, b"4\n");
    assert!(String::from_utf8_lossy(&late_io.stderr).contains("missing.json"));

    fs::write(&valid, b"2\n3\n").expect("small valid input");
    let late_resource = tq_bounded(
        &[
            "-x",
            "-ijson",
            "-ojsonl",
            "--max-input-bytes",
            "4",
            "inputs",
            valid.to_str().expect("valid path"),
            oversized.to_str().expect("oversized path"),
        ],
        b"",
    );
    assert_eq!(late_resource.code, 5);
    assert_eq!(late_resource.stdout, b"3\n");
    assert!(String::from_utf8_lossy(&late_resource.stderr).contains("input-bytes"));
}

#[test]
fn proxy_on_error_unbuffered_output_failure_tears_down_the_proxy_handoff() {
    let directory = tempdir().expect("temporary directory");
    let valid = directory.path().join("valid.json");
    let rejected = directory.path().join("rejected.json");
    fs::write(&valid, b"{\"id\":2}\n").expect("valid input");
    fs::write(&rejected, b"rejected-source\n").expect("rejected input");

    let child = Command::new(env!("CARGO_BIN_EXE_tq"))
        .args([
            "-nx",
            "--unbuffered",
            "-ijson",
            "-ojsonl",
            "--max-output-bytes",
            "3",
            "inputs | .id",
            valid.to_str().expect("valid path"),
            rejected.to_str().expect("rejected path"),
            "-",
        ])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn tq with open trailing stdin");
    // Keep stdin open: an output failure must stop the cursor before it tries
    // to read the next source, which would block waiting for EOF.
    let output = wait_for_tq_bounded(child);
    assert_eq!(output.code, 5);
    assert_eq!(output.stdout, b"2\n");
    assert!(String::from_utf8_lossy(&output.stderr).contains("output-bytes"));
}

#[cfg(unix)]
#[test]
fn unbuffered_output_failure_skips_unrequested_input_files() {
    let directory = tempdir().unwrap();
    let pipe = directory.path().join("waiting.json");
    let valid = directory.path().join("valid.json");
    assert!(
        Command::new("mkfifo")
            .arg(&pipe)
            .status()
            .unwrap()
            .success()
    );
    fs::write(&valid, b"1\n123\n").unwrap();
    let pipe = pipe.to_str().unwrap();
    for arguments in [
        &["1, 123, inputs", pipe][..],
        &["inputs", valid.to_str().unwrap(), pipe][..],
    ] {
        let mut args = vec![
            "-n",
            "--unbuffered",
            "-ijson",
            "-ojsonl",
            "--max-output-bytes",
            "2",
        ];
        args.extend_from_slice(arguments);
        let output = tq_bounded(&args, b"");
        assert_eq!(output.code, 5);
        assert_eq!(output.stdout, b"1\n");
        assert!(String::from_utf8_lossy(&output.stderr).contains("output-bytes"));
    }
}

#[test]
fn json_whitespace_streams_work_with_strict_and_automatic_detection() {
    let input = b"{\"a\":1} \n\t {\"a\":2}\n";
    let strict = ["-ijson", "-ojsonl", ".a"];
    let automatic = ["-ojsonl", ".a"];
    for arguments in [&strict[..], &automatic[..]] {
        let output = tq(arguments, input);
        assert_eq!(
            output.code,
            0,
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        assert_eq!(output.stdout, b"1\n2\n");
    }
}

#[test]
fn automatic_detection_accepts_mixed_scalar_json_whitespace_streams() {
    let output = tq(&["-c", "."], b"1 true [2]\n");
    assert_eq!(
        output.code,
        0,
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(output.stdout, b"1\ntrue\n[2]\n");
}

#[test]
fn automatic_toon_headers_keep_their_priority() {
    let output = tq(&["-c", "."], b"items[2]:\n  - x: 1\n  - x: 2\n");
    assert_eq!(
        output.code,
        0,
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(output.stdout, b"{\"items\":[{\"x\":1},{\"x\":2}]}\n");
}

#[test]
fn automatic_detection_preserves_fragmented_root_toon_arrays_and_json_arrays() {
    let cases = [
        ("[2]: 1,2\n", InputFormat::Toon, b"[1,2]\n".as_slice()),
        (
            "[2]{a}:\n  1\n  2\n",
            InputFormat::Toon,
            b"[{\"a\":1},{\"a\":2}]\n".as_slice(),
        ),
        ("[1,2]\n", InputFormat::Json, b"[1,2]\n".as_slice()),
    ];
    for (input, explicit_format, expected) in cases {
        let (first, rest) = input.as_bytes().split_at(1);
        let automatic = tq_fragments(&["-c", "."], &[first, rest]);
        assert_eq!(
            automatic.code,
            0,
            "{}",
            String::from_utf8_lossy(&automatic.stderr)
        );
        assert_eq!(automatic.stdout, expected);

        let format = match explicit_format {
            InputFormat::Json => "json",
            InputFormat::Toon => "toon",
            _ => panic!("unexpected variant in test fixture"),
        };
        let explicit = tq(&["-i", format, "-c", "."], input.as_bytes());
        assert_eq!(
            explicit.code,
            0,
            "{}",
            String::from_utf8_lossy(&explicit.stderr)
        );
        assert_eq!(explicit.stdout, expected);
    }
}

#[test]
fn cursor_metadata_survives_automatic_document_evaluation() {
    let output = tq(
        &[
            "--allow-platform",
            "-i",
            "json",
            "-ojsonl",
            "input_line_number",
        ],
        b"1\n2\n",
    );
    assert_eq!(
        output.code,
        0,
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(output.stdout, b"1\n2\n");
}

#[test]
fn strict_json_stream_errors_after_preserving_prior_output() {
    let output = tq(&["-ijson", "-ojsonl", ".a"], b"{\"a\":1} junk\n{\"a\":2}\n");
    assert_ne!(output.code, 0);
    assert_eq!(output.stdout, b"1\n");
    assert!(String::from_utf8_lossy(&output.stderr).contains("input"));
}

#[test]
fn streaming_reports_count_completed_input_documents() {
    let directory = tempdir().unwrap();
    for (index, (plan, extra_args, input, documents)) in [
        (
            "events",
            &["--stream", "-ijson", "."][..],
            &b"[1,2]\n{}\n3\n"[..],
            3,
        ),
        ("events", &["--stream", "-ijson", "."][..], &b" \n"[..], 0),
        (
            "events",
            &["--stream", "-ijsonl", "."][..],
            &b"[1,2]\n{}\n"[..],
            2,
        ),
        (
            "events",
            &["--stream", "--seq", "."][..],
            &b"\x1e[1,2]\n\x1e{\n\x1e{}\n"[..],
            2,
        ),
        (
            "events",
            &["--stream", "-itoon", "."][..],
            &b"a: 1\n"[..],
            1,
        ),
        (
            "events",
            &["--stream", "--non-strict", "--toon-sequence-input", "."][..],
            &b"\x1ea: 1\n\x1ea: 2\n"[..],
            2,
        ),
        (
            "subtree",
            &["-ijson", ".items[].value"][..],
            &br#"{"items":[{"value":1}]} {"items":[{"value":2}]}"#[..],
            2,
        ),
        (
            "hybrid-streaming-blocking",
            &["-ijson", "[.items[].value] | sort"][..],
            &br#"{"items":[{"value":1}]} {"items":[{"value":2}]}"#[..],
            2,
        ),
    ]
    .into_iter()
    .enumerate()
    {
        let path = directory.path().join(format!("report-{index}.json"));
        let mut args = vec!["-ojson", "-c", "--report-file", path.to_str().unwrap()];
        args.extend_from_slice(extra_args);
        let output = tq(&args, input);
        assert_eq!(
            output.code,
            0,
            "{extra_args:?}: {:?}",
            String::from_utf8_lossy(&output.stderr)
        );

        let report: serde_json::Value = serde_json::from_slice(&fs::read(path).unwrap()).unwrap();
        assert_eq!(report["execution"]["plan"], plan, "{extra_args:?}");
        assert_eq!(report["documents"], documents, "{extra_args:?}");
        assert_eq!(report["observations"].as_array().unwrap().len(), 1);
    }
}

#[test]
fn event_plan_reports_input_vm_and_output_failures() {
    let directory = tempdir().unwrap();
    for (outcome, extra_args, input, stdout, results, documents) in [
        (
            "input-error",
            &["-ojson", "-c", "."][..],
            &b"1\n[2,"[..],
            &b"[[],1]\n[[0],2]\n"[..],
            2,
            1,
        ),
        (
            "resource-limit",
            &["-ojson", "--max-vm-steps", "1", "range(0; 2)"][..],
            &b"[1]"[..],
            &b""[..],
            0,
            0,
        ),
        (
            "output-error",
            &["-ojson", r#"error("event failure")"#][..],
            &b"[1]"[..],
            &b""[..],
            0,
            0,
        ),
        (
            "output-error",
            &["-otoon", "--unframed", "empty"][..],
            &b"[1]"[..],
            &b""[..],
            0,
            1,
        ),
    ] {
        let path = directory.path().join("report.json");
        let mut args = vec![
            "--stream",
            "-ijson",
            "--report-file",
            path.to_str().unwrap(),
        ];
        args.extend_from_slice(extra_args);
        let output = tq(&args, input);
        assert_eq!(output.code, 5, "{extra_args:?}");
        assert_eq!(output.stdout, stdout, "{extra_args:?}");

        let report: serde_json::Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
        assert_eq!(report["execution"]["plan"], "events");
        assert_eq!(report["execution"]["resource_outcome"], outcome);
        assert_eq!(report["documents"], documents, "{extra_args:?}");

        assert_eq!(report["results"], results);
        assert_eq!(report["output_bytes"], stdout.len());
        assert!(report["observations"][0]["steps"].as_u64().unwrap() > 0);
        fs::remove_file(path).unwrap();
    }
}

#[test]
fn stream_errors_enable_streaming_and_preserve_error_event_order() {
    let output = tq(
        &["--stream-errors", "-ijson", "-ojson", "-c", "."],
        b"[1, bad, 2]\n",
    );
    assert_eq!(
        output.code,
        0,
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(
        output.stdout,
        b"[[0],1]\n[\"Invalid numeric literal at line 1, column 8\",[1]]\n"
    );
}

#[test]
fn stream_errors_preserve_complete_documents_before_a_token_limit() {
    let output = tq(
        &[
            "--stream-errors",
            "-ijson",
            "-ojson",
            "-c",
            "--max-token-bytes",
            "4",
            ".",
        ],
        b"[1]\n[2]\n\"abcdef\"",
    );
    assert_eq!(output.code, 5);
    assert_eq!(output.stdout, b"[[0],1]\n[[0]]\n[[0],2]\n[[0]]\n");
    assert!(String::from_utf8_lossy(&output.stderr).contains("token-bytes"));
}

#[test]
fn stream_reduce_consumes_event_values_through_inputs() {
    let output = tq(
        &[
            "-n",
            "--stream",
            "--input-format",
            "json",
            "--output-format",
            "json",
            "--compact-output",
            "reduce inputs as $event (0; . + 1)",
        ],
        b"[1,2]\n",
    );
    assert_eq!(
        output.code,
        0,
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(output.stdout, b"3\n");
    assert_eq!(output.stderr, <[u8; 0]>::default());
}

#[test]
fn compact_json_sequence_uses_rs_framing() {
    let output = tq(&["--seq", "-c", "."], b"\x1e1\n\x1e{\"a\":2}\n");
    assert_eq!(
        output.code,
        0,
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(output.stdout, b"\x1e1\n\x1e{\"a\":2}\n");
}

#[test]
fn json_sequence_explicit_json_output_keeps_rs_prefixes() {
    for arguments in [
        &["--seq", "-o", "json", "."][..],
        &["-o", "json", "--seq", "."][..],
    ] {
        let output = tq(arguments, b"\x1e1\n\x1e{\"a\":2}\n");
        assert_eq!(
            output.code,
            0,
            "{arguments:?}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        assert_eq!(
            output.stdout, b"\x1e1\n\x1e{\n  \"a\": 2\n}\n",
            "{arguments:?}"
        );
    }
}

#[test]
fn json_sequence_input_is_independent_of_toon_output_selection() {
    let input = b"\x1e1\n\x1e2\n";
    for arguments in [
        &["--seq", "-i", "json", "."][..],
        &["--seq", "-i", "json", "-o", "toon", "."][..],
    ] {
        let output = tq(arguments, input);
        assert_eq!(
            output.code,
            0,
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        assert_eq!(output.stdout, b"\x1e1\n\x1e2\n");
    }
}

#[test]
fn json_sequence_recovers_at_the_next_record_separator() {
    let output = tq(&["--seq", "-c", "."], b"\x1e1\n\x1ebad\n\x1e2\n");
    assert_eq!(
        output.code,
        0,
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(output.stdout, b"\x1e1\n\x1e2\n");
    assert!(
        String::from_utf8_lossy(&output.stderr)
            .contains("Invalid numeric literal at line 3, column 0 (need RS to resync)")
    );
}

#[test]
fn json_sequence_matches_jq_structured_recovery_diagnostics() {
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
            b"\x1e{\"a\" 1}\n\x1e2\n".as_slice(),
            "Expected separator between values at line 1, column 8 (need RS to resync)",
        ),
    ] {
        let output = tq(&["--seq", "-c", "."], input);
        assert_eq!(
            output.code,
            0,
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        assert_eq!(output.stdout, b"\x1e2\n");
        assert_eq!(
            String::from_utf8_lossy(&output.stderr),
            format!("tq: ignoring parse error: {expected}\n")
        );
    }
}

#[test]
fn json_sequence_ignores_prefix_noise_and_reports_truncated_numbers() {
    let prefixed = tq(&["--seq", "-c", "."], b"noise\x1e1\n\x1e2\n");
    assert_eq!(
        prefixed.code,
        0,
        "{}",
        String::from_utf8_lossy(&prefixed.stderr)
    );
    assert_eq!(prefixed.stdout, b"\x1e1\n\x1e2\n");

    let truncated = tq(&["--seq", "-c", "."], b"\x1e1");
    assert_eq!(truncated.code, 0);
    assert_eq!(truncated.stdout, <[u8; 0]>::default());
    assert!(String::from_utf8_lossy(&truncated.stderr).contains("truncated"));

    let empty = tq(&["--seq", "-c", "."], b"");
    assert_eq!(empty.code, 0);
    assert_eq!(empty.stdout, <[u8; 0]>::default());
    assert_eq!(empty.stderr, <[u8; 0]>::default());
}

#[test]
fn json_sequence_tracks_physical_line_at_record_end() {
    let output = tq(
        &[
            "--allow-platform",
            "--seq",
            "-i",
            "json",
            "-o",
            "jsonl",
            "-c",
            "input_line_number",
        ],
        b"\x1e[\n1\n]\n\x1e3\n",
    );
    assert_eq!(
        output.code,
        0,
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(output.stdout, b"3\n4\n");
}

#[test]
fn json_sequence_slurp_recovers_and_preserves_prior_values() {
    let output = tq(
        &["--seq", "-s", "-i", "json", "-o", "jsonl", "-c", "."],
        b"\x1e1\n\x1ebad\n\x1e2\n",
    );
    assert_eq!(
        output.code,
        0,
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(output.stdout, b"[1,2]\n");
    assert!(
        String::from_utf8_lossy(&output.stderr)
            .contains("Invalid numeric literal at line 3, column 0 (need RS to resync)")
    );
}

#[cfg(unix)]
#[test]
fn json_sequence_cursor_returns_before_stdin_eof() {
    let mut child = Command::new(env!("CARGO_BIN_EXE_tq"))
        .args(["--seq", "-n", "-i", "json", "-o", "jsonl", "input"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn tq");
    child
        .stdin
        .as_mut()
        .expect("stdin")
        .write_all(b"\x1e1\n")
        .expect("write one sequence record without closing stdin");

    let deadline = Instant::now()
        .checked_add(Duration::from_secs(2))
        .expect("test timeout fits the monotonic clock");
    loop {
        if let Some(status) = child.try_wait().expect("poll tq") {
            assert!(status.success(), "tq exited with {status}");
            break;
        }
        if Instant::now() >= deadline {
            let _ = child.kill();
            let _ = child.wait();
            panic!("JSON sequence cursor waited for stdin EOF");
        }
        thread::sleep(Duration::from_millis(10));
    }

    let output = child.wait_with_output().expect("collect tq output");
    assert_eq!(output.stdout, b"1\n");
    assert_eq!(output.stderr, <[u8; 0]>::default());
}

#[test]
fn json_sequence_allows_multiple_values_inside_one_rs_record() {
    let output = tq(&["--seq", "-ijson", "-c", "."], b"\x1e1\n2\n\x1e3\n");
    assert_eq!(
        output.code,
        0,
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(output.stdout, b"\x1e1\n\x1e2\n\x1e3\n");
    assert_eq!(output.stderr, <[u8; 0]>::default());
}

#[test]
fn json_sequence_whitespace_terminates_a_numeric_record() {
    let output = tq(&["--seq", "-ijson", "-c", "."], b"\x1e1 \x1e4\n");
    assert_eq!(
        output.code,
        0,
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(output.stdout, b"\x1e1\n\x1e4\n");
    assert_eq!(output.stderr, <[u8; 0]>::default());
}

#[test]
fn json_sequence_rejects_unterminated_numeric_after_leading_whitespace() {
    let output = tq(&["--seq", "-ijson", "-c", "."], b"\x1e 123\x1e4\n");
    assert_eq!(
        output.code,
        0,
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(output.stdout, b"\x1e4\n");
    assert!(String::from_utf8_lossy(&output.stderr).contains("truncated"));
}

#[test]
fn json_sequence_rejects_non_json_whitespace_and_malformed_scalar_boundaries() {
    for input in [
        b"\x1etrue\x0bfalse\n\x1e4\n".as_slice(),
        b"\x1e1\x0c2\n\x1e4\n".as_slice(),
        b"\x1etruefalse\n\x1e4\n".as_slice(),
    ] {
        let output = tq(&["--seq", "-ijson", "-o", "jsonl", "-c", "."], input);
        assert_eq!(
            output.code,
            0,
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        assert_eq!(output.stdout, b"4\n");
        assert!(String::from_utf8_lossy(&output.stderr).contains("at line"));
    }
    let output = tq(
        &["--seq", "-ijson", "-o", "jsonl", "-c", "."],
        b"\x1e1\n2\n\x1e4\n",
    );
    assert_eq!(
        output.code,
        0,
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(output.stdout, b"1\n2\n4\n");
    assert_eq!(output.stderr, <[u8; 0]>::default());
}

#[cfg(unix)]
#[test]
fn json_sequence_cursor_emits_complete_object_before_stdin_eof() {
    let mut child = Command::new(env!("CARGO_BIN_EXE_tq"))
        .args(["--seq", "-n", "-i", "json", "-o", "jsonl", "input"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn tq");
    child
        .stdin
        .as_mut()
        .expect("stdin")
        .write_all(b"\x1e{\"a\":1}")
        .expect("write complete object without closing stdin");

    let deadline = Instant::now()
        .checked_add(Duration::from_secs(2))
        .expect("test timeout fits the monotonic clock");
    loop {
        if let Some(status) = child.try_wait().expect("poll tq") {
            assert!(status.success(), "tq exited with {status}");
            break;
        }
        if Instant::now() >= deadline {
            let _ = child.kill();
            let _ = child.wait();
            panic!("complete JSON sequence object waited for stdin EOF");
        }
        thread::sleep(Duration::from_millis(10));
    }

    let output = child.wait_with_output().expect("collect tq output");
    assert_eq!(output.stdout, b"{\"a\":1}\n");
    assert_eq!(output.stderr, <[u8; 0]>::default());
}

#[test]
fn seq_without_json_output_keeps_native_toon_sequence() {
    let output = tq(&["--seq", "."], b"\x1e{\"a\":1}\n");
    assert_eq!(
        output.code,
        0,
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(output.stdout, b"\x1ea: 1\n");
}
