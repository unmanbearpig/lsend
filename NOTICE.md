# Third-party notices

This project contains a source snapshot of the official LocalSend Rust core in
`vendor/localsend-core` and adapts the official CLI's persistent identity
format. LocalSend is copyright its contributors and is distributed under the
Apache License 2.0 included in [`LICENSE`](LICENSE).

The snapshot comes from:

- Repository: <https://github.com/localsend/localsend>
- Revision: `cf8cd2caa400b36aa647606511381057be4e5a9a`
- Revision date: 2026-08-12

One nonbehavioral module-level lint annotation is applied to the vendored
WebRTC signaling source when that optional feature is disabled. See
`vendor/localsend-core/UPSTREAM.md`.
