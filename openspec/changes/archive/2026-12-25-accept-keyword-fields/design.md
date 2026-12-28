## Context

The lexer reserves keywords before either the root or nested field parser sees them.

## Decisions

Classify a word adjacent to a single dot as an identifier before keyword lookup. This keeps one keyword table and preserves the existing token spans and field parsers. Object literals and binding patterns stay unchanged.

Keep literal scanning in the lexer. Share digit consumption across numeric parts and separate scanning to the next string delimiter from decoding and emitting tokens. Preserve leading-zero rules, interpolation nesting, escape handling and byte ranges for errors.

## Risks

A gap or recursive descent must end the field context. Check the token kind and byte adjacency so skipped whitespace and comments still separate keywords.
