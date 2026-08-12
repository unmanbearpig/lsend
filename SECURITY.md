# Security

## Scope

`lsend` accepts network requests and peer-controlled metadata on the local
network. Treat receive policy and output-directory handling as security
boundaries.

## Defaults

- Normal LocalSend traffic uses HTTPS with a persistent client certificate.
- A discovered HTTPS peer's certificate fingerprint is pinned before transfer
  metadata or file bytes are sent.
- Direct HTTPS uses trust-on-first-contact for the discovery/register request,
  then pins that certificate for the transfer in the same invocation.
- There is no automatic downgrade to HTTP; `http://` must be explicit.
- Interactive confirmation is the default receive policy.
- JSON/non-interactive receive mode requires explicit `--accept all`.
- Private identities are created with mode `0600` inside a `0700` configuration
  directory on Unix.
- Remote paths are flattened and sanitized. File bodies are staged under the
  selected output root and published only after size/hash validation.
- Peer-controlled terminal control characters are neutralized in human output.

## Operational guidance

`--accept all` should only be used on a trusted network, ideally together with
`--pin`. PINs can be supplied through `LSEND_PIN` to keep them out of shell
history, but environment variables may still be readable by sufficiently
privileged local processes.

Do not expose an `lsend receive` listener directly to the public internet.
LocalSend discovery and the current acceptance/rate-limit model are designed
for local networks.

## Reporting

Do not open a public issue containing an undisclosed exploitable vulnerability
or private key material. Contact the project owner privately once a security
contact is published. Until then, retain the reproducer locally and open a
minimal issue asking for a private reporting channel.

