# Streaming Transcode Specification

## Purpose

Define bounded-memory identity conversion from structural input events to
canonical TOON without constructing a complete runtime document.

## Requirements

### Requirement: Proven transcode eligibility
The system SHALL select the transcode plan only when analysis proves that the resolved query is semantic identity, the selected decoder exposes ordered structural events with the requested duplicate-key semantics, and the requested output is canonical TOON 4.4 with supported options. The proof MUST be complete before semantic input consumption. If any condition fails, the system SHALL select another sound plan without speculative transcode output. Removed folding options SHALL NOT remain proof conditions.

#### Scenario: JSON identity conversion
- **WHEN** a JSON input uses the identity query and default TOON writer options
- **THEN** the system selects the transcode plan before decoding the root value

#### Scenario: Implicit identity conversion
- **WHEN** the CLI supplies its implicit identity query for eligible JSON-to-TOON conversion
- **THEN** the system applies the same transcode proof as it does for an explicit `.` query

#### Scenario: Unsupported writer option
- **WHEN** a supported CLI invocation requests a writer option not supported by structural transcode
- **THEN** the system selects the document plan before consuming semantic input and explains the rejected transcode condition

#### Scenario: Non-identity query
- **WHEN** the query performs selection, projection, mutation, or any other non-identity operation
- **THEN** the system does not select the transcode plan

#### Scenario: Non-strict duplicate resolution
- **WHEN** a decoder's direct events cannot preserve required non-strict last-write-wins semantics
- **THEN** analysis chooses a path that can preserve those values before consuming input and does not claim direct event equivalence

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

### Requirement: Bounded transcode retention
The transcode plan SHALL NOT construct the complete root document or a result-sized output string. Retained memory, including active object/array shape preparations and recursive schema state, MUST remain bounded by configured aggregate preparation, nesting, token, decoder, writer and output-buffer limits rather than total input bytes. Canonical shape decisions SHALL permit delayed object-member publication; retained completed members MUST be releasable or securely spooled within those bounds.

#### Scenario: Wide root object
- **WHEN** identity conversion processes a wide object whose canonical shape remains undecided
- **THEN** completed members share bounded replay storage and spill or fail under configured limits instead of accumulating a root-sized DOM

#### Scenario: Deep input within limits
- **WHEN** input depth stays within the configured maximum
- **THEN** retained structural state grows with active depth rather than completed sibling count outside bounded preparation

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

### Requirement: Single-pass sequence publication
Direct sequence transcode SHALL consume each source once. It MUST NOT copy or
validate the complete source before structural decoding. It SHALL write and flush
the record separator when document decoding starts, before consuming the root
value.

#### Scenario: First sequence byte
- **WHEN** direct sequence transcode receives a document
- **THEN** the RS byte becomes observable before the complete document has been read

### Requirement: Single-source array preparation
When TOON 4.4 array or keyed-object syntax requires a final count or recursive layout decision, the transcode plan SHALL retain one replayable representation of each pending element or entry. All active replay preparations, schema state and transient composites MUST share the configured in-memory budget. Once exhausted, eligible root/object-field preparations SHALL move to secure bounded spooling; unspillable state SHALL fail with a resource diagnostic rather than allocate past the aggregate budget. After the candidate closes, the writer MUST select the canonical position-appropriate form and replay stored values once in order.

#### Scenario: Unknown root array
- **WHEN** an unknown-length root array exceeds the shared in-memory preparation budget
- **THEN** preparation moves to disk, emits the final count before the body, replays every element once, and cleans up the spool

#### Scenario: Nested active arrays
- **WHEN** several object and array preparations are open at once
- **THEN** replay storage, schemas and transient composite state are charged to one shared budget, and exhaustion either spools an eligible preparation or returns a resource error

#### Scenario: Tabular candidate becomes ineligible
- **WHEN** a later element invalidates the recursive schema inferred from earlier elements
- **THEN** the writer selects the canonical non-tabular layout without losing, duplicating, or reordering earlier elements

#### Scenario: Keyed candidate becomes ineligible
- **WHEN** a late object entry contains an array, an empty object, or an incompatible nested field
- **THEN** the entire object uses canonical expanded form and no speculative keyed header escapes

### Requirement: Framing-aware output commitment
TOON Text Sequence transcode output SHALL write each record incrementally and
MAY leave an incomplete final record when a late input, resource, or output error
occurs. Earlier complete records MUST remain valid. Unframed output SHALL remain
unpublished until the input document succeeds and exactly-one-result cardinality
is established, using bounded memory and secure spooling when necessary.

#### Scenario: Late error in sequence mode
- **WHEN** malformed input is discovered after bytes of the current framed result were written
- **THEN** the process exits nonzero, reports the late failure, and does not describe the incomplete record as valid output

#### Scenario: Late error in unframed mode
- **WHEN** malformed input is discovered while preparing an unframed identity result
- **THEN** no bytes from that result are written to stdout and temporary storage is cleaned up

#### Scenario: Multiple unframed results
- **WHEN** identity conversion would produce more than one unframed result
- **THEN** the system reports a cardinality error without publishing either result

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


