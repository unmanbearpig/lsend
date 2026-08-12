# lsend documentation

Start with the project [README](../README.md) for installation and a short
walkthrough. The documents here explain the contracts that should remain
stable as the implementation evolves.

## User documentation

- [CLI reference](cli-reference.md) — commands, flags, target syntax, streams,
  JSON Lines, environment variables, and exit codes.
- [Troubleshooting](troubleshooting.md) — discovery, TLS, PIN, filesystem, and
  known connection-shutdown messages.
- [Security policy](../SECURITY.md) — trust assumptions and safe deployment
  guidance.

## Maintainer documentation

- [Architecture](architecture.md) — process lifetime, send/receive data flows,
  module boundaries, and security invariants.
- [Interoperability and testing](interoperability.md) — compatibility oracle,
  test matrix, manual checks, and the upstream-core update procedure.
- [Why not `localsend-rs`?](localsend-rs-audit.md) — evidence behind the new
  implementation and a comparison of both approaches.
- [Contributing](../CONTRIBUTING.md) — checks and change discipline.

## Project status

Version 0.1 implements the critical LocalSend v2.2 file/text path. Pairing,
browser share links, recursive directory sending, packaged releases, and a
network `doctor` command are intentionally outside this milestone.
