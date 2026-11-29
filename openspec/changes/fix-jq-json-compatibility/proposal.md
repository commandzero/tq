## Why

Jetfire sessions and paired probes exposed two differences from jq. JSON line metadata advances on an unterminated final line, and JSON identity conversion to TOON rejects repeated keys that document execution accepts.

## What Changes

- Use jq's LF-based line counter for ordinary JSON document queries that observe input line metadata.
- Normalize repeated JSON object keys in the optimized TOON conversion path and report the active duplicate policy.

## Capabilities

### Modified Capabilities

- `jq-regex-date-platform` covers the JSON input line counter at EOF.
- `streaming-transcode` covers document-equivalent JSON duplicate resolution.

## Impact

The changes affect CLI input metadata, transcode planning and reports, and their regression tests.
