# Contributing

## Before changing code

Read [Architecture](docs/architecture.md), especially the security invariants,
and [Interoperability](docs/interoperability.md). Changes to TLS, discovery,
identity, receive publication, or transfer lifecycle require an official-core
oracle test; a self-to-self test alone is insufficient.

Keep unrelated work out of the same commit. In particular, commit an upstream
core snapshot separately from local adapters and command behavior.

## Local checks

Rust 1.93 or newer is required. Run:

```sh
cargo fmt -p lsend --check
cargo clippy -p lsend --all-targets --no-deps --locked -- -D warnings
cargo test -p localsend --features full --locked
cargo test -p lsend --locked
cargo build --locked --release -p lsend
```

The network tests open local HTTPS and multicast sockets. If the environment
prevents that, state exactly which checks could not run rather than replacing
them with weaker assertions.

## Test expectations

- Parser, target syntax, sanitization, collision, and error-mapping changes
  should have focused unit tests.
- Wire-protocol, TLS, discovery, or lifecycle changes should exercise the
  official core in the opposite role.
- Receiver tests must assert final file contents and verify that invalid data
  never appears at a published path.
- Network tests need explicit timeouts and independent identities.
- Bugs should gain regression tests before or with the fix.

## CLI compatibility

Exit-code meanings and JSON event names are public automation contracts. Add
fields compatibly; do not silently rename or repurpose existing fields. Human
wording may improve, but stdout/stderr roles should remain stable.

New unattended receive behavior must require explicit user intent. Never make
`--json receive` imply acceptance by itself.

## Vendored core

`vendor/localsend-core` is a pinned official snapshot, not a general place for
local feature work. Follow the update procedure in
[Interoperability](docs/interoperability.md#updating-the-official-core). Every
local difference must be documented in `vendor/localsend-core/UPSTREAM.md` and
`NOTICE.md`.

Do not run whole-workspace formatting if it rewrites the vendored snapshot.
Format the application with:

```sh
cargo fmt -p lsend
```

## Documentation

Update the relevant document when changing flags, defaults, trust behavior,
JSON events, exit codes, test gates, known limitations, or vendored provenance.
Examples must be safe to paste and must not encourage putting PINs in committed
scripts.

## Commit style

Use small imperative Conventional Commit subjects where practical:

```text
feat: add paired-only receive policy
fix: preserve scoped IPv6 target during cancellation
docs: explain direct HTTPS trust-on-first-contact
test: cover official-client checksum rejection
chore: update official LocalSend core snapshot
```

Avoid mixing generated build output, received files, private identities, or
unrelated formatting into a source commit.
