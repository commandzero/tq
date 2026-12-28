//! Grammar, syntax diagnostics and source preservation across parser phases.

use super::{parse, parse_bytes, parse_with_startup};
use crate::{ResolveOptions, SourceId, analyze, resolve};

fn assert_sources<P: crate::phase::QueryPhase>(query: &crate::Query<P>) {
    let startup = query
        .source_by_id(SourceId::new(1))
        .expect("startup source");
    assert_eq!(query.source().id(), SourceId::new(0));
    assert_eq!(query.source().name(), "query.jq");
    assert_eq!(query.source().text(), ".\n");
    assert_eq!(startup.name(), "startup.jq");
    assert_eq!(startup.text(), "def startup: .;\n");
}

#[test]
fn startup_and_query_sources_survive_query_phase_transitions() {
    let parsed = parse_with_startup("query.jq", b".\n", "startup.jq", b"def startup: .;\n")
        .expect("startup and query parse");
    assert_sources(&parsed);
    let resolved = resolve(parsed, &ResolveOptions::default()).expect("resolve startup");
    assert_sources(&resolved);
    assert_sources(&analyze(resolved));
}

fn assert_parsed(query: &str, expected: &str) {
    let parsed = parse(query).unwrap_or_else(|error| panic!("{query}: {error}"));
    assert_eq!(parsed.source().text(), query);
    assert_eq!(parsed.hir(), expected, "{query}");
}

#[test]
fn startup_resolution_diagnostics_keep_their_startup_source_id() {
    let parsed = parse_with_startup("query.jq", b".", "startup.jq", b"def broken: $missing;\n")
        .expect("startup parse");
    let retained = parsed.clone();
    let error = resolve(parsed, &ResolveOptions::default()).expect_err("unknown startup variable");
    let label = error.labels.first().expect("diagnostic source label");
    assert_eq!(label.span.source, SourceId::new(1));
    let source = retained
        .source_by_id(label.span.source)
        .expect("startup diagnostic source");
    assert_eq!(source.name(), "startup.jq");
    assert!(source.render_context(label.span, 80).contains("$missing"));
}

#[test]
fn precedence_and_associativity_are_stable() {
    assert_parsed(
        ".a, .b | .c // 1 + 2 * 3",
        "pipe(comma(access(., field:a), access(., field:b)), alternative(access(., field:c), add(1, multiply(2, 3))))",
    );
    assert_parsed(
        ".a = .b = 1",
        "set(access(., field:a), set(access(., field:b), 1))",
    );
}

#[test]
fn comma_generator_is_one_function_argument() {
    assert_parsed(
        "sort_by(.a,.b)",
        "call(sort_by, comma(access(., field:a), access(., field:b)))",
    );
    assert_parsed(
        "sort_by((.a,.b))",
        "call(sort_by, comma(access(., field:a), access(., field:b)))",
    );
    assert_parsed(
        "def pair(f; g): [f, g]; pair(1,2; 3,4)",
        "def(pair; f; g => array(comma(call(f), call(g))); call(pair, comma(1, 2), comma(3, 4)))",
    );
}

#[test]
fn trailing_argument_separator_requires_an_expression() {
    assert_eq!(
        parse("sort_by(.a,.b; )").unwrap_err().code,
        "TQ-PARSE-EXPRESSION-001"
    );
}

#[test]
fn parses_navigation_construction_control_variables_and_updates() {
    let cases = [
        ".[1:3]",
        ".[\"name\"]?",
        "[.items[] | .name]",
        "{id, title: .properties.title, (.key): .value}",
        "if .a then 1 elif .b then 2 else 3 end",
        ".[] as $item | $item.name",
        "try error(\"bad\") catch .",
        "(.a, .b) |= . + 10",
    ];
    for query in cases {
        parse(query).unwrap_or_else(|error| panic!("{query}: {error}"));
    }
}

#[test]
fn deferred_and_invalid_inputs_have_stable_classes() {
    assert_eq!(
        parse_bytes("query", &[0xff]).unwrap_err().code,
        "TQ-LEX-UTF8-001"
    );
}

#[test]
fn parses_lexical_labels_and_breaks_with_stable_spans() {
    assert_parsed(
        "label $outer | 1, break $outer, 2",
        "label($outer; comma(comma(1, break($outer)), 2))",
    );

    for malformed in ["label", "label x | .", "label $x .", "break", "break x"] {
        assert!(parse(malformed).is_err(), "{malformed}");
    }
}

#[test]
fn parses_recursive_descent_and_source_spanned_nested_interpolation() {
    assert_parsed("..", "recursive-descent");
    assert_parsed(
        "\"x=\\(1,2); y=\\(\"z=\\(.)\")\"",
        "interpolate(\"x=\", comma(1, 2), \"; y=\", interpolate(\"z=\", ., \"\"), \"\")",
    );
    assert_eq!(parse("..[0]").unwrap().source().text(), "..[0]");
}

#[test]
fn lowers_standalone_and_template_formats_to_calls() {
    assert_parsed("@base64", "call(@base64)");
    assert_parsed(
        r#"@uri "https://x.test?q=\(.q)""#,
        "interpolate(\"https://x.test?q=\", pipe(access(., field:q), call(@uri)), \"\")",
    );
    assert_parsed(r#"@uri "literal ?&""#, r#""literal ?&""#);
}

#[test]
fn format_arguments_allow_generators_and_reject_unknown_formats() {
    assert!(parse(r#"@uri "\(empty)""#).is_ok());
    assert!(parse(r#"@uri "\(1,2)""#).is_ok());
    assert_eq!(
        parse(r#"@unknown "literal""#).unwrap_err().code,
        "TQ-RESOLVE-FORMAT-001"
    );
}

#[test]
fn malformed_interpolation_has_stable_source_diagnostics() {
    assert_eq!(
        parse("\"x=\\()\"").unwrap_err().code,
        "TQ-PARSE-INTERPOLATION-001"
    );
    assert_eq!(parse("\"x=\\(1\"").unwrap_err().code, "TQ-LEX-STRING-001");
}

#[test]
fn parses_source_spanned_reduce() {
    assert_parsed(
        "reduce (1,2) as $x (0; . + $x)",
        "reduce(comma(1, 2) as $x; init: 0; update: add(., $x))",
    );
}

#[test]
fn parses_foreach_with_and_without_extraction() {
    assert_parsed(
        "foreach .[] as $x (0; . + $x; .)",
        "foreach(access(., iterate) as $x; init: 0; update: add(., $x); extract: .)",
    );
    assert_parsed(
        "foreach .[] as $x (0; . + $x)",
        "foreach(access(., iterate) as $x; init: 0; update: add(., $x))",
    );
}

#[test]
fn parses_source_spanned_definitions_and_module_directives() {
    let query = parse(
        "def twice(f): f | f; include \"shared\"; import \"math\" as m {search:\"lib\"}; twice(m::inc)",
    )
    .unwrap();
    let hir = query.hir();
    assert!(hir.starts_with("def(twice; f =>"));
    for directive in ["include(\"shared\"", "import(\"math\" as m"] {
        assert!(hir.contains(directive), "{hir}");
    }
    assert!(hir.ends_with("call(twice, call(m::inc)))))"));
}

#[test]
fn parses_module_metadata() {
    let module = parse("module {homepage:\"https://example.invalid\"}; def id: .;").unwrap();
    assert!(module.hir().starts_with("module(object(homepage:"));
}

#[test]
fn malformed_fold_fuzz_regressions_return_diagnostics_without_panicking() {
    for query in [
        "reduce",
        "reduce .",
        "reduce . as",
        "reduce . as $x",
        "reduce . as $x (",
        "reduce . as $x (0)",
        "reduce . as $x (0;)",
        "foreach . as $x (0; .;)",
        "foreach . as $x (0; .; .",
    ] {
        assert!(parse(query).is_err(), "{query}");
    }
}

#[test]
fn parses_mvp_expressions() {
    let queries = [
        ".",
        ".a",
        ".[\"name\"]",
        ".[0]",
        ".[9007199254740991]",
        ".[9007199254740992]",
        ".[{}]",
        ".[1:3]",
        ".[ ]",
        ".foo?",
        ".a, .b",
        ".[] | (., . + 10)",
        ".[] as $item | $item.name",
        "[.[] | . * 2]",
        "{name, age}",
        "{(.key): .value}",
        "{a: 1, a: 2}",
        "if . then \"yes\" else \"no\" end",
        ".nickname // .name // \"unknown\"",
        "false and error(\"must not run\")",
        "true or error(\"must not run\")",
        "[0,\"\",[],{}] | map(if . then \"yes\" else \"no\" end)",
        "[null,false,0] | map(not)",
        "[(6*7)+1,10-3,8/2,10%3]",
        "[1+2,\"a\"+\"b\",[1]+[2],{\"a\":1}+{\"b\":2,\"a\":3}]",
        "1 / 0",
        "$name",
        "1 as $x | (2 as $x | $x), $x",
        "empty",
        "error(\"boom\")",
        "try error(\"boom\") catch .",
        "1, error(\"later\")",
        ".a = 2",
        ".a |= . + 2",
        ".a += 3",
        ".a -= 3",
        ".a *= 3",
        ".a /= 2",
        ".a //= 7",
        "(.a, .b) |= . + 10",
    ];
    for query in queries {
        parse(query).unwrap_or_else(|error| panic!("{query}: {error}"));
    }
}

#[test]
fn parses_mvp_builtin_queries() {
    let queries = [
        "type",
        "length",
        "utf8bytelength",
        "keys",
        "keys_unsorted",
        "has(\"a\")",
        "in({\"a\":1})",
        "select(. % 2 == 0)",
        "map(. * 2)",
        "map_values(. + 1)",
        "values",
        "scalars",
        "arrays",
        "objects",
        "iterables",
        "booleans",
        "numbers",
        "strings",
        "nulls",
        "tostring",
        "tonumber",
        "add",
        "min",
        "max",
        "sort",
        "sort_by(.n)",
        "unique",
        "unique_by(.n)",
        "reverse",
        "flatten",
        "range(0;5;2)",
        ".. | scalars",
        "\"name=\\(.name)\"",
    ];
    for query in queries {
        parse(query).unwrap_or_else(|error| panic!("{query}: {error}"));
    }
}
