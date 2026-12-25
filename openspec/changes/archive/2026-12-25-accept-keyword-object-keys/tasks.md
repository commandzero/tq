## 1. Compatibility

- [x] 1.1 Record a versioned case for the three key forms and compare jq 1.8.2 with unmodified tq.

## 2. Parser

- [x] 2.1 Handle keywords only in object key positions and verify all keywords in all three forms against jq.
- [x] 2.2 Run regression tests for expressions, existing key forms and malformed keys.

## 3. Parser organization

- [x] 3.1 Separate binding entries and expression continuations and run grammar, diagnostic and stack tests.
- [x] 3.2 Compare representative filters and malformed queries before and after refactoring and run repository preflight.
