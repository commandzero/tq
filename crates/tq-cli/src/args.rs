//! Dependency-light jq-shaped command parser with pre-input validation.

use std::{collections::BTreeSet, ffi::OsString, fmt::Write as _, path::PathBuf};

use thiserror::Error;
use tq_formats::{InputFormat, JsonIndent, NativeFormat, OutputFormat, ToonFraming};
use tq_toon::{Delimiter, WriterConfig};

use crate::memory_budget;

/// Top-level CLI action.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Command {
    /// Compile and run a filter.
    Run(Box<RunOptions>),
    /// Print generated compatibility coverage.
    Compatibility,
    /// Print stable help.
    Help,
    /// Print version targets and revision.
    Version,
    /// Print stable build and capability information.
    BuildConfiguration,
    /// Execute jq's line-oriented test file format through tq.
    RunTests(Option<PathBuf>),
}

/// Query source selection.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum FilterSource {
    /// Positional query text.
    Inline(String),
    /// Query loaded from a file.
    File(PathBuf),
}

/// Explain report encoding.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ExplainFormat {
    /// Human-readable report.
    Human,
    /// Machine-readable JSON report.
    Json,
}

/// External argument parser.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ExternalArgumentKind {
    /// Literal string.
    String,
    /// JSON value.
    Json,
    /// TOON value.
    Toon,
    /// Entire UTF-8 file contents.
    RawFile,
    /// Ordered JSON texts collected into an array.
    SlurpFile,
}

/// Parser for argv values consumed after `--args` or `--jsonargs`.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PositionalArgumentKind {
    /// Preserve each argv value as a string.
    String,
    /// Decode each argv value as one JSON text.
    Json,
}

/// One positional argument and the parser selected when it was consumed.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct PositionalArgument {
    /// Original argv value.
    pub value: String,
    /// String or JSON decoding selected for this value.
    pub kind: PositionalArgumentKind,
}

/// Format-independent terminal color selection.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum ColorMode {
    /// Use terminal/environment policy at the process boundary.
    #[default]
    Auto,
    /// Emit tq's stable ANSI palette.
    Always,
    /// Never emit ANSI escapes.
    Never,
}

/// Ambient capability policy for library callers.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[allow(
    clippy::struct_excessive_bools,
    reason = "independent ambient authorities remain explicit and denyable"
)]
pub struct CapabilityPolicy {
    /// Permit filter, input, argument, and report file access.
    pub filesystem: bool,
    /// Permit ambient environment inspection.
    pub environment: bool,
    /// Permit ambient terminal inspection and explicit color.
    pub terminal: bool,
    /// Permit clock, local-timezone, and input-source metadata inspection.
    pub platform: bool,
}

impl Default for CapabilityPolicy {
    fn default() -> Self {
        Self {
            filesystem: true,
            environment: true,
            terminal: true,
            platform: true,
        }
    }
}

/// One CLI variable declaration.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ExternalArgument {
    /// Variable name without `$`.
    pub name: String,
    /// Unparsed CLI value.
    pub value: String,
    /// Parser selected by the option.
    pub kind: ExternalArgumentKind,
}

/// Coherent untrusted-input, evaluation, and output resource envelope.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ResourceLimits {
    /// Maximum bytes read from one input source.
    pub input_bytes: u64,
    /// Maximum payload bytes in one RS recovery segment.
    pub frame_bytes: usize,
    /// Maximum delimited fields or active TOON sibling/schema names.
    pub fields: usize,
    /// Maximum structured nesting depth.
    pub depth: usize,
    /// Maximum bytes in one scalar/key token.
    pub token_bytes: usize,
    /// Maximum bytes in one physical TOON line.
    pub line_bytes: usize,
    /// Maximum format-detection lookahead bytes.
    pub lookahead_bytes: usize,
    /// Maximum VM work per input document or stream record.
    pub vm_steps: u64,
    /// Maximum emitted results across the invocation.
    pub results: u64,
    /// Maximum bytes written to stdout.
    pub output_bytes: u64,
    /// Aggregate in-memory object/array replay and schema preparation bytes.
    pub preparation_memory_bytes: usize,
    /// Maximum values in one hybrid preparation batch.
    pub hybrid_batch_values: usize,
    /// Maximum hybrid worker batches simultaneously in flight.
    pub hybrid_in_flight_batches: usize,
    /// Maximum estimated hybrid worker bytes simultaneously in flight.
    pub hybrid_in_flight_bytes: usize,
    /// Maximum elements in one parallel selected-decode batch.
    pub decode_batch_values: usize,
    /// Target maximum encoded bytes in one parallel selected-decode batch.
    pub decode_batch_bytes: usize,
    /// Maximum selected-decode batches simultaneously in flight.
    pub decode_in_flight_batches: usize,
    /// Maximum selected-decode source bytes simultaneously in flight.
    pub decode_in_flight_bytes: usize,
    /// Aggregate disk-backed preparation and publication spool bytes.
    pub spool_bytes: u64,
}

impl Default for ResourceLimits {
    fn default() -> Self {
        Self {
            input_bytes: 2 * 1024 * 1024 * 1024,
            frame_bytes: 2 * 1024 * 1024 * 1024,
            fields: 65_536,
            depth: 256,
            token_bytes: 8 * 1024 * 1024,
            line_bytes: 16 * 1024 * 1024,
            lookahead_bytes: 64 * 1024,
            vm_steps: 10_000_000,
            results: 100_000_000,
            output_bytes: 8 * 1024 * 1024 * 1024,
            preparation_memory_bytes: 8 * 1024 * 1024,
            hybrid_batch_values: 16 * 1024,
            hybrid_in_flight_batches: 4,
            hybrid_in_flight_bytes: 8 * 1024 * 1024,
            decode_batch_values: 4 * 1024,
            decode_batch_bytes: 2 * 1024 * 1024,
            decode_in_flight_batches: 32,
            decode_in_flight_bytes: 64 * 1024 * 1024,
            spool_bytes: 8 * 1024 * 1024 * 1024,
        }
    }
}

impl ResourceLimits {
    /// Builds invocation defaults, adapting only the three memory ceilings.
    ///
    /// `Default` intentionally remains deterministic for library callers;
    /// this seam is used by the CLI parser once, before options are applied.
    #[must_use]
    pub(crate) fn for_cli(available_memory: Option<u64>) -> Self {
        let mut limits = Self::default();
        if let Some(available_memory) = available_memory {
            let available = usize::try_from(available_memory).unwrap_or(usize::MAX);
            limits.preparation_memory_bytes = available / 8;
            limits.hybrid_in_flight_bytes = available / 32;
            limits.decode_in_flight_bytes = available / 32;
        }
        limits
    }
}

/// Internal execution selection for differential tests and benchmarks.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
#[doc(hidden)]
pub enum ExecutionOverride {
    /// Use analyzed automatic plan selection.
    #[default]
    Automatic,
    /// Force retained document execution for differential tests and benchmarks.
    Document,
}

/// Validated run configuration.
#[derive(Clone, Debug, Eq, PartialEq)]
#[allow(
    clippy::struct_excessive_bools,
    reason = "independent jq-compatible CLI switches remain observable after validation"
)]
pub struct RunOptions {
    /// Internal differential-test and benchmark plan override.
    #[doc(hidden)]
    pub execution_override: ExecutionOverride,
    /// Query source.
    pub filter: FilterSource,
    /// Ordered paths, with `-` denoting stdin.
    pub files: Vec<PathBuf>,
    /// Explicit jq module search roots, in command-line order.
    pub module_paths: Vec<PathBuf>,
    /// Input parser override/detection mode.
    pub input_format: InputFormat,
    /// Structured output syntax.
    pub output_format: OutputFormat,
    /// TOON framing.
    pub framing: ToonFraming,
    /// Request sequence framing with `--seq`; JSON output opts into JSON sequences.
    pub json_sequence: bool,
    /// Raw string output.
    pub raw_output: bool,
    /// Suppress raw-output separators.
    pub join_output: bool,
    /// Separate raw outputs with NUL and reject NUL-containing strings.
    pub raw_output0: bool,
    /// Run once with null and do not consume structured input.
    pub null_input: bool,
    /// Supply physical input lines as strings.
    pub raw_input: bool,
    /// Collect inputs into one array/string.
    pub slurp: bool,
    /// Request jq path/value stream input.
    pub stream: bool,
    /// Turn stream parse failures into values.
    pub stream_errors: bool,
    /// Pass a source through byte-for-byte when structured parsing rejects it.
    pub proxy_on_error: bool,
    /// Track jq-compatible last-result status.
    pub exit_status: bool,
    /// TOON strictness.
    pub strict: bool,
    /// Reject output normalizations that change the shared value on re-read.
    pub strict_conversion: bool,
    /// JSON pretty-print mode.
    pub pretty_json: bool,
    /// JSON indentation style.
    pub json_indent: JsonIndent,
    /// Escape all non-ASCII JSON output.
    pub ascii_output: bool,
    /// Recursively sort object keys before encoding.
    pub sort_keys: bool,
    /// ANSI color policy for every supported output format.
    pub color: ColorMode,
    /// Flush after every complete emitted result.
    pub unbuffered: bool,
    /// Platform binary-output request.
    pub binary: bool,
    /// Query may inspect an explicitly admitted environment snapshot.
    pub allow_environment: bool,
    /// Query may inspect clock, timezone, and input-source metadata.
    pub allow_platform: bool,
    /// Canonical TOON writer controls.
    pub toon_writer: WriterConfig,
    /// External variables in declaration order.
    pub arguments: Vec<ExternalArgument>,
    /// Ordered argv values exposed through `$ARGS.positional`, with their
    /// parser selection retained per value.
    pub positional_arguments: Vec<PositionalArgument>,
    /// Optional analysis report.
    pub explain: Option<ExplainFormat>,
    /// Optional trace entry cap.
    pub trace_limit: usize,
    /// Optional machine report file.
    pub report_file: Option<PathBuf>,
    /// Invocation resource envelope.
    pub limits: ResourceLimits,
    /// Library-controlled ambient integration policy.
    pub capability_policy: CapabilityPolicy,
}

/// Stable CLI parse/validation failure.
#[derive(Clone, Debug, Error, Eq, PartialEq)]
pub enum CliError {
    /// An option is not recognized in the MVP.
    #[error("unsupported option '{0}'")]
    Unsupported(String),
    /// Required option value is absent.
    #[error("option '{0}' requires a value")]
    MissingValue(String),
    /// Option value is invalid.
    #[error("invalid value '{value}' for option '{option}'")]
    InvalidValue {
        /// Option spelling.
        option: String,
        /// Rejected value.
        value: String,
    },
    /// Positional/filter selection is invalid.
    #[error("{0}")]
    Usage(String),
    /// Options are individually valid but incompatible.
    #[error("incompatible options: {0}")]
    Incompatible(String),
}

#[derive(Clone, Copy)]
struct OptionSpec {
    short: Option<char>,
    syntax: &'static str,
    value: bool,
    description: &'static str,
}

const OPTION_REGISTRY: &[OptionSpec] = &[
    OptionSpec {
        short: Some('i'),
        syntax: "-i, --input-format FORMAT",
        value: true,
        description: "select automatic detection or an input format (see Formats below)",
    },
    OptionSpec {
        short: Some('o'),
        syntax: "-o, --output-format FORMAT",
        value: true,
        description: "select TOON (default) or another output format (see Formats below)",
    },
    OptionSpec {
        short: Some('n'),
        syntax: "-n, --null-input",
        value: false,
        description: "run once with null input",
    },
    OptionSpec {
        short: Some('R'),
        syntax: "-R, --raw-input",
        value: false,
        description: "read physical lines as strings",
    },
    OptionSpec {
        short: Some('s'),
        syntax: "-s, --slurp",
        value: false,
        description: "collect ordered inputs and run once",
    },
    OptionSpec {
        short: Some('c'),
        syntax: "-c, --compact-output",
        value: false,
        description: "emit compact JSON",
    },
    OptionSpec {
        short: Some('r'),
        syntax: "-r, --raw-output",
        value: false,
        description: "emit strings without JSON quotes",
    },
    OptionSpec {
        short: None,
        syntax: "--raw-output0",
        value: false,
        description: "emit NUL-separated raw outputs",
    },
    OptionSpec {
        short: Some('j'),
        syntax: "-j, --join-output",
        value: false,
        description: "emit raw output without separators",
    },
    OptionSpec {
        short: Some('a'),
        syntax: "-a, --ascii-output",
        value: false,
        description: "escape non-ASCII JSON output",
    },
    OptionSpec {
        short: Some('S'),
        syntax: "-S, --sort-keys",
        value: false,
        description: "sort object keys recursively",
    },
    OptionSpec {
        short: Some('C'),
        syntax: "-C, --color-output",
        value: false,
        description: "force ANSI color for any output format (TQ_COLORS/JQ_COLORS supported)",
    },
    OptionSpec {
        short: Some('M'),
        syntax: "-M, --monochrome-output",
        value: false,
        description: "disable ANSI color",
    },
    OptionSpec {
        short: None,
        syntax: "--tab",
        value: false,
        description: "indent JSON with tabs",
    },
    OptionSpec {
        short: None,
        syntax: "--indent N",
        value: true,
        description: "indent structured output",
    },
    OptionSpec {
        short: None,
        syntax: "--unbuffered",
        value: false,
        description: "flush after every output",
    },
    OptionSpec {
        short: None,
        syntax: "--allow-environment",
        value: false,
        description: "admit environment access for embedded callers; enabled by the CLI",
    },
    OptionSpec {
        short: None,
        syntax: "--allow-platform",
        value: false,
        description: "admit platform access for embedded callers; enabled by the CLI",
    },
    OptionSpec {
        short: None,
        syntax: "--stream",
        value: false,
        description: "read path/value events",
    },
    OptionSpec {
        short: None,
        syntax: "--stream-errors",
        value: false,
        description: "report stream parse errors as values",
    },
    OptionSpec {
        short: Some('x'),
        syntax: "-x, --proxy-on-error",
        value: false,
        description: "pass through sources rejected by structured parsing",
    },
    OptionSpec {
        short: None,
        syntax: "--seq",
        value: false,
        description: "use sequence framing (TOON by default; JSON with -o json or -c)",
    },
    OptionSpec {
        short: None,
        syntax: "--strict-conversion",
        value: false,
        description: "reject native output that loses shared-value semantics",
    },
    OptionSpec {
        short: Some('f'),
        syntax: "-f, --from-file FILE",
        value: true,
        description: "load filter from a file",
    },
    OptionSpec {
        short: Some('L'),
        syntax: "-L, --library-path DIR",
        value: true,
        description: "add an explicit jq module search path",
    },
    OptionSpec {
        short: None,
        syntax: "--arg NAME VALUE",
        value: true,
        description: "bind a string variable",
    },
    OptionSpec {
        short: None,
        syntax: "--argjson NAME JSON",
        value: true,
        description: "bind a JSON variable",
    },
    OptionSpec {
        short: None,
        syntax: "--argtoon NAME TOON",
        value: true,
        description: "bind a TOON variable",
    },
    OptionSpec {
        short: None,
        syntax: "--slurpfile NAME FILE",
        value: true,
        description: "bind JSON texts as an array",
    },
    OptionSpec {
        short: None,
        syntax: "--rawfile NAME FILE",
        value: true,
        description: "bind complete UTF-8 file text",
    },
    OptionSpec {
        short: None,
        syntax: "--args",
        value: false,
        description: "bind remaining argv strings",
    },
    OptionSpec {
        short: None,
        syntax: "--jsonargs",
        value: false,
        description: "bind remaining argv JSON texts",
    },
    OptionSpec {
        short: Some('e'),
        syntax: "-e, --exit-status",
        value: false,
        description: "derive status from the last result",
    },
    OptionSpec {
        short: Some('b'),
        syntax: "-b, --binary",
        value: false,
        description: "request binary-safe platform output",
    },
    OptionSpec {
        short: Some('V'),
        syntax: "-V, --version",
        value: false,
        description: "print version targets",
    },
    OptionSpec {
        short: None,
        syntax: "--build-configuration",
        value: false,
        description: "print stable build capabilities",
    },
    OptionSpec {
        short: None,
        syntax: "--run-tests [FILE]",
        value: true,
        description: "run a jq-compatible test file",
    },
    OptionSpec {
        short: Some('h'),
        syntax: "-h, --help",
        value: false,
        description: "print this generated help",
    },
];

/// Produces stable help from the same admitted option registry used for short
/// cluster validation.
#[must_use]
pub fn generated_help() -> String {
    let names = NativeFormat::ALL.map(|format| format.descriptor().name);
    let mut help = format!(
        "tq - jq-compatible queries over {}\n\n\
Usage: tq [OPTIONS] [FILTER [FILE...]]\n       tq [OPTIONS] -f FILE [INPUT...]\n       tq compatibility\n\nOptions:\n",
        names.join(", "),
    );
    for option in OPTION_REGISTRY {
        let _ = writeln!(help, "  {:<31} {}", option.syntax, option.description);
    }
    let inputs = names.join("|");
    let outputs = NativeFormat::ALL
        .into_iter()
        .filter_map(|format| {
            let descriptor = format.descriptor();
            descriptor.output.map(|_| descriptor.name)
        })
        .collect::<Vec<_>>()
        .join("|");
    let _ = writeln!(help, "\nFormats: -i, --input-format auto|{inputs}");
    let _ = writeln!(
        help,
        "         -o, --output-format {outputs}, --toon-sequence-input, --unframed"
    );
    help.push_str(
        "TOON:    --delimiter comma|tab|pipe, --non-strict (dotted keys are literal)\n\
Reports: --explain, --explain-json, --trace, --trace-limit N, --report-file FILE\n\
Limits:  --max-input-bytes N, --max-depth N, --max-token-bytes N,\n\
         --max-line-bytes N, --max-frame-bytes N, --max-fields N,\n\
         --max-lookahead-bytes N, --max-vm-steps N,\n\
         --max-results N, --max-output-bytes N, --prepare-memory-bytes N,\n\
         --hybrid-batch-values N, --hybrid-in-flight-batches N,\n\
         --hybrid-in-flight-bytes N, --decode-batch-values N,\n\
         --decode-batch-bytes N, --decode-in-flight-batches N,\n\
         --decode-in-flight-bytes N, --max-spool-bytes N\n",
    );
    help.push_str(
        "\nPreparation: object/array layout decisions retain bounded replay and schema state;\n\
                  completed members may wait for the enclosing shape to close.\n\
                  --prepare-memory-bytes bounds shared memory; --max-spool-bytes\n\
                  bounds secure disk spill. Unspillable or exhausted state fails.\n",
    );
    help.push_str("\nColor: automatic on terminals, plain in pipes/files; NO_COLOR disables automatic color.\n\
         -C forces color, -M requests plain bytes; the last flag wins.\n\
         TQ_COLORS overrides JQ_COLORS; both accept seven/eight SGR slots.\n\
                  Raw strings and proxy bytes stay verbatim.\n");
    help
}

/// Parses a jq-shaped argument vector excluding `argv[0]`.
///
/// # Errors
///
/// Returns stable unsupported, usage, value, and incompatibility failures.
#[allow(
    clippy::too_many_lines,
    reason = "single-pass CLI parsing keeps positional and option ordering deterministic"
)]
pub fn parse_args<I, S>(arguments: I) -> Result<Command, CliError>
where
    I: IntoIterator<Item = S>,
    S: Into<OsString>,
{
    parse_args_with_policy(arguments, CapabilityPolicy::default())
}

/// Parses arguments under an explicit ambient integration policy.
///
/// # Errors
///
/// Returns stable unsupported, usage, value, incompatibility, and policy
/// failures before any input is consumed.
#[allow(
    clippy::too_many_lines,
    reason = "single-pass CLI parsing keeps positional and option ordering deterministic"
)]
pub fn parse_args_with_policy<I, S>(
    arguments: I,
    capability_policy: CapabilityPolicy,
) -> Result<Command, CliError>
where
    I: IntoIterator<Item = S>,
    S: Into<OsString>,
{
    let tokens = arguments
        .into_iter()
        .map(|value| {
            value
                .into()
                .into_string()
                .map_err(|_| CliError::Usage("arguments must be valid UTF-8".to_owned()))
        })
        .collect::<Result<Vec<_>, _>>()?;
    let mut tokens = tokens.into_iter();
    let mut inline_filter = None;
    let mut filter_file = None;
    let mut files = Vec::new();
    let mut module_paths = Vec::new();
    let mut input_format = InputFormat::Auto;
    let mut output_format = OutputFormat::Toon;
    let mut output_format_explicit = false;
    let mut json_sequence = false;
    let mut explicit_toon_sequence = false;
    let mut framing = ToonFraming::Values;
    let mut unframed_explicit = false;
    let mut raw_output = false;
    let mut join_output = false;
    let mut raw_output0 = false;
    let mut null_input = false;
    let mut raw_input = false;
    let mut slurp = false;
    let mut stream = false;
    let mut stream_errors = false;
    let mut proxy_on_error = false;
    let mut exit_status = false;
    let mut strict = true;
    let mut strict_conversion = false;
    let mut pretty_json = true;
    // Keep selection intent separate from the style toggle so a later
    // --pretty-output cannot erase a compact/non-JSON conflict.
    let mut compact_requested = false;
    let mut pretty_explicit = false;
    let mut json_indent = JsonIndent::default();
    let mut indent_explicit = false;
    let mut tab_explicit = false;
    let mut ascii_output = false;
    let mut sort_keys = false;
    let mut color = ColorMode::Auto;
    let mut unbuffered = false;
    let mut binary = false;
    let mut allow_environment = false;
    let mut allow_platform = false;
    let mut toon_writer = WriterConfig::default();
    let mut external = Vec::new();
    let mut external_names = BTreeSet::new();
    let mut positional_argument_kind = None;
    let mut positional_arguments = Vec::new();
    let mut explain = None;
    let mut trace_limit = 0;
    let mut report_file = None;
    let mut limits = ResourceLimits::for_cli(memory_budget::available_memory_bytes());
    let mut positional_only = false;

    while let Some(token) = tokens.next() {
        if positional_only {
            positional(
                &mut inline_filter,
                &mut files,
                &mut positional_arguments,
                positional_argument_kind,
                token,
                filter_file.is_some(),
            );
            continue;
        }
        let negative_argument = token.as_bytes().first() == Some(&b'-')
            && token.as_bytes().get(1).is_some_and(u8::is_ascii_digit);
        if negative_argument {
            positional(
                &mut inline_filter,
                &mut files,
                &mut positional_arguments,
                positional_argument_kind,
                token,
                filter_file.is_some(),
            );
            continue;
        }
        if token.starts_with('-') && !token.starts_with("--") && token.len() > 2 {
            tokens = expand_short_options(vec![token])?
                .into_iter()
                .chain(tokens)
                .collect::<Vec<_>>()
                .into_iter();
            continue;
        }
        match token.as_str() {
            "--" => positional_only = true,
            "-h" | "--help" => return Ok(Command::Help),
            "-V" | "--version" => return Ok(Command::Version),
            "--build-configuration" => return Ok(Command::BuildConfiguration),
            "--run-tests" => {
                let path = tokens
                    .next()
                    .filter(|value| value == "-" || !value.starts_with('-'))
                    .map(PathBuf::from);
                if let Some(path) = &path
                    && path != std::path::Path::new("-")
                    && !capability_policy.filesystem
                {
                    return Err(CliError::Incompatible(
                        "filesystem access is disabled by capability policy".to_owned(),
                    ));
                }
                return Ok(Command::RunTests(path));
            }
            "compatibility" if inline_filter.is_none() && filter_file.is_none() => {
                return Ok(Command::Compatibility);
            }
            "-f" | "--from-file" => {
                let value = next_value(&mut tokens, &token)?;
                if filter_file.replace(PathBuf::from(value)).is_some() {
                    return Err(CliError::Usage(
                        "filter file may be specified once".to_owned(),
                    ));
                }
            }
            "-i" | "--input-format" => {
                input_format = parse_input(&token, next_value(&mut tokens, &token)?)?;
            }
            "-o" | "--output-format" => {
                let value = next_value(&mut tokens, &token)?;
                output_format_explicit = true;
                explicit_toon_sequence =
                    NativeFormat::from_name(&value) == Some(NativeFormat::ToonSequence);
                output_format = parse_output(&token, value)?;
            }
            "--seq" => {
                framing = ToonFraming::Sequence;
                json_sequence = true;
            }
            "--strict-conversion" => strict_conversion = true,
            "--toon-sequence-input" => {
                input_format = InputFormat::ToonSequence;
            }
            "--unframed" => {
                framing = ToonFraming::Unframed;
                unframed_explicit = true;
            }
            "-r" | "--raw-output" => raw_output = true,
            "--raw-output0" => {
                raw_output = true;
                raw_output0 = true;
                join_output = false;
            }
            "-j" | "--join-output" => {
                raw_output = true;
                join_output = true;
                raw_output0 = false;
            }
            "-a" | "--ascii-output" => ascii_output = true,
            "-S" | "--sort-keys" => sort_keys = true,
            "-C" | "--color-output" => color = ColorMode::Always,
            "-M" | "--monochrome-output" => color = ColorMode::Never,
            "--tab" => {
                json_indent = JsonIndent::Tabs;
                tab_explicit = true;
            }
            "--unbuffered" => unbuffered = true,
            "--allow-environment" => allow_environment = true,
            "--allow-platform" => allow_platform = true,
            "-b" | "--binary" => binary = true,
            "-n" | "--null-input" => null_input = true,
            "-R" | "--raw-input" => raw_input = true,
            "-s" | "--slurp" => slurp = true,
            "--stream" => stream = true,
            "--stream-errors" => {
                stream = true;
                stream_errors = true;
            }
            "-x" | "--proxy-on-error" => proxy_on_error = true,
            "-e" | "--exit-status" => exit_status = true,
            "--non-strict" => strict = false,
            "-c" | "--compact-output" => {
                compact_requested = true;
                if !output_format_explicit {
                    output_format = OutputFormat::Json;
                }
                pretty_json = false;
            }
            "--pretty-output" => {
                pretty_json = true;
                pretty_explicit = true;
            }
            "--indent" => {
                let value = next_value(&mut tokens, &token)?;
                let indent: u8 = value.parse().map_err(|_| CliError::InvalidValue {
                    option: token.clone(),
                    value: value.clone(),
                })?;
                if indent > 7 {
                    return Err(CliError::InvalidValue {
                        option: token,
                        value,
                    });
                }
                toon_writer.indent_size = usize::from(indent);
                json_indent = JsonIndent::Spaces(indent);
                indent_explicit = true;
            }
            "--delimiter" => {
                let value = next_value(&mut tokens, &token)?;
                toon_writer.delimiter = match value.as_str() {
                    "comma" | "," => Delimiter::Comma,
                    "tab" | "\\t" => Delimiter::Tab,
                    "pipe" | "|" => Delimiter::Pipe,
                    _ => {
                        return Err(CliError::InvalidValue {
                            option: token,
                            value,
                        });
                    }
                };
            }
            "--arg" => parse_external(
                &mut tokens,
                &mut external,
                &mut external_names,
                ExternalArgumentKind::String,
                &token,
            )?,
            "--argjson" => parse_external(
                &mut tokens,
                &mut external,
                &mut external_names,
                ExternalArgumentKind::Json,
                &token,
            )?,
            "--argtoon" => parse_external(
                &mut tokens,
                &mut external,
                &mut external_names,
                ExternalArgumentKind::Toon,
                &token,
            )?,
            "--slurpfile" => parse_external(
                &mut tokens,
                &mut external,
                &mut external_names,
                ExternalArgumentKind::SlurpFile,
                &token,
            )?,
            "--rawfile" => parse_external(
                &mut tokens,
                &mut external,
                &mut external_names,
                ExternalArgumentKind::RawFile,
                &token,
            )?,
            "--args" => positional_argument_kind = Some(PositionalArgumentKind::String),
            "--jsonargs" => positional_argument_kind = Some(PositionalArgumentKind::Json),
            "-L" | "--library-path" => {
                module_paths.push(PathBuf::from(next_value(&mut tokens, &token)?));
            }
            "--argfile" => return Err(CliError::Unsupported(token)),
            "--explain" => explain = Some(ExplainFormat::Human),
            "--explain-json" => explain = Some(ExplainFormat::Json),
            "--trace" => trace_limit = 256,
            "--trace-limit" => {
                let value = next_value(&mut tokens, &token)?;
                trace_limit = value.parse().map_err(|_| CliError::InvalidValue {
                    option: token.clone(),
                    value,
                })?;
            }
            "--report-file" => {
                report_file = Some(PathBuf::from(next_value(&mut tokens, &token)?));
            }
            "--max-input-bytes" => limits.input_bytes = parse_limit(&mut tokens, &token)?,
            "--max-depth" => limits.depth = parse_limit(&mut tokens, &token)?,
            "--max-token-bytes" => limits.token_bytes = parse_limit(&mut tokens, &token)?,
            "--max-line-bytes" => limits.line_bytes = parse_limit(&mut tokens, &token)?,
            "--max-frame-bytes" => limits.frame_bytes = parse_limit(&mut tokens, &token)?,
            "--max-fields" => limits.fields = parse_limit(&mut tokens, &token)?,
            "--max-lookahead-bytes" => {
                limits.lookahead_bytes = parse_limit(&mut tokens, &token)?;
            }
            "--max-vm-steps" => limits.vm_steps = parse_limit(&mut tokens, &token)?,
            "--max-results" => limits.results = parse_limit(&mut tokens, &token)?,
            "--max-output-bytes" => limits.output_bytes = parse_limit(&mut tokens, &token)?,
            "--prepare-memory-bytes" => {
                limits.preparation_memory_bytes = parse_limit(&mut tokens, &token)?;
            }
            "--hybrid-batch-values" => {
                limits.hybrid_batch_values = parse_limit(&mut tokens, &token)?;
            }
            "--hybrid-in-flight-batches" => {
                limits.hybrid_in_flight_batches = parse_limit(&mut tokens, &token)?;
            }
            "--hybrid-in-flight-bytes" => {
                limits.hybrid_in_flight_bytes = parse_limit(&mut tokens, &token)?;
            }
            "--decode-batch-values" => {
                limits.decode_batch_values = parse_limit(&mut tokens, &token)?;
            }
            "--decode-batch-bytes" => {
                limits.decode_batch_bytes = parse_limit(&mut tokens, &token)?;
            }
            "--decode-in-flight-batches" => {
                limits.decode_in_flight_batches = parse_limit(&mut tokens, &token)?;
            }
            "--decode-in-flight-bytes" => {
                limits.decode_in_flight_bytes = parse_limit(&mut tokens, &token)?;
            }
            "--max-spool-bytes" => limits.spool_bytes = parse_limit(&mut tokens, &token)?,
            "-" => positional(
                &mut inline_filter,
                &mut files,
                &mut positional_arguments,
                positional_argument_kind,
                token,
                filter_file.is_some(),
            ),
            value if value.starts_with('-') => return Err(CliError::Unsupported(token)),
            _ => positional(
                &mut inline_filter,
                &mut files,
                &mut positional_arguments,
                positional_argument_kind,
                token,
                filter_file.is_some(),
            ),
        }
    }

    let filter = match (inline_filter, filter_file) {
        (Some(filter), None) => FilterSource::Inline(filter),
        (None, Some(path)) => FilterSource::File(path),
        (None, None) => FilterSource::Inline(".".to_owned()),
        (Some(_), Some(_)) => {
            return Err(CliError::Usage(
                "positional FILTER conflicts with --from-file".to_owned(),
            ));
        }
    };
    if json_sequence {
        if !matches!(
            input_format,
            InputFormat::Auto | InputFormat::Json | InputFormat::JsonSequence
        ) {
            return Err(CliError::Incompatible(
                "--seq requires JSON or JSON sequence input; CSV, TSV, YAML, JSON5, JSON Lines, TOON, and TOON sequences are incompatible".to_owned(),
            ));
        }
        if unframed_explicit {
            return Err(CliError::Incompatible(
                "--seq requires sequence framing and cannot be --unframed".to_owned(),
            ));
        }
        input_format = InputFormat::JsonSequence;
        if output_format == OutputFormat::Json {
            output_format = OutputFormat::JsonSequence;
        }
    }
    if raw_input && input_format != InputFormat::Auto {
        return Err(CliError::Incompatible(
            "--raw-input cannot be combined with --input-format".to_owned(),
        ));
    }
    if explicit_toon_sequence && framing == ToonFraming::Unframed {
        return Err(CliError::Incompatible(
            "toon-seq output cannot be unframed".to_owned(),
        ));
    }
    if explicit_toon_sequence {
        framing = ToonFraming::Sequence;
    }
    if stream
        && NativeFormat::from_input(input_format).is_some_and(|format| !format.descriptor().events)
        && (strict || !matches!(input_format, InputFormat::Toon | InputFormat::ToonSequence))
    {
        return Err(CliError::Incompatible(
            "--stream requires an event-capable input format; YAML and JSON5 are document-at-a-time"
                .to_owned(),
        ));
    }
    if proxy_on_error && stream_errors {
        return Err(CliError::Incompatible(
            "--proxy-on-error cannot be combined with --stream-errors".to_owned(),
        ));
    }
    let output_controls = NativeFormat::from_output(output_format)
        .descriptor()
        .output_controls;
    if output_controls == Some(tq_formats::OutputControls::Delimited)
        && (pretty_explicit
            || indent_explicit
            || tab_explicit
            || raw_output
            || join_output
            || framing == ToonFraming::Unframed
            || toon_writer != WriterConfig::default())
    {
        return Err(CliError::Incompatible(
            "CSV and TSV output cannot use JSON formatting, raw, or joined controls".to_owned(),
        ));
    }
    let json_controls = matches!(
        output_controls,
        Some(tq_formats::OutputControls::Json | tq_formats::OutputControls::JsonLines)
    );
    if output_controls == Some(tq_formats::OutputControls::JsonLines) {
        if pretty_explicit || indent_explicit || tab_explicit {
            return Err(CliError::Incompatible(
                "JSON Lines output is compact and cannot use pretty, indent, or tab controls"
                    .to_owned(),
            ));
        }
        if raw_output || join_output {
            return Err(CliError::Incompatible(
                "JSON Lines output cannot use raw or joined output".to_owned(),
            ));
        }
        pretty_json = false;
    }
    if json_controls
        && (toon_writer != json_compatible_writer(json_indent) || framing == ToonFraming::Unframed)
    {
        return Err(CliError::Incompatible(
            "TOON output options cannot be applied to JSON or JSON Lines output".to_owned(),
        ));
    }
    if compact_requested && !json_controls {
        return Err(CliError::Incompatible(
            "--compact-output applies only to JSON or JSON Lines output".to_owned(),
        ));
    }
    if !json_controls && ascii_output {
        return Err(CliError::Incompatible(
            "--ascii-output applies only to JSON or JSON Lines output".to_owned(),
        ));
    }
    if output_controls != Some(tq_formats::OutputControls::Json) && json_indent == JsonIndent::Tabs
    {
        return Err(CliError::Incompatible(
            "--tab applies only to JSON output".to_owned(),
        ));
    }
    if output_controls == Some(tq_formats::OutputControls::Yaml) && indent_explicit {
        return Err(CliError::Incompatible(
            "--indent is fixed for YAML flow output".to_owned(),
        ));
    }
    if color == ColorMode::Always && !capability_policy.terminal {
        return Err(CliError::Incompatible(
            "--color-output is disabled by terminal capability policy".to_owned(),
        ));
    }
    if allow_environment && !capability_policy.environment {
        return Err(CliError::Incompatible(
            "environment access is disabled by capability policy".to_owned(),
        ));
    }
    if allow_platform && !capability_policy.platform {
        return Err(CliError::Incompatible(
            "platform access is disabled by capability policy".to_owned(),
        ));
    }
    if (raw_output || join_output) && unframed_explicit {
        return Err(CliError::Incompatible(
            "raw output has its own separators and cannot be --unframed".to_owned(),
        ));
    }
    let uses_filesystem = matches!(&filter, FilterSource::File(_))
        || files.iter().any(|path| path != std::path::Path::new("-"))
        || !module_paths.is_empty()
        || report_file.is_some()
        || external.iter().any(|argument| {
            matches!(
                argument.kind,
                ExternalArgumentKind::RawFile | ExternalArgumentKind::SlurpFile
            )
        });
    if uses_filesystem && !capability_policy.filesystem {
        return Err(CliError::Incompatible(
            "filesystem access is disabled by capability policy".to_owned(),
        ));
    }

    Ok(Command::Run(Box::new(RunOptions {
        execution_override: ExecutionOverride::Automatic,
        filter,
        files,
        module_paths,
        input_format,
        output_format,
        framing,
        json_sequence,
        raw_output,
        join_output,
        raw_output0,
        null_input,
        raw_input,
        slurp,
        stream,
        stream_errors,
        proxy_on_error,
        exit_status,
        strict,
        strict_conversion,
        pretty_json,
        json_indent,
        ascii_output,
        sort_keys,
        color,
        unbuffered,
        binary,
        allow_environment,
        allow_platform,
        toon_writer,
        arguments: external,
        positional_arguments,
        explain,
        trace_limit,
        report_file,
        limits,
        capability_policy,
    })))
}

fn json_compatible_writer(indent: JsonIndent) -> WriterConfig {
    let mut writer = WriterConfig::default();
    if let JsonIndent::Spaces(indent) = indent {
        writer.indent_size = usize::from(indent);
    }
    writer
}

fn expand_short_options(tokens: Vec<String>) -> Result<Vec<String>, CliError> {
    let mut expanded = Vec::with_capacity(tokens.len());
    for token in tokens {
        if token == "-" || token == "--" || !token.starts_with('-') || token.starts_with("--") {
            expanded.push(token);
            continue;
        }
        let options = token.split_at(1).1;
        let mut characters = options.char_indices().peekable();
        if characters.peek().is_none() {
            expanded.push(token);
            continue;
        }
        for (offset, short) in characters {
            let Some(spec) = OPTION_REGISTRY
                .iter()
                .find(|option| option.short == Some(short))
            else {
                return Err(CliError::Unsupported(format!("-{short}")));
            };
            expanded.push(format!("-{short}"));
            if spec.value {
                let value_start = offset
                    .checked_add(short.len_utf8())
                    .ok_or_else(|| CliError::Unsupported(token.clone()))?;
                if value_start < options.len() {
                    expanded.push(options.split_at(value_start).1.to_owned());
                }
                break;
            }
        }
    }
    Ok(expanded)
}

fn parse_limit<T: std::str::FromStr>(
    tokens: &mut impl Iterator<Item = String>,
    option: &str,
) -> Result<T, CliError> {
    let value = next_value(tokens, option)?;
    value.parse().map_err(|_| CliError::InvalidValue {
        option: option.to_owned(),
        value,
    })
}

fn positional(
    filter: &mut Option<String>,
    files: &mut Vec<PathBuf>,
    positional_arguments: &mut Vec<PositionalArgument>,
    positional_argument_kind: Option<PositionalArgumentKind>,
    token: String,
    has_filter_file: bool,
) {
    if filter.is_none() && !has_filter_file {
        *filter = Some(token);
    } else if let Some(kind) = positional_argument_kind {
        positional_arguments.push(PositionalArgument { value: token, kind });
    } else {
        files.push(PathBuf::from(token));
    }
}

fn next_value(tokens: &mut impl Iterator<Item = String>, option: &str) -> Result<String, CliError> {
    tokens
        .next()
        .ok_or_else(|| CliError::MissingValue(option.to_owned()))
}

fn parse_input(option: &str, value: String) -> Result<InputFormat, CliError> {
    if value == "auto" {
        return Ok(InputFormat::Auto);
    }
    NativeFormat::from_name(&value)
        .map(|format| format.descriptor().input)
        .ok_or_else(|| CliError::InvalidValue {
            option: option.to_owned(),
            value,
        })
}

fn parse_output(option: &str, value: String) -> Result<OutputFormat, CliError> {
    NativeFormat::from_name(&value)
        .and_then(|format| format.descriptor().output)
        .ok_or_else(|| CliError::InvalidValue {
            option: option.to_owned(),
            value,
        })
}

fn parse_external(
    tokens: &mut impl Iterator<Item = String>,
    arguments: &mut Vec<ExternalArgument>,
    names: &mut BTreeSet<String>,
    kind: ExternalArgumentKind,
    option: &str,
) -> Result<(), CliError> {
    let name = next_value(tokens, option)?;
    let value = next_value(tokens, option)?;
    if !names.insert(name.clone()) {
        return Ok(());
    }
    arguments.push(ExternalArgument { name, value, kind });
    Ok(())
}

#[cfg(test)]
mod tests {
    use tq_formats::{InputFormat, OutputFormat, ToonFraming};

    use super::{
        CapabilityPolicy, CliError, ColorMode, Command, FilterSource, ResourceLimits,
        generated_help, parse_args, parse_args_with_policy,
    };

    #[test]
    fn parses_jq_shape_files_stdin_and_filter_file() {
        let Command::Run(run) = parse_args([".name", "a.toon", "-"]).unwrap() else {
            panic!("run command")
        };
        assert_eq!(run.filter, FilterSource::Inline(".name".to_owned()));
        assert_eq!(run.files.len(), 2);

        let Command::Run(run) = parse_args(["-f", "query.tq", "input.json"]).unwrap() else {
            panic!("run command")
        };
        assert_eq!(run.filter, FilterSource::File("query.tq".into()));

        let Command::Run(run) = parse_args(Vec::<&str>::new()).unwrap() else {
            panic!("run command")
        };
        assert_eq!(run.filter, FilterSource::Inline(".".to_owned()));
        assert_eq!(run.files, <[std::path::PathBuf; 0]>::default());
    }

    #[test]
    fn parses_formats_framing_and_core_modes() {
        let Command::Run(run) = parse_args([
            "--input-format",
            "yaml",
            "--output-format",
            "json",
            "-c",
            "-r",
            "-s",
            "-e",
            "-x",
            ".",
        ])
        .unwrap() else {
            panic!("run command")
        };
        assert_eq!(run.input_format, InputFormat::Yaml);
        assert_eq!(run.output_format, OutputFormat::Json);
        assert_eq!(run.framing, ToonFraming::Values);
        assert!(run.raw_output && run.slurp && run.exit_status && run.proxy_on_error);

        let Command::Run(run) = parse_args(["--seq", "."]).unwrap() else {
            panic!("run command")
        };
        assert_eq!(run.framing, ToonFraming::Sequence);
        assert!(run.json_sequence);
    }

    #[test]
    fn parses_short_format_options_with_separate_or_attached_values() {
        let Command::Run(run) = parse_args(["-i", "yaml", "-ojson", "."]).unwrap() else {
            panic!("run command")
        };
        assert_eq!(run.input_format, InputFormat::Yaml);
        assert_eq!(run.output_format, OutputFormat::Json);

        for alias in ["jsonl", "ndjson"] {
            let Command::Run(run) = parse_args(["-i", alias, "-o", alias, "."]).unwrap() else {
                panic!("run command")
            };
            assert_eq!(run.input_format, InputFormat::JsonLines);
            assert_eq!(run.output_format, OutputFormat::JsonLines);
            assert!(!run.pretty_json);
            assert_eq!(run.color, ColorMode::Auto);
        }

        let Command::Run(run) =
            parse_args(["-ijsonl", "-ondjson", "-acSM", "--unbuffered", "."]).unwrap()
        else {
            panic!("run command")
        };
        assert_eq!(run.input_format, InputFormat::JsonLines);
        assert_eq!(run.output_format, OutputFormat::JsonLines);
        assert!(run.ascii_output && run.sort_keys);
        assert!(run.unbuffered);
    }

    #[test]
    fn parses_json5_as_an_input_only_format() {
        let Command::Run(run) = parse_args(["-i", "json5", "."]).unwrap() else {
            panic!("run command")
        };
        assert_eq!(run.input_format, InputFormat::Json5);
        assert!(parse_args(["-o", "json5", "."]).is_err());
        assert!(generated_help().contains("json|json5|jsonl"));
    }

    #[test]
    fn json_lines_rejects_output_modes_that_break_record_framing() {
        for options in [
            &["-o", "jsonl", "--pretty-output", "."][..],
            &["--indent", "4", "-o", "jsonl", "."][..],
            &["-o", "ndjson", "--tab", "."][..],
            &["-r", "-o", "jsonl", "."][..],
            &["-o", "jsonl", "-j", "."][..],
        ] {
            assert!(matches!(
                parse_args(options),
                Err(CliError::Incompatible(_))
            ));
        }
    }

    #[test]
    fn validates_conflicts_missing_values_and_unsupported_options() {
        assert!(matches!(
            parse_args(["-f", "q", "-f", "other"]),
            Err(CliError::Usage(_))
        ));
        assert!(matches!(
            parse_args(["--input-format"]),
            Err(CliError::MissingValue(_))
        ));
        assert!(matches!(
            parse_args(["--wat", "."]),
            Err(CliError::Unsupported(_))
        ));

        assert!(parse_args(["--stream", "--input-format", "yaml", "."]).is_err());
        assert!(parse_args(["--stream", "--input-format", "json5", "."]).is_err());
        assert!(parse_args(["--proxy-on-error", "--stream-errors", "."]).is_err());
        let Command::Run(run) = parse_args(["-c", "."]).unwrap() else {
            panic!("run command")
        };
        assert_eq!(run.output_format, OutputFormat::Json);
        assert!(!run.pretty_json);
    }
    #[test]
    fn removed_toon_options_fail_as_unknown_before_input_arguments() {
        for option in ["--fold-keys", "--flatten-depth"] {
            assert!(matches!(
                parse_args([option, ".", "missing.toon"]),
                Err(CliError::Unsupported(_))
            ));
        }
    }

    #[test]
    fn help_version_and_compatibility_are_commands() {
        assert_eq!(parse_args(["--help"]).unwrap(), Command::Help);
        assert_eq!(parse_args(["--version"]).unwrap(), Command::Version);
        assert_eq!(
            parse_args(["--run-tests", "tests.jq"]).unwrap(),
            Command::RunTests(Some("tests.jq".into()))
        );
        assert_eq!(
            parse_args(["--run-tests"]).unwrap(),
            Command::RunTests(None)
        );
        assert_eq!(
            parse_args(["compatibility"]).unwrap(),
            Command::Compatibility
        );
    }

    #[test]
    fn registry_expands_short_clusters_and_generates_admitted_help() {
        let Command::Run(run) = parse_args(["--output-format", "json", "-nacSM", "."]).unwrap()
        else {
            panic!("run command")
        };
        assert!(run.null_input && run.ascii_output && run.sort_keys);
        assert!(!run.pretty_json);
        assert_eq!(run.color, ColorMode::Never);

        let help = generated_help();
        for option in [
            "--raw-output0",
            "--slurpfile",
            "--jsonargs",
            "--unbuffered",
            "--proxy-on-error",
            "--run-tests",
        ] {
            assert!(help.contains(option));
        }
    }

    #[test]
    fn help_summary_uses_the_complete_format_catalog() {
        let help = generated_help();
        let names = tq_formats::NativeFormat::ALL
            .map(|format| format.descriptor().name)
            .join(", ");
        assert_eq!(
            help.lines().next(),
            Some(format!("tq - jq-compatible queries over {names}").as_str())
        );
    }

    #[test]
    fn help_distinguishes_cli_ambient_access_from_embedded_admission() {
        let help = generated_help();
        assert!(help.contains("admit environment access for embedded callers; enabled by the CLI"));
        assert!(help.contains("admit platform access for embedded callers; enabled by the CLI"));
        assert!(!help.contains("redaction-safe"));
    }

    #[test]
    fn ambient_integrations_obey_library_capability_policy() {
        let denied_files = CapabilityPolicy {
            filesystem: false,
            ..CapabilityPolicy::default()
        };
        assert!(matches!(
            parse_args_with_policy([".", "input.json"], denied_files),
            Err(CliError::Incompatible(message)) if message.contains("filesystem")
        ));
        assert!(matches!(
            parse_args_with_policy(["-L", "modules", "."], denied_files),
            Err(CliError::Incompatible(message)) if message.contains("filesystem")
        ));

        let denied_terminal = CapabilityPolicy {
            terminal: false,
            ..CapabilityPolicy::default()
        };
        assert!(matches!(
            parse_args_with_policy(["--output-format", "json", "-C", "."], denied_terminal),
            Err(CliError::Incompatible(message)) if message.contains("terminal")
        ));

        let denied_environment = CapabilityPolicy {
            environment: false,
            ..CapabilityPolicy::default()
        };
        assert!(matches!(
            parse_args_with_policy(["--allow-environment", "env"], denied_environment),
            Err(CliError::Incompatible(message)) if message.contains("environment")
        ));

        let denied_platform = CapabilityPolicy {
            platform: false,
            ..CapabilityPolicy::default()
        };
        assert!(matches!(
            parse_args_with_policy(["--allow-platform", "now"], denied_platform),
            Err(CliError::Incompatible(message)) if message.contains("platform")
        ));

        let Command::Run(run) = parse_args(["--allow-environment", "--allow-platform", "."])
            .expect("ambient admission flags")
        else {
            panic!("run command")
        };
        assert!(run.allow_environment && run.allow_platform);
    }

    #[test]
    fn cli_adaptive_defaults_preserve_library_fallback() {
        assert_eq!(ResourceLimits::for_cli(None), ResourceLimits::default());
    }

    #[test]
    fn adaptive_budgets_use_floor_fractions() {
        let limits = ResourceLimits::for_cli(Some(1024 * 1024 * 1024 + 31));
        assert_eq!(limits.preparation_memory_bytes, 128 * 1024 * 1024 + 3);
        assert_eq!(limits.hybrid_in_flight_bytes, 32 * 1024 * 1024);
        assert_eq!(limits.decode_in_flight_bytes, 32 * 1024 * 1024);
    }

    #[test]
    fn low_available_memory_shrinks_each_ceiling() {
        let limits = ResourceLimits::for_cli(Some(31));
        assert_eq!(limits.preparation_memory_bytes, 3);
        assert_eq!(limits.hybrid_in_flight_bytes, 0);
        assert_eq!(limits.decode_in_flight_bytes, 0);
    }

    #[test]
    fn adaptive_budgets_saturate_before_scaling() {
        let limits = ResourceLimits::for_cli(Some(u64::MAX));
        assert_eq!(limits.preparation_memory_bytes, usize::MAX / 8);
        assert_eq!(limits.hybrid_in_flight_bytes, usize::MAX / 32);
        assert_eq!(limits.decode_in_flight_bytes, usize::MAX / 32);
        let aggregate = [
            limits.preparation_memory_bytes,
            limits.hybrid_in_flight_bytes,
            limits.decode_in_flight_bytes,
        ]
        .into_iter()
        .map(|n| u128::from(crate::byte_count(n)))
        .sum::<u128>();
        assert!(aggregate <= u128::from(u64::MAX) * 3 / 16);
    }

    #[test]
    fn zero_available_memory_yields_zero_adaptive_ceilings() {
        let limits = ResourceLimits::for_cli(Some(0));
        assert_eq!(limits.preparation_memory_bytes, 0);
        assert_eq!(limits.hybrid_in_flight_bytes, 0);
        assert_eq!(limits.decode_in_flight_bytes, 0);
    }

    #[test]
    fn explicit_memory_flags_override_adaptive_defaults_including_zero() {
        let Command::Run(run) = parse_args([
            "--prepare-memory-bytes",
            "0",
            "--hybrid-in-flight-bytes",
            "0",
            "--decode-in-flight-bytes",
            "0",
            ".",
        ])
        .unwrap() else {
            panic!("run command")
        };
        assert_eq!(run.limits.preparation_memory_bytes, 0);
        assert_eq!(run.limits.hybrid_in_flight_bytes, 0);
        assert_eq!(run.limits.decode_in_flight_bytes, 0);
    }
}
