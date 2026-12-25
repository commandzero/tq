## Context

The probe sees any first line, including a closing bracket at byte zero or after a multibyte character.

## Decision

The probe already strips the opening bracket and splits once at the closing bracket. Exercise it through the CLI with exact output and exit status checks. Reuse the existing fragmented input tests for JSON and counted TOON arrays.
