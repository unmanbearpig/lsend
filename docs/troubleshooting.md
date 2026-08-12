# Troubleshooting

Start with the exact command, exit code, and stderr. Add `-v` for lifecycle
messages or `-vv` for debug tracing:

```sh
lsend -vv discover --timeout 5s
```

If `RUST_LOG` is set, it controls the tracing filter and takes precedence over
the verbosity-derived default.

## No devices found

Check the following in order:

1. Both devices are on the same LAN and the official LocalSend app is visible
   to nearby devices.
2. The network does not have client isolation enabled. Guest Wi-Fi commonly
   blocks peer-to-peer traffic.
3. UDP multicast and TCP port 53317 are allowed by local firewalls.
4. VPN, container, and virtual-machine interfaces are not routing the traffic
   away from the intended LAN.
5. Try a longer window and IPv4 subnet probing:

   ```sh
   lsend discover --scan --timeout 10s
   ```

6. Bypass multicast with the address displayed by the other device:

   ```sh
   lsend send --to https://192.168.1.40:53317 file.zip
   ```

There is intentionally no silent HTTPS-to-HTTP fallback. If a peer exposes
only HTTP, its target must begin with `http://`.

## Target is ambiguous

Aliases are not globally unique. When multiple peers have the same
case-insensitive alias, inspect `lsend discover` and select the full fingerprint:

```sh
lsend send --to fingerprint:FULL_FINGERPRINT file.zip
```

## PIN required, invalid, or rate limited

Supply the same PIN configured on the receiver:

```sh
LSEND_PIN=123456 lsend send --to phone file.zip
```

Repeated failures may trigger the official core's attempt limit. Wait for the
receiver's rate-limit window or restart the explicitly controlled receiver;
do not retry in a tight loop.

## Cannot bind port 53317

Another LocalSend process is probably listening. Stop it, select a different
port, or let the operating system choose one:

```sh
lsend receive --port 0
```

The chosen port is shown in the `Ready` line and in the JSON `ready.port`
field. A direct sender must target that port if multicast discovery cannot
advertise it.

## File went to an unexpected directory

The receive destination is selected in this order:

1. `--output DIR`;
2. the operating system's detected Downloads directory;
3. the current working directory.

Use an explicit destination for scripts and when running from a source tree:

```sh
lsend receive --output "$HOME/Downloads"
```

## Existing destination or publication failure

The default `rename` policy never overwrites. It chooses names such as
`report (1).pdf`. `reject` also guarantees no clobber. Both modes use hard
links, so a filesystem without hard-link support produces a safe upload
failure. `overwrite` is available only when replacement is intentional:

```sh
lsend receive --collision overwrite --output ./incoming
```

A failed size or checksum validation is never published under the final name;
the hidden temporary file is removed when its receive task ends.

## `error shutting down connection` after success

You may see this after an official client successfully sends a file:

```text
WARN Failed to serve connection: error shutting down connection
```

When it appears after both the per-file `Received` line and the final session
summary, it is harmless teardown noise. The client has closed an HTTP/TLS
connection before Hyper finishes its graceful `AsyncWrite::shutdown`. A normal
transfer uses multiple connections, so the message may appear more than once.

The `Received` line is emitted only after the body is flushed, its exact size
and any advertised SHA-256 checksum have passed, and the file has been
published at the displayed path.

Do not dismiss the message if the transfer lacks a final completion summary or
also reports `fileFailed`, a size/hash mismatch, a TLS handshake error, or a
nonzero exit status. Those indicate a separate failure. This shutdown-only
warning originates in the vendored official server and is tracked as a logging
polish issue rather than a data-integrity issue.

## Invalid identity file

An error naming `identity.pem` means the saved certificate/key pair could not
be parsed. Do not overwrite it blindly if peers rely on its fingerprint. Move
it aside and allow `lsend` to generate a new identity:

```sh
mv "$HOME/.config/lsend/identity.pem" \
   "$HOME/.config/lsend/identity.pem.backup"
lsend discover
```

This changes the device fingerprint. Any future paired-device state would need
to be updated.

## Collecting a useful report

For a reproducible bug report, include:

- `lsend --version` and operating system;
- sender and receiver product/version;
- exact command with PINs and private paths removed;
- exit code and `-vv` stderr;
- whether alias, fingerprint, multicast, scan, or direct address was used;
- IPv4/IPv6, interface type, VPN/container involvement, and firewall behavior;
- file count and approximate sizes, without attaching private files.

Never include `identity.pem`, private keys, PINs, or undisclosed sensitive file
contents.
