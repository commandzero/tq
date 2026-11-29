## MODIFIED Requirements

### Requirement: Document-equivalent output
For every accepted input, the transcode plan SHALL emit the same canonical TOON 4.4 bytes and result framing as the document plan under the same input and output options. It MUST preserve outer object encounter order, array order, supported exact numbers, string contents, booleans, nulls, and empty containers. Table-value object key order SHALL follow the recursive header order required by 4.4, identically in both paths.

#### Scenario: Differential identity conversion
- **WHEN** a correctness fixture is encoded through both transcode and forced-document plans
- **THEN** their output bytes and exit classifications are identical

#### Scenario: Exact number
- **WHEN** JSON contains an accepted number outside the lossless IEEE-754 integer range
- **THEN** transcode output preserves the same exact numeric value as document-mode output

#### Scenario: Ordered object
- **WHEN** an ordinary object uses non-lexicographic key order
- **THEN** transcode output preserves that encounter order

#### Scenario: Recursive keyed table
- **WHEN** a root object has two or more uniform object values with nested-uniform columns
- **THEN** both paths emit identical keyed headers, recursive field groups and entry rows

#### Scenario: Anonymous nested array
- **WHEN** an array of uniform objects is itself an anonymous array list item
- **THEN** both paths emit nested list form rather than a keyless fields-bearing header

### Requirement: Streaming duplicate-key limitation
The transcode plan SHALL keep the last value of a repeated JSON object key at the key's first encounter position. Strict TOON input SHALL reject repeated object paths. Transcode MUST decide object layout from the final retained members and MUST consume the source once within its existing preparation and spool limits. Explanations and run reports SHALL identify the active duplicate policy.

#### Scenario: Late JSON duplicate
- **WHEN** JSON identity transcode encounters a repeated key at any object depth
- **THEN** the last value replaces the earlier value in the original key position and the output agrees with document execution

#### Scenario: Framed and unframed duplicate handling
- **WHEN** JSON identity transcode writes a sequence record or a single unframed result containing repeated keys
- **THEN** the complete result uses the same last-value-first-position policy

#### Scenario: Strict TOON duplicate
- **WHEN** strict TOON transcode encounters a repeated object path
- **THEN** the decoder rejects the current document and normal publication boundaries still apply

#### Scenario: Atomic duplicate failure
- **WHEN** unframed strict TOON transcode encounters a repeated object path
- **THEN** it reports an input error and publishes no output bytes

### Requirement: Transcode observability
Human-readable and machine-readable explanations and run reports SHALL identify the transcode plan, its eligibility proof, duplicate-key policy, retained-state description, active limits, in-memory preparation high-water mark, spool bytes and output commitment mode. They MUST distinguish direct sequence publication from atomic unframed replay and describe shape-dependent object and array preparation without claiming that every object member is immediately writable or that upstream full-document streaming is bounded.

#### Scenario: Explain eligible transcode
- **WHEN** explanation is requested for an eligible JSON identity conversion
- **THEN** it reports `transcode`, no root materialization, object/array preparation policy, and output commitment mode

#### Scenario: Report array spool
- **WHEN** a transcode run moves array or unframed preparation to disk
- **THEN** its report records that spooling occurred and reports written and replayed byte counts

#### Scenario: Report object preparation
- **WHEN** a wide keyed-object candidate needs spooling
- **THEN** reports disclose its actual bounded retention and spool activity rather than describing an array-only or immediate-member path
