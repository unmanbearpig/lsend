# CLI reference

## Synopsis

```text
lsend [GLOBAL OPTIONS] discover [OPTIONS]
lsend [GLOBAL OPTIONS] send --to TARGET [OPTIONS] PATH...
lsend [GLOBAL OPTIONS] text --to TARGET [OPTIONS] -- TEXT...
lsend [GLOBAL OPTIONS] receive [OPTIONS]
```

Global options may appear before or after the subcommand.

## Global options

| Option | Environment | Meaning |
| --- | --- | --- |
| `--alias NAME` | `LSEND_ALIAS` | Local device name. Defaults to the hostname without a trailing `.local`. |
| `--config-dir DIR` | `LSEND_CONFIG_DIR` | Absolute directory containing `identity.pem`. |
| `--json` | — | Emit one JSON object per event on stdout. |
| `-v`, `-vv` | `RUST_LOG` | Enable info or debug tracing on stderr. `RUST_LOG` takes precedence when set. |
| `--help` | — | Show command help. |
| `--version` | — | Show the `lsend` version. |

`--config-dir` must be absolute. Separate config directories create separate
LocalSend identities and fingerprints.

## `discover`

Listen for LocalSend peers and print those reachable during the discovery
window.

```text
lsend discover [--timeout DURATION] [--scan] [--listen-port PORT]
```

| Option | Default | Meaning |
| --- | --- | --- |
| `--timeout DURATION` | `3s` | Discovery window. Durations accept values such as `750ms`, `3s`, or `1m`. |
| `--scan` | off | Probe local IPv4 `/24` subnets in addition to normal discovery. |
| `--listen-port PORT` | `0` | Port advertised by this temporary peer; zero requests an ephemeral port. |

Human output contains one tab-separated row per device: alias, channel list,
and full fingerprint. JSON mode emits `listening`, optional `warning`, and one
final `devices` event.

Examples:

```sh
lsend discover
lsend --json discover --timeout 5s
lsend discover --scan --timeout 10s
```

## `send`

Send one or more regular files. Directories and missing paths are errors.

```text
lsend send --to TARGET [--pin PIN] [--timeout DURATION]
           [--listen-port PORT] [--no-checksum] PATH...
```

| Option | Default | Meaning |
| --- | --- | --- |
| `--to TARGET` | required | Device selector or direct endpoint described below. |
| `--pin PIN` | `LSEND_PIN` | PIN required by the receiver. |
| `--timeout DURATION` | `5s` | Time allowed to discover or register with the target. |
| `--listen-port PORT` | `0` | Port advertised by the temporary sending peer. |
| `--no-checksum` | off | Skip the sender's pre-transfer SHA-256 pass. |

By default every file is hashed before the receiver is contacted, then streamed
without loading the complete file into memory. File metadata includes MIME type
and available filesystem timestamps.

Examples:

```sh
lsend send --to "My Phone" report.pdf photo.jpg
lsend send --to fingerprint:ABCDEF0123 report.pdf
LSEND_PIN=123456 lsend send --to 192.168.1.40 report.pdf
```

## `text`

Send a text preview explicitly. Arguments are joined with spaces.

```text
lsend text --to TARGET [--pin PIN] [--timeout DURATION]
           [--listen-port PORT] -- TEXT...
```

Use `--` when text begins with a dash:

```sh
lsend text --to "My Phone" -- "build completed"
lsend text --to "My Phone" -- --not-a-flag
```

`text` never examines the filesystem. Conversely, `send` never turns a missing
path into text.

## `receive`

Run a foreground HTTPS receiver until Ctrl-C.

```text
lsend receive [--output DIR] [--accept prompt|all] [--pin PIN]
              [--port PORT] [--once]
              [--collision rename|overwrite|reject]
```

| Option | Default | Meaning |
| --- | --- | --- |
| `-o, --output DIR` | OS Downloads directory, then current directory | Destination root for completed files. Created if missing. |
| `--accept prompt` | selected | Ask on the terminal for every request; Enter alone declines. |
| `--accept all` | — | Accept any authenticated LocalSend peer, subject to an optional PIN. |
| `--pin PIN` | `LSEND_PIN` | Require this PIN from senders. |
| `--port PORT` | `53317` | HTTPS listener port; zero requests an ephemeral port. |
| `--once` | off | Exit after one accepted text message or completed transfer session. |
| `--collision rename` | selected | Append ` (1)`, ` (2)`, and so on without clobbering. |
| `--collision reject` | — | Fail a file whose destination exists. |
| `--collision overwrite` | — | Replace the destination through the platform rename operation. |

Prompt mode requires an interactive stdin. For automation, acceptance must be
explicit:

```sh
lsend --json receive --accept all --once --output ./incoming
```

For predictable placement, always pass `--output`. Otherwise the platform
Downloads directory is used when detectable, with the current directory as a
fallback.

`rename` and `reject` use hard links for atomic no-clobber publication. On a
filesystem that does not support hard links, they fail safely rather than fall
back to a race-prone copy.

## Target syntax

| Form | Resolution |
| --- | --- |
| `My Phone` | Case-insensitive discovered alias or exact full fingerprint. |
| `alias:My Phone` | Explicit alias; useful when the alias contains `:`. |
| `fingerprint:ABC...` | Explicit full certificate fingerprint. |
| `192.168.1.40` | Direct HTTPS on port 53317. |
| `192.168.1.40:54444` | Direct HTTPS on an explicit port. |
| `[2001:db8::10]:53317` | Direct bracketed IPv6. |
| `[fe80::1%3]:53317` | Direct scoped IPv6. |
| `https://host.example:54444` | Direct HTTPS hostname. |
| `http://192.168.1.40:53317` | Explicit unencrypted HTTP. |

A bare DNS hostname is treated as an alias; use an `https://` URL or append a
port for direct DNS resolution. Duplicate aliases fail deterministically and
ask the caller to select by fingerprint.

Direct HTTPS uses trust-on-first-contact for registration and pins the observed
certificate for the rest of that command. Discovery-based targeting pins the
fingerprint supplied through LocalSend discovery.

## PIN input

Both senders and receivers accept `--pin` or `LSEND_PIN`:

```sh
LSEND_PIN=123456 lsend receive --accept all
LSEND_PIN=123456 lsend send --to workstation report.pdf
```

The environment avoids shell-history exposure but is not a secret store;
privileged local processes may be able to inspect it. PIN values are hidden
from Clap diagnostics and are not emitted in JSON or tracing.

## Output streams

In human mode:

- stdout contains results such as discovered devices, received paths, text
  messages, and final completion summaries;
- stderr contains status, prompts, progress, warnings, tracing, and errors.

This allows a script to capture completed results while leaving progress on the
terminal.

In `--json` mode all command events are JSON Lines on stdout. Tracing remains on
stderr. Important event names include:

| Command | Events |
| --- | --- |
| discover | `listening`, `warning`, `devices` |
| send/text | `hashing`, `resolving`, `target`, `awaitingAcceptance`, `accepted`, `fileStarted`, `progress`, `fileComplete`, `complete`, `warning`, `error` |
| receive | `ready`, `accepted`, `declined`, `message`, `fileStarted`, `fileComplete`, `fileFailed`, `complete`, `cancelled`, `aborted`, `stopping`, `warning`, `error` |

Example:

```json
{"event":"resolving","target":"phone"}
{"event":"accepted","sessionId":"...","acceptedFiles":1,"acceptedBytes":42}
{"event":"fileComplete","fileName":"note.txt","size":42}
{"event":"complete","kind":"files","files":1,"bytes":42,"elapsedMs":12}
```

Consumers should select on `event`, use documented fields, and tolerate extra
fields added in later releases. An `error` event contains `message` and
`exitCode`.

## Exit codes

| Code | Class | Typical causes |
| --- | --- | --- |
| 0 | Success | All requested work completed. |
| 1 | Internal | Unexpected runtime or filesystem failure. |
| 2 | Input | Invalid flag, missing/unreadable file, invalid target syntax. |
| 3 | Target | No matching peer, ambiguous alias, direct-resolution timeout. |
| 4 | Rejected | Declined request, busy receiver, or rate limit. |
| 5 | Authentication | Missing or incorrect PIN. |
| 6 | Network/TLS | Bind, connect, HTTP, certificate, or server-stream failure. |
| 7 | Integrity | Size/hash mismatch or invalid transfer response. |
| 8 | Cancelled/partial | Ctrl-C, peer cancellation, or only some files accepted. |

Clap may also use its conventional code for syntax errors detected before
`lsend` starts the command engine.
