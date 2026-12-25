#![cfg(test)]

//! Object construction and destructuring through the public parser and VM.

use tq_core::{ResolveOptions, Value, Vm, VmLimits, analyze, parse, resolve};

fn evaluate(query: &str, input: &str) -> Vec<Value> {
    let parsed = parse(query).unwrap_or_else(|error| panic!("{query}: {error}"));
    let resolved = resolve(parsed, &ResolveOptions::default()).expect("query resolves");
    let plan = analyze(resolved)
        .compile()
        .expect("query compiles")
        .document_plan();
    let mut vm = Vm::new(
        &plan,
        serde_json::from_str(input).unwrap(),
        VmLimits::default(),
    );
    let mut results = Vec::new();
    while let Some(value) = vm.next_result().expect("query evaluates") {
        results.push(value);
    }
    results
}

#[test]
fn keywords_are_literal_object_keys_in_constructors_and_bindings() {
    for word in [
        "if", "then", "elif", "else", "end", "and", "or", "not", "as", "try", "catch", "reduce",
        "foreach", "def", "include", "import", "module", "true", "false", "null", "label", "break",
    ] {
        let input = format!(r#"{{"{word}":"v"}}"#);
        let query = format!("{{{word}}}, {{{word}: 1}}, (. as {{{word}: $x}} | $x)");
        assert_eq!(
            evaluate(&query, &input),
            [
                Value::from_json(serde_json::json!({(word): "v"})).unwrap(),
                Value::from_json(serde_json::json!({(word): 1})).unwrap(),
                Value::string("v"),
            ],
            "{word}"
        );
    }
}

#[test]
fn keyword_keys_coexist_with_expressions_and_other_key_forms() {
    let query =
        r#""é" as $key | {if: (if true then 1 else 0 end), "end": null, $key, ("ok"): false}"#;
    let expected = serde_json::json!({"if": 1, "end": null, "key": "é", "ok": false});
    assert_eq!(
        evaluate(query, "null"),
        [Value::from_json(expected).unwrap()]
    );
}

#[test]
fn numeric_tokens_remain_invalid_object_keys() {
    assert_eq!(parse("{1}").unwrap_err().code, "TQ-PARSE-OBJECT-001");
    assert_eq!(
        parse(". as {1: $x} | $x").unwrap_err().code,
        "TQ-PARSE-BIND-OBJECT-001"
    );
}

#[test]
fn nested_bindings_and_quoted_keys_keep_their_meaning() {
    let query = r#". as {if: {then: $t}, "label": $s, $name} | [$t, $s, $name]"#;
    let input = r#"{"if":{"then":9},"label":"v","name":"x"}"#;
    let expected = serde_json::json!([9, "v", "x"]);
    assert_eq!(
        evaluate(query, input),
        [Value::from_json(expected).unwrap()]
    );
}

#[test]
fn missing_value_after_keyword_points_to_closing_brace() {
    let query = r#"{"é": 0, label: }"#;
    let error = parse(query).unwrap_err();
    let span = error.labels.first().unwrap().span;
    assert_eq!(error.code, "TQ-PARSE-UNEXPECTED-001");
    assert_eq!(span.start, u64::try_from(query.find('}').unwrap()).unwrap());
    assert_eq!(span.end, u64::try_from(query.len()).unwrap());
}
