---
type: Report
title: jq regex, date, and platform compatibility
description: Safe-library behavior, resource limits, and ambient capability controls.
generated: { by: codex/gpt-6.2-sol, at: 2026-11-29T07:48:04Z }
---

# jq regex, date, and platform compatibility

## Reviewed baseline

The cases cover syntax, Unicode scalar offsets, optional captures, match order,
flags, splitting and substitution, UTC arrays, epoch ranges, environment shape,
and input metadata. The exploratory run used jq 1.7.1. The full campaign uses
pinned jq 1.8.2 reference binaries and records each executable, build, runtime,
and target identity in the generated campaign report. Earlier jq 1.8.1
checkpoints remain historical; they do not renew current acceptance or
identity-bound disparity approvals.

## Selected dependencies and limits

`tq` uses `fancy-regex` 0.19.2 for the jq-compatible regex surface and Jiff
0.2.37 for UTC-first date/time conversion. `fancy-regex` is a safe Rust
backtracking engine, so every compiled pattern receives an explicit
backtracking limit plus compiled/delegated-size limits. The VM also checks
input/pattern bytes, match and replacement counts, retained output, and
cancellation between bounded engine calls. The CLI maps
`--max-token-bytes` to the pattern limit and `--max-input-bytes` to the
searched-input limit; these are resource envelopes, not wall-clock
guarantees.

- Supported built-ins: `test`, `match`, `capture`, `scan`, `split`, `splits`, `sub`, and `gsub`.
- Supported flags: `g`, `i`, `m`, `s`, `p`, `x`, `n`, and `l`.
- Array pattern/flag forms are accepted only by operations that document them.
- `l` selects the longest match using bounded endpoint searches.
- Finite pattern-consumption bounds reduce the search; unknown or unbounded patterns retain the bounded fallback.
- The initial presence scan is bounded by input size and engine limits.
- Repeated candidate searches also spend a cumulative work budget; large inputs can exhaust it even within the input-byte limit.
- Whole-pattern recursion with `l` remains unsupported.
- Other syntax is parsed by the Rust engine; rejected syntax produces a pattern error.
- `m` matches jq's dot-newline behavior; `s` retains single-line anchors; `p` combines both.
- Offsets and lengths count Unicode scalar values.

Compatibility reports distinguish these error classes:

- `unsupported-capability`: whole-pattern recursion with longest-match mode.
- `resource`: configured regex limits, including longest-match search work.
- `runtime-range`: portable date bounds.
- `runtime-policy`: denied ambient effects.

## Date and time policy

The ambient-access defaults below match the implementation and synchronized
main CLI spec: process invocations admit these effects by default; embedded
callers retain explicit capability controls.

UTC behavior does not depend on the host. `fromdate`, `fromdateiso8601`, `todate`,
`todateiso8601`, `gmtime`, `mktime`, `strptime`, and `strftime` use a reviewed
range from `0000-01-01T00:00:00Z` through
`9999-12-30T22:00:00.999999999Z` and return stable range/type errors.
Broken-down arrays use jq's zero-based month and year-day plus Sunday-based
weekday fields.

`localtime`, `strflocaltime`, and `now` read platform state. The current process
CLI implementation permits this access by default. Embedded callers can deny
platform access with an explicit `CapabilityPolicy`;
denied evaluation does not consult the clock or timezone. Local results use the
release host's configured timezone and are
classified as platform-dependent in the compatibility catalog. UTC/date
conversion remains safe Rust through Jiff; no C/FFI or `unsafe` exception is
used.
Run the UTC boundary and ambient-policy checks locally during PR preflight:

```console
cargo test -p tq-core regex_date_platform_release_host_contract
cargo test -p tq-cli ambient
```

The reusable `.github/workflows/regex-date-platform.yml` workflow runs the
Linux/macOS checks and supports manual runs. Workflow coverage alone does not
establish final acceptance. The user superseded the earlier Windows deferral:
the active change requires fresh native jq 1.8.2 evidence on local macOS,
ironhide Linux x86_64, and smokescreen Windows 11 Pro
`x86_64-pc-windows-msvc`. Windows acceptance must execute native Windows jq/tq
binaries in native PowerShell, including applicable shell, binary/newline,
date/environment, and metadata witnesses. SSH into WSL, cross-compilation,
and non-Windows PowerShell do not count. Missing evidence blocks completion;
Windows test definitions alone do not establish compatibility.

Native Windows compatibility capture is implemented with overlapped named
pipes and JobObjects. Native CPU/RSS accounting uses a retained exact-child
handle for `GetProcessTimes` and `PeakWorkingSetSize`, with a surviving
isolated worker. Validation remains incomplete: separate control executions
vary in 15.625 ms CPU quanta, with differences up to 62.5 ms exceeding the
unchanged 20 ms check. Issue #31 remains open and no performance acceptance is
claimed. WSL results, wall time, or placeholder zeros cannot replace native
resource validation. Strict-report differences remain differences, not exact
matches; no new math disparity or renewed approval is authorized.

The user disabled Smart App Control on development-only smokescreen and
reported native launch verified with state `0`. No further security changes
are needed; this launch prerequisite does not establish acceptance.

## Environment and input metadata

The current process CLI implementation permits `env`, `$ENV`, `input_filename`,
and `input_line_number` without extra flags. Embedded callers must use
`parse_args_with_policy` with an explicit `CapabilityPolicy` to deny environment
or platform access. Supplying custom stdio to `run_with_io` does not itself
disable those capabilities. Policy denial wins even when a command requests
`--allow-environment` or `--allow-platform`; `input_line_number` needs no ambient
capability.

Policy failures name only the requested operation and policy class. Reports do
not serialize environment values unless the query returns them. Compatibility
cases inspect only object shape and the presence of a fixed campaign sentinel.

`$__loc__` does not require an ambient capability. It returns an ordered object
with `file` and one-based `line` fields for the reference in the query source.
Inline CLI filters use `<top-level>`. Filter files and imported modules use
their path identity, and references inside definitions report the definition
line rather than the call site.

For multi-document decoded input, `input_line_number` reports the one-based
line at the end of each decoded document. The shared input cursor updates source
identity and physical line metadata as it consumes records, including reads
through `input` and `inputs`. Native target and non-Unicode environment
behavior still require platform-specific evidence; an unverified target is not
an accepted disparity.
