## Why

tq rejects jq field lookups such as `.label` and `.item.label` even though the equivalent bracket lookups work (#104).

## What Changes

Accept keyword spellings immediately after a field dot. Preserve separate keywords, object literal keys and binding keys.

## Capabilities

### Modified Capabilities

- `jq-core-language` gains jq-compatible keyword field access.

## Impact

Only query tokenization changes. Existing field operations handle the resulting names.
