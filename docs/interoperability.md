# Interoperability and testing

## Compatibility policy

Passing `lsend -> lsend` tests is necessary but not sufficient. Two programs
can share the same incorrect assumption and still interoperate with each other.
The official LocalSend Rust core is the protocol oracle for automated tests,
and current official desktop/mobile applications are the release oracle for
manual tests.

The current core snapshot is from official LocalSend commit
[`cf8cd2caa400b36aa647606511381057be4e5a9a`](https://github.com/localsend/localsend/commit/cf8cd2caa400b36aa647606511381057be4e5a9a),
dated 2026-08-12. Provenance and the one nonbehavioral lint annotation are
recorded in [UPSTREAM.md](../vendor/localsend-core/UPSTREAM.md) and
[NOTICE.md](../NOTICE.md).

## Automated matrix

| Sender | Receiver | Test | What it proves |
| --- | --- | --- | --- |
| `lsend` process | `lsend` process | `tests/cli_interop.rs` | Real command parsing, independent persistent identities, HTTPS/mTLS, streaming, and collision rename. |
| `lsend` command engine | Official core server | `tests/official_core_oracle.rs` | Outgoing client certificate, receiver fingerprint pinning, preparation, and upload are official-compatible. |
| Official core client | `lsend` command engine | `tests/official_core_oracle.rs` | The receiver accepts official requests and safely consumes official streamed bodies. |
| Raw/core negative cases | Official core server | Vendored core tests | PIN, TLS pinning, malformed requests, cancellation, integrity, session, and resilience behavior. |

The vendored core's full test suite currently contains 135 passing tests: 78
unit tests and 57 integration tests. The `lsend` suite adds 11 unit tests, one
real two-process test, and two bidirectional oracle tests.

Run the release gate from the repository root:

```sh
cargo fmt -p lsend --check
cargo clippy -p lsend --all-targets --no-deps --locked -- -D warnings
cargo test -p localsend --features full --locked
cargo test -p lsend --locked
cargo build --locked --release -p lsend
```

Some tests bind loopback HTTPS listeners and multicast sockets. A sandbox that
forbids local networking cannot run the complete suite.

## Cases covered now

The committed tests and development smoke checks cover:

- independent client and server certificates with mutual TLS;
- matching and mismatching receiver fingerprints;
- a client missing its certificate;
- IPv4, IPv6, scoped IPv6, multicast discovery, subnet probing, and direct
  targeting;
- multiple files and duplicate destination names;
- streamed bodies, exact size, valid/invalid SHA-256, and publication only
  after validation;
- correct and incorrect PINs;
- receiver prompt and explicit auto-accept paths;
- cancellation, busy/declined requests, and partial outcomes;
- terminal-control neutralization and untrusted path flattening;
- persistent identity permissions and restart stability;
- locked release installation from a standalone clone.

During the 2026-08-12 manual smoke test, a LocalSend peer named `Strong
Blueberry` sent a 5.5 MB JPEG to an interactive `lsend receive`. The receiver
prompted, streamed, validated, published, and reported the completed path. The
peer then produced two harmless connection-shutdown warnings documented in
[Troubleshooting](troubleshooting.md#error-shutting-down-connection-after-success).

## Release matrix still required

Before describing version 0.1 as broadly production-tested, run both directions
against current official releases on real hardware:

| Platform | Official -> `lsend` | `lsend` -> official |
| --- | --- | --- |
| Android | Manual test required | Manual test required |
| iOS | Manual test required | Manual test required |
| Windows | Manual test required | Manual test required |
| macOS | Manual test required | Manual test required |
| Linux desktop | Manual test required | Manual test required |

For each direction cover at least one small file, a multi-file transfer, a file
large enough to show progress, a Unicode filename, duplicate names, decline,
correct/wrong PIN, and cancellation. Exercise multicast and a direct address.

Future CI should add Windows and macOS runners. Linux-only loopback tests cannot
prove platform filesystem semantics, interface enumeration, firewall behavior,
or scoped IPv6 behavior everywhere.

## Updating the official core

The core is vendored because it is not published as an independently versioned
crate and a Git dependency would pull the much larger application repository.
Treat updates like a dependency upgrade plus a protocol review:

1. Choose an exact clean official LocalSend commit; never vendor an uncommitted
   working tree or a moving branch.
2. Review its `packages/core/Cargo.toml`, license, changelog, protocol DTOs,
   HTTP/TLS configuration, discovery behavior, and public API changes.
3. Replace the complete `packages/core` snapshot. Preserve only the documented
   module-level lint annotation if it is still needed.
4. Update the revision and date in `vendor/localsend-core/UPSTREAM.md` and
   `NOTICE.md`.
5. Regenerate `Cargo.lock` intentionally and review dependency changes.
6. Run the full automated gate above, including both oracle directions.
7. Run the manual official-application matrix for compatibility-affecting
   releases.
8. Commit the snapshot separately from adapter/code changes so reviewers can
   distinguish upstream source from local behavior.

Do not patch protocol behavior in the vendored tree merely to make `lsend`
tests pass. Prefer an adapter change or an upstream fix. If a local behavioral
patch is unavoidable, document the diff and reason in `UPSTREAM.md`, add a
regression test, and call it out in release notes.

## Adding an interoperability regression

A compatibility bug should normally produce two tests:

1. a focused unit/integration case for the failed invariant;
2. an oracle case using the opposite official-core endpoint when the bug
   involves the wire protocol, identity, TLS, or transfer lifecycle.

Use independent temporary config/output directories. Assert received bytes and
final paths rather than relying only on successful HTTP status. Tests must
bound every listener wait and network operation so CI cannot hang indefinitely.
