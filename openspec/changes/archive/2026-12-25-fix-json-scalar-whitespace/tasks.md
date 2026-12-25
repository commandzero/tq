## 1. Regression coverage

- [x] 1.1 Reproduce the missing-LF failure and test automatic, explicit and passthrough modes across scalar types and prefixes.
- [x] 1.2 Check native TOON, Unicode whitespace, non-finite tokens and exact passthrough bytes with CLI tests.

## 2. Detection

- [x] 2.1 Update the shared probe and verify the scalar matrix and existing format tests pass.

## 3. Adapter responsibilities

- [x] 3.1 Separate probing from decoding and compare bounded decisions, offsets, replay and errors against the original implementation with the scalar fix.
- [x] 3.2 Separate JSON sequence scanning, buffering and recovery. Verify early delivery, escape handling, frame limits, compaction and diagnostics.
- [x] 3.3 Recheck the complete change with repository preflight, strict OpenSpec validation, independent review and per-file Code Health measurements.
