# Architecture

## Goals

`lsend` is a short-lived, scriptable LocalSend peer. It aims to behave like a
normal command-line program while remaining compatible with official LocalSend
clients:

- no daemon is required;
- file and text inputs are unambiguous;
- protocol and cryptographic behavior come from the official Rust core;
- human and machine-readable output share the same command engine;
- a file is never reported as received before it is validated and published.

The first milestone deliberately does not implement pairing, browser share
links, reverse downloads, recursive directory traversal, or service mode.

## Layering

```text
CLI parser                         src/cli.rs
    |
command orchestration              src/commands/*
    |             \
peer lifecycle    target resolver  output/error contracts
src/peer.rs       src/target.rs    src/output.rs, src/error.rs
    |             /
persistent identity               src/identity.rs
    |
official LocalSend Rust core       vendor/localsend-core
    |
multicast + HTTP/HTTPS + mTLS + streamed bodies
```

The vendored core owns protocol DTOs, HTTPS client/server behavior, certificate
verification, discovery, multicast sockets, hashing primitives, and transfer
session state. `lsend` owns policy: command arguments, peer lifetime, target
selection, prompting, filesystem publication, output, and exit status.

Direct calls into the core are concentrated in the identity, peer, target, and
command modules. A future core update should not change the public CLI merely
because an upstream Rust type changed.

## Command-scoped peer

Every command loads the same persistent identity and starts a real LocalSend
HTTPS listener. The listener port and certificate fingerprint advertised during
discovery therefore describe the process that is actually running.

- `receive` defaults to port 53317 so other peers can find it conventionally.
- `discover`, `send`, and `text` default to an ephemeral listener port.
- IPv4 and IPv6 multicast discovery run for the command lifetime.
- Shutdown stops both the HTTP server and discovery service, with a bounded
  wait so a broken peer cannot hang command exit forever.

This avoids a central defect in older third-party clients: advertising an
invented fingerprint or port without presenting the corresponding identity on
the wire.

## Persistent identity and TLS

The identity is one PEM file containing a self-signed certificate followed by
its private key. Its default path is:

```text
$XDG_CONFIG_HOME/lsend/identity.pem
```

or, when `XDG_CONFIG_HOME` is unset:

```text
~/.config/lsend/identity.pem
```

On Unix, `lsend` forces the configuration directory to mode `0700` and creates
the identity as `0600`. The alias and listener port are invocation-specific;
the certificate and derived fingerprint persist.

Normal LocalSend HTTPS is mutual TLS. The sender presents this certificate as
its client identity and pins the receiver certificate fingerprint. For a peer
found through discovery, the advertised fingerprint is used. For a direct
HTTPS address, registration is trust-on-first-contact within that invocation;
the observed fingerprint is then pinned for preparation and upload. There is
no automatic fallback from HTTPS to HTTP.

## Send flow

```text
validate paths -> hash files -> start peer -> resolve target
      -> pin receiver certificate -> prepare upload
      -> receiver selects files -> stream each accepted file
      -> report complete/partial -> stop peer
```

Important properties:

1. Every `send` argument must be an existing readable regular file. A typo is
   an input error, never an implicit text message.
2. SHA-256 is computed before preparation by default. `--no-checksum` removes
   that pass but does not disable the receiver's declared-size validation.
3. File bodies are streamed with bounded channels rather than read wholesale
   into memory.
4. Accepted files are sent sequentially. Progress events are emitted once per
   second for long uploads.
5. Ctrl-C cancels the active request. A peer-originated cancellation is honored
   only when its session ID and source IP match the resolved target.
6. If a receiver accepts only some offered files, accepted files are sent and
   the command exits with the partial-result code.

Text uses the same protocol flow with an explicit in-memory `message.txt`
offer and preview. It is a separate command so paths and text can never be
confused.

## Receive flow

```text
start HTTPS peer -> advertise ready -> receive prepare request
      -> prompt or auto-accept -> create temp file under output root
      -> stream bounded chunks -> flush -> verify exact size
      -> verify advertised SHA-256 -> apply timestamps
      -> publish according to collision policy -> acknowledge upload
```

Publication happens before the upload handler returns success. Consequently,
the sender cannot receive a successful upload response while the receiver is
still deciding whether the final destination can be created.

Remote path components are discarded. The remaining name is sanitized for
cross-platform illegal characters and special names. Terminal control
characters in aliases, filenames, messages, and errors are neutralized before
human rendering.

Temporary files are created inside the selected output directory. This keeps
publication on one filesystem:

- `rename` and `reject` use a hard link to claim a destination without a
  time-of-check/time-of-use overwrite window;
- `overwrite` persists the temporary path over the destination using the
  platform rename operation.

Filesystems without hard-link support cannot currently use `rename` or
`reject`; the upload fails safely and the temporary file is removed. Use
`overwrite` only when replacing an existing path is intended.

## Acceptance and session policy

`prompt` is the default and is allowed only when stdin is a terminal. The
receiver declines unless the user answers `y` or `yes`. JSON mode cannot be
combined with prompts, because an unattended process must opt into
`--accept all` explicitly.

Only one normal v2 transfer session is active at a time; the official core
handles busy responses and PIN attempt limits. Text previews are displayed as
messages and do not create output files.

## Output and errors

The command engine emits named events through one `Emitter`:

- in human mode, status/progress goes to stderr and completed results go to
  stdout;
- in JSON mode, every event is a single object on stdout and tracing remains
  on stderr;
- errors map to stable process-level classes in `src/error.rs`.

Scripts should branch on exit code and event name, and tolerate additional JSON
fields in later compatible releases.

## Security invariants

Changes must preserve these invariants:

1. HTTPS transfer requests use a client certificate.
2. File bytes are not sent until the receiver certificate is pinned.
3. HTTP is used only when the target explicitly begins with `http://`.
4. Unattended receiving requires an explicit acceptance policy.
5. Peer-controlled paths cannot escape the selected output root.
6. A file is published only after size and any advertised checksum validate.
7. No-clobber collision modes cannot overwrite an existing destination.
8. PIN values and private-key material never enter normal output or tracing.
9. Peer-controlled text cannot inject terminal control sequences.

See [SECURITY.md](../SECURITY.md) for the operational trust model.
