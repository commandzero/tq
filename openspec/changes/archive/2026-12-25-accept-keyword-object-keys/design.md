## Context

The lexer distinguishes keywords from identifiers. Constructor and binding parsers both accept identifier keys.

## Goals / Non-Goals

Reuse static key handling without changing expression parsing or dotted access.

## Decisions

Normalize keywords to identifiers when either parser consumes an object key. Keeping this decision in one place avoids duplicating the keyword list across parsers or tracking grammar state in the lexer.

Read the keyword spelling from the original token's checked byte range. Keep the span intact and retain the existing tokens for quoted strings, variables, and computed keys.

Separate binding containers and entries while keeping one nesting limit. Let the expression machine own its work and value stacks and dispatch each continuation to the corresponding grammar rule. Group constructors, control flow and declarations separately. Retain the explicit stack so nested expressions can suspend and resume without recursive calls.

## Risks / Trade-offs

A broad conversion could accept invalid key tokens. Test all keyword spellings and retain the existing diagnostics for invalid keys.

Moving reductions could change precedence, error context or stack usage. Verify source spans, parser stack limits, and result and diagnostic parity with the previous implementation outside the new syntax.
