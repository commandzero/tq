## Context

The bounded probe discards leading JSON whitespace before deciding whether a single unquoted value needs an LF to select JSON.

## Goals / Non-Goals

Keep detection shared by readers and byte slices. Leave parser grammars, lookahead and replay unchanged.

## Decisions

Check the original prefix so that blank lines count as JSON whitespace. Accept only complete standard literals and numbers within tq’s existing numeric limits under this rule. The jq reader also accepts ambiguous non-finite tokens.

Keep the public adapter interface stable. Separate bounded probing and UTF-8 completion from decoding. Resolve automatic format selection once before dispatch. Give each document codec ownership of its validation and decoding rules.

For JSON sequences, separate incremental token scanning from record framing, recovery and diagnostics. Resume partially scanned tokens without replaying the record. Charge bytes across compaction and recovery and leave the next RS for the next record.

## Risks / Trade-offs

Broader trimming could discard TOON string content. Restrict the new rule to JSON whitespace and retain TOON preamble precedence. When the probe fills its byte budget it cannot confirm EOF without another read, so the existing tie-break still applies.
