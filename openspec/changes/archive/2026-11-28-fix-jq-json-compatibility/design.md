## Decisions

- Query analysis enables bounded, line-aware reading for ordinary JSON when a filter observes `input_line_number`. The reader counts LF while the JSON parser tracks source positions for diagnostics.
- JSON transcode selects the existing last-value-first-position preparation policy. Strict TOON retains its duplicate rejection policy. The typed plan verifies the policy against the selected syntax.
- Conversion tests compare canonical framed and unframed output against document execution. Input tests cover normal evaluation and the pull cursor.
