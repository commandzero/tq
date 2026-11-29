# jq Regex, Date, and Platform Specification

## Purpose

Define bounded jq-compatible regex and UTC date/time behavior alongside
explicitly governed environment and platform-dependent built-ins.

## Requirements

The matching requirements below are subject to the reviewed safe-library disparity contract in `cross-tool-compatibility`. Use existing Rust libraries through safe APIs; do not introduce native FFI engines or unsafe bridges for exact matching. Test actual engine work limits and cancellation between bounded operations. Document measured syntax, match-selection, platform, and cancellation limitations without treating them as exact matches or permitting unbounded hostile-pattern execution.

### Requirement: Regex built-ins
The system SHALL provide bounded jq-compatible `test`, `match`, `capture`, `scan`, `split`, `splits`, `sub`, and `gsub`, including every argument form and flag combination documented by the pinned manual. Array-supplied pattern/flag forms, null flags, scoped inline flags, extended-mode whitespace, longest-match mode, multiline/singleline behavior, and empty-match suppression SHALL follow jq. Offsets and lengths SHALL use jq's Unicode units. Replacement filters SHALL preserve capture scope, generator cardinality, and ordering rather than silently selecting a single replacement.

#### Scenario: Regex match and captures
- **WHEN** a supported pattern and flags are applied to a string
- **THEN** matches, offsets, captures, null captures, and ordering satisfy the reviewed jq contract

#### Scenario: Unsupported or excessive regex
- **WHEN** the pinned reference rejects a pattern or configured work/input limits are exceeded
- **THEN** execution returns the corresponding regex error or a stable resource diagnostic; documented jq syntax is not rejected merely because the previous engine lacked it

#### Scenario: Array and null argument forms
- **WHEN** a manual case calls `match(["foo", "ig"])`, `test(["foo"])`, or `split(", *"; null)`
- **THEN** argument interpretation, output shape, and ordering match jq

#### Scenario: Inline flags and longest mode
- **WHEN** a pattern uses scoped `(?i)`/`(?-i)`, extended whitespace handling, or flag `l`
- **THEN** it follows jq's match selection and scope rules rather than accepting an engine-specific approximation

#### Scenario: Replacement generator
- **WHEN** `[gsub("p"; "a", "b")]` or a capture-based `sub` emits multiple replacement choices
- **THEN** jq's complete output sequence is preserved, including empty branches and errors

### Requirement: Date and platform built-ins
The system SHALL provide the pinned manual's date/time behavior and policy-governed environment/platform I/O with explicit platform identities. The CLI SHALL permit the documented ambient operations by default; library callers SHALL retain denial controls. `input_filename` and `input_line_number` SHALL report the current consumed input's metadata, including values consumed by `input` and `inputs`, rather than retaining the first input's location. Clock and local-time tests SHALL use a controlled platform contract rather than literal wall-clock equality between separate processes. Native acceptance SHALL require fresh matched jq 1.8.2 evidence on local macOS, ironhide Linux x86_64, and smokescreen Windows 11 Pro `x86_64-pc-windows-msvc` through native PowerShell, as required by `cross-tool-compatibility`. Implementation/evidence closeout SHALL retain final-candidate native execution/reference evidence on these hosts, refreshed where identity cannot be proved. Only the enumerated Windows newline contracts in the `cross-tool-compatibility` closeout map are transferred to #69; no date/time, ambient-policy, or metadata implementation requirement is otherwise deferred. SSH into WSL and non-Windows execution SHALL NOT qualify. Missing native evidence SHALL remain incomplete, not an accepted platform disparity. Transferred differences retain their actual verdicts and SHALL NOT establish native acceptance or either manual gate pass.

#### Scenario: UTC round trip
- **WHEN** an admitted timestamp is parsed, converted, and formatted in UTC
- **THEN** the result matches the pinned jq build on the same platform

#### Scenario: Ambient access denied
- **WHEN** an embedded query requests environment or platform I/O disallowed by policy
- **THEN** it fails without exposing ambient data in diagnostics or reports

#### Scenario: Remaining input changes location
- **WHEN** a filter consumes another line or file through `input` or `inputs`
- **THEN** subsequent metadata queries identify the same source and line as jq

#### Scenario: Input line number with platform access denied
- **WHEN** a query requests `input_line_number` for active input and platform access is not admitted
- **THEN** evaluation returns the input context's line number instead of a capability-policy error

#### Scenario: Input line number unavailable
- **WHEN** a library evaluation requests `input_line_number` without active or supplied input context
- **THEN** evaluation returns a metadata-unavailable error rather than a platform capability-policy error

#### Scenario: Platform-specific date behavior
- **WHEN** a manual date format depends on the C library or timezone
- **THEN** the gate compares matched platform settings and preserves any reference error as an executable contract

#### Scenario: Native Windows date and metadata acceptance
- **WHEN** date/time, environment-policy, filename, and physical-line cases execute on smokescreen
- **THEN** native Windows jq 1.8.2 and tq observations from PowerShell retain reference/target identity and binary/newline behavior, without using WSL evidence or treating the implemented capture backend as completed acceptance; strict-report differences remain differences, not exact matches

### Requirement: JSON input line counter
When a filter observes `input_line_number` during ordinary JSON document input, the CLI SHALL report the jq line counter for the current source. An input line increments the counter when its terminating LF is read. JSON parser diagnostics SHALL retain the parser's physical source positions. Queries that do not observe this metadata SHALL retain their ordinary input demand.

#### Scenario: Unterminated final JSON line
- **WHEN** a JSON stream ends with a complete value on a line without a terminating LF
- **THEN** `input_line_number` reports the number of LF-terminated lines read in that source and the final value is still available to the filter

#### Scenario: Cursor reads the next JSON value
- **WHEN** a filter consumes JSON through `input` or `inputs` and then reads the line number
- **THEN** the line counter describes the most recently supplied value, including an unterminated final line
