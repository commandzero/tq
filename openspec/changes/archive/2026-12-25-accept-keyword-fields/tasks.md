## 1. Keyword field access

- [x] 1.1 Add regression tests for every keyword and for separate operators and label control flow.
- [x] 1.2 Recognize adjacent field names in the lexer and confirm the regression tests pass.
- [x] 1.3 Compare CLI behavior with jq and validate the change.

## 2. Literal scanning

- [x] 2.1 Simplify number and string scanning without changing tokens or diagnostics.
- [x] 2.2 Check literal values, spans and malformed inputs against the previous behavior.
