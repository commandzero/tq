## ADDED Requirements

### Requirement: Keyword object keys
The language SHALL treat every unquoted keyword as its literal spelling in object constructor and destructuring key positions. Keywords in expressions and quoted, variable, and computed keys SHALL retain their existing meanings.

#### Scenario: Shorthand key
- **WHEN** `{label}` runs on `{"label":"v"}`
- **THEN** it emits `{"label":"v"}`

#### Scenario: Explicit key with a keyword expression
- **WHEN** `{if: (if true then 1 else 0 end)}` runs on `null`
- **THEN** it emits `{"if":1}`

#### Scenario: Object binding
- **WHEN** `. as {label: $x} | $x` runs on `{"label":"v"}`
- **THEN** it emits `"v"`
