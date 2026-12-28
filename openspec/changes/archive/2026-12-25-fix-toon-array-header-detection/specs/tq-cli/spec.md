## ADDED Requirements

### Requirement: Safe root array detection
Automatic detection SHALL require an opening `[` for a root counted TOON array and handle other lines containing `]` without panicking.

#### Scenario: Unicode key with an empty array
- **WHEN** `tq -c '.'` reads `é: []`
- **THEN** it exits successfully and emits `{"é":[]}` just as explicit TOON does

#### Scenario: Lone closing bracket
- **WHEN** `tq -c '.'` reads `]` with or without `-x`
- **THEN** it exits successfully and emits the JSON string `"]"`

#### Scenario: Array formats retain their precedence
- **WHEN** automatic detection reads `[1,2]` or `[2]: 1,2`
- **THEN** it selects JSON for the former and TOON for the latter, yielding `[1,2]` in both cases
