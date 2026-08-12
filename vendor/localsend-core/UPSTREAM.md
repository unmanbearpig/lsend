# Upstream source

This directory is a snapshot of `packages/core` from
<https://github.com/localsend/localsend> at revision
`cf8cd2caa400b36aa647606511381057be4e5a9a` (2026-08-12).

The only local source change is a module-level lint annotation in
`src/webrtc/signaling.rs`. It suppresses dead-code and unused-import warnings
when the optional WebRTC signaling feature is disabled; it does not change
runtime behavior.

Update it only as a reviewed whole-tree import, then run the bidirectional
interoperability suite before changing the recorded revision.
