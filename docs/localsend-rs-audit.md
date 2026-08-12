# Why a new CLI instead of `localsend-rs`?

Audit date: 2026-08-12

## Verdict

The published `localsend-rs` 0.1.2 cannot reliably receive files in headless
mode and cannot authenticate to the current official LocalSend HTTPS server.
The much newer GitHub branch fixes several receiver-safety problems, but the
audited revision is not standalone-buildable and still omits the client
certificate required by official LocalSend.

Building `lsend` as a small command layer over a pinned official core is less
risky than repairing a second protocol/TLS implementation. It trades some
upstream API stability and repository size for much stronger compatibility
evidence.

## Sources audited

| Source | Version/revision | Role |
| --- | --- | --- |
| [Official LocalSend](https://github.com/localsend/localsend/commit/cf8cd2caa400b36aa647606511381057be4e5a9a) | `cf8cd2caa400b36aa647606511381057be4e5a9a`, 2026-08-12 | Official app, Rust core, and official interactive CLI 1.18.1. |
| [LocalSend protocol](https://github.com/localsend/protocol/commit/62bd3406ec80d62f2ed46269cdc06c4dcc391083) | `62bd3406ec80d62f2ed46269cdc06c4dcc391083`, 2026-08-08 | Protocol v2.2 specification. |
| [`localsend-rs` GitHub](https://github.com/CrossCopy/localsend-rs/commit/90922394181d0c1e5f93fbba40951cf8947c760e) | `90922394181d0c1e5f93fbba40951cf8947c760e`, 2026-08-06 | Newer unreleased CrossCopy tree. |
| `localsend-rs` crates.io archive | 0.1.2, published 2026-01-16; SHA-256 `aed705156f2bd9148a8d13eb9944eb7a90a8654bed9dc8526aff0ff3eb6cce1f` | Code installed by `cargo install localsend-rs`. |

The findings below distinguish the published crate from GitHub `main`; they
are materially different programs despite sharing version metadata.

## Reproduced failures in published 0.1.2

### Headless auto-accept is not connected

`receive --auto-accept` prints the selected value but does not pass an
acceptance policy to the server. The HTTP handler sends a pending decision to
the TUI channel and waits up to 60 seconds. Plain receive mode never consumes
that event, so it ultimately declines every request. `--pin` is similarly
displayed without enforcing receiver policy.

This directly explains why an apparently ready headless receiver never accepts
a sender.

### HTTPS identity is incompatible

The client disables normal certificate validation and does not present a client
certificate. The send command advertises HTTPS with a random fingerprint and a
fixed port without owning the corresponding persistent certificate/listener.

The current official server requires a client certificate for ordinary
LocalSend HTTPS connections. A certificate-less probe was rejected during the
TLS handshake with `certificate required`; the official core also has a
regression test for this behavior.

### Receiving is unbounded and unsafe

The receiver collects an entire request body into memory before writing it. It
then joins the peer-provided name directly to the output path and overwrites the
destination. It lacks traversal protection, a collision policy, temporary-file
publication, declared-size validation, and SHA-256 verification.

### Session and CLI behavior hide failures

- Upload tokens are deterministic combinations of session and file IDs rather
  than random capabilities.
- Multi-file sessions can remain occupied until a five-minute stale timeout.
- A missing file argument silently becomes a text message.
- Direct targets accept only a bare IP at the default port.
- Registration errors are discarded before preparation continues.
- Tests cover internal units but not real CLI-to-official interoperability.

## Improvements and blockers on GitHub `main`

The audited GitHub branch deserves credit for wiring PIN/auto-accept, streaming
uploads, checking hashes, and publishing safer filenames. Those changes remove
several published defects. Two deterministic release blockers remain.

### The repository does not build standalone

Its manifest has unconditional path dependencies outside the checkout:

```text
../../packages/crosscopy-file-service
../../packages/crosscopy-safe-fs
../../packages/crosscopy-ipc
```

A clean clone therefore fails before compilation. The audited CI workflow
checks out only `localsend-rs`, so it cannot supply those sibling paths either.

### The HTTPS client still has no client identity

The fingerprint-pinned TLS builder ends with `with_no_client_auth()`. This is
incompatible with the official normal HTTPS endpoint, whose outgoing clients
use `with_client_auth_cert(...)` and whose server rejects missing certificates.
Self-to-self TLS tests cannot detect the mismatch because both sides implement
the same more-permissive assumption.

Additional gaps include ephemeral/inconsistent sender identity, an HTTPS direct
probe without a client certificate, IPv4-only multicast, protocol 2.1
advertising, and no official implementation oracle in CI.

## New `lsend` versus repairing `localsend-rs`

| Dimension | New `lsend` over official core | Repair `localsend-rs` |
| --- | --- | --- |
| Official compatibility | Strong: protocol and TLS machinery are official; both oracle directions are tested. | Requires reconstructing mTLS, identity, and discovery behavior and proving it independently. |
| Standalone build | Yes; official core snapshot is inside the repository. | Audited GitHub tree requires missing CrossCopy siblings. |
| Receive safety | Streamed temp files, path flattening, size/hash validation, explicit collision policy, publish-before-ack. | Published crate is unsafe; current branch improves substantially but still needs complete audit coverage. |
| CLI behavior | Separate `send` and `text`, direct/alias/fingerprint targets, JSON Lines, stable exit classes. | Existing command/TUI code is reusable but preserves more legacy ambiguity and integration coupling. |
| Maintenance | Must review official-core snapshots and adapt to an unstable Rust API. | Must maintain an independent protocol/security stack and chase official changes. |
| Repository size | Larger because the core is vendored. | Smaller standalone intent, though current external monorepo dependencies undermine it. |
| Licensing | Apache-2.0 with upstream notices. | Existing MIT project identity can be preserved. |
| Upstream independence | CLI UX and releases remain independent; core behavior tracks a pinned official revision. | Full implementation and release cadence are independent, including all compatibility burden. |

## Pros and cons of the chosen approach

### Advantages

- Current protocol v2.2, mutual TLS, certificate pinning, IPv4/IPv6 discovery,
  streaming, cancellation, and server state are reused rather than re-created.
- The command layer stays focused and reviewable.
- Persistent identity is truthful: the advertised fingerprint matches the
  certificate presented on the wire.
- Bidirectional official-core tests catch errors that self-interoperability
  cannot.
- The standalone checkout builds without Flutter or sibling CrossCopy trees.

### Costs

- The official core is versioned `0.1.0` and has no stable published API.
- Vendoring adds source and dependency-review overhead.
- Upstream snapshots must be reviewed, attributed, locked, and retested.
- The current CLI exposes only the v2 file/text milestone; pairing and browser
  share features exist in the core but still need safe command orchestration.
- Real mobile/desktop release testing remains necessary despite the automated
  oracle.

## Why not extend the official CLI directly?

The official project now contains a Rust CLI, but at the audited revision it is
an interactive hotkey application. It is not a Unix-style interface with
scriptable `discover`, `send`, `receive`, direct targeting, JSON output, and
stable exits. Extending it in the monorepo could reduce adapter work, but would
couple this tool's UX and release cadence to the upstream application tree.

The selected structure keeps protocol behavior official while allowing the
command contract to evolve independently.

## Decision rule going forward

Do not replace official-core behavior with local protocol code merely to reduce
the vendor directory or work around an API change. Reconsider the foundation
only if the core can no longer support a required CLI invariant, and compare
that cost against contributing the missing capability upstream first.
