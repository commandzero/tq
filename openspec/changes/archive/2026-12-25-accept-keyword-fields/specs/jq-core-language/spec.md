## ADDED Requirements

### Requirement: Keyword field names
Every keyword immediately following a single field dot SHALL act as the corresponding field name in root and nested lookups, optional access, assignment and fallback. Separate keywords SHALL retain their grammar.

#### Scenario: Read and update keyword fields
- **WHEN** a query reads `.label`, assigns `.item.break`, or evaluates `.item.if? // "missing"`
- **THEN** the results match the corresponding quoted bracket operations

#### Scenario: Preserve separate keywords
- **WHEN** a query evaluates `. and false` or `label $out | .label, break $out, .break`
- **THEN** the first returns false and the second emits only the label field before exiting the label
