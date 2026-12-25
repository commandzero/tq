## ADDED Requirements

### Requirement: Whitespace-prefixed JSON scalars
Automatic probing SHALL select JSON for a complete JSON null, boolean or number prefixed by JSON whitespace, including space, tab or CR, when the probe observes EOF or a final LF within its lookahead. Explicit input formats SHALL retain their own parsing rules.

#### Scenario: A valid scalar reaches the filter once
- **WHEN** a prefixed scalar is read with automatic detection or explicit JSON, including with `-x`
- **THEN** `-c type` emits exactly one JSON type name matching the value

#### Scenario: TOON retains native syntax and whitespace
- **WHEN** probing a TOON mapping or a TOON string containing Unicode whitespace around a scalar-like token
- **THEN** tq preserves the mapping or the complete string

#### Scenario: Lookahead ends inside a TOON key
- **WHEN** the lookahead limit falls immediately after a CR and the characters `null` in a longer TOON key
- **THEN** tq retains TOON detection without reading past the limit to decide

#### Scenario: Rejected input passes through
- **WHEN** `-x` receives rejected input resembling a prefixed scalar
- **THEN** tq returns the original bytes unchanged
