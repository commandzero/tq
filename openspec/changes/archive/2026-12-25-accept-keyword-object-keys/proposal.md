## Why

jq accepts unquoted keywords such as `label` as object keys. tq rejects those filters at compile time (#105).

## What Changes

- Accept keyword keys in shorthand and explicit constructors and object binding patterns.
- Preserve expression syntax, dotted access, and existing key forms.

## Capabilities

### Modified Capabilities

- `jq-core-language` gains explicit rules for keyword keys.

## Impact

The parser shares object key handling and separates expression continuations by grammar rule. The existing field and binding representations suffice. Other syntax and diagnostics remain unchanged.
