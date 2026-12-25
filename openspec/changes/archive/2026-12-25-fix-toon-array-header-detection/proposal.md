## Why

Automatic detection in 0.5.1 could panic on a Unicode key or a lone closing bracket before parsing (#107). The probe now checks for an opening bracket, but these inputs need regression coverage.

## What Changes

- Check both inputs with automatic detection, proxy mode and explicit TOON.
- Document how detection distinguishes JSON arrays from counted TOON headers.

## Capabilities

### Modified Capabilities

- `tq-cli` specifies how detection handles closing brackets outside root array headers.

## Impact

The CLI tests and compatibility cases exercise the existing probe. Parser syntax and format selection stay the same.
