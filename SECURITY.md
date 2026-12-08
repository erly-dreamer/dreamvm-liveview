# Security policy

## Report a vulnerability privately

If you think you've found a vulnerability in `dreamvm-liveview`, use the
repository's [private vulnerability report form](https://github.com/erly-dreamer/dreamvm-liveview/security/advisories/new).
That opens a private conversation with the maintainers through GitHub Security
Advisories.

Please include enough detail to reproduce the issue:

- The `dreamvm-liveview`, `dreamvm`, and Phoenix LiveView versions.
- The smallest template, callback, or input that triggers the behavior.
- The boundary you expected to hold (for example, HTML/attribute escaping,
  budget enforcement, or wire decoding).

Remove credentials, cookies, and customer data before attaching logs.

## Supported versions

The `0.1.x` release series receives security fixes.

## Trust boundary

`dreamvm-liveview` uses `#![forbid(unsafe_code)]`, checks HTML and SVG template
structure at compile time, escapes dynamic values by context, and enforces
configurable `Limits` and `ProjectionBudget` bounds on incoming events and
rendered output. Rust callbacks run in the host DREAM process and share its OS
permissions; hostile native code requires an OS-level isolation boundary.
