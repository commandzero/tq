## 1. JSON input line metadata

- [x] 1.1 Match jq on terminated and unterminated JSON input across direct evaluation and the pull cursor.
- [x] 1.2 Verify the line counter against jq and check that ordinary queries retain their input demand.

## 2. JSON identity transcode

- [x] 2.1 Normalize repeated JSON keys in bounded transcode preparation and expose the selected policy.
- [x] 2.2 Verify key order and nested replacements across output framing modes and retain strict TOON rejection.

Verification includes the CLI `input_streams` and `json_root_boundaries` suites, the runner's transcode regression tests, the format-level `transcode` suite, and paired jq 1.8.2 replays across EOF and UTF-8 read boundaries.
