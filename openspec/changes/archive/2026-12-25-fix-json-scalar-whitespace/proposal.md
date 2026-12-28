## Why

Removing the last LF from a whitespace-prefixed JSON scalar can change its type, cause a TOON error or bypass the filter under `-x` (#106).

## What Changes

- Detect a complete JSON null, boolean or number after leading JSON whitespace with or without a final LF.
- Preserve TOON, explicit format selection and passthrough for rejected input. Leave non-finite extensions unchanged.

## Capabilities

### Modified Capabilities

- `tq-cli` gains consistent automatic detection for whitespace-prefixed scalars.

## Impact

The shared format probe, internal adapter modules and regression tests change. No flags or dependencies change.
