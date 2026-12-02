# Preview.2 clean builds and installed compatibility

Local qualification on December 2, 2026 used GPUIO implementation revision
`1068fe6161b3bd1cd522d71f1e40b27783469687`, tree
`029ffe72b5ede4214bb6458ec704b3f448ae1413`. The implementation combines
`dc808356e89d2f9fea5e32d09bd81849821adbf0` for clean Cargo staging and
`5bf47fd09442049855a022b2a27e9b51abaf8ae2` for portable vendored Bonsai PPX.
This evidence covers the implementation revision and the stated local runs.
Publication and final hosted qualification are recorded in the release bundle.

## Corrected behavior

Targeted Dune builds now stage the Cargo workspace inputs before running the
native build command. A clean starter or independent consumer build can run
before a broad build has materialized the rest of the example sources.

The vendored Bonsai expanders use the function and match expression builders
shared by both tested versions of `ppxlib`. The vendor test suite passed and
both changed vendor trees were reconstructed byte-for-byte from their pinned
and verified archive and patch hashes. The new expect test exercises both
projection and branch selection through the public Bonsai layer.

## Local results

Hardware and software for all runs were Apple M1 Max arm64, macOS 14.5
(`23F79`), macOS SDK and deployment target 14.4, OCaml 5.3.0, Dune 3.24.2,
and Rust 1.97.1. The two installed package environments had separate OCaml
build outputs and independent installation prefixes.

| Package | GPUIO locked environment | Ochat environment |
| --- | --- | --- |
| Core | v0.17.1 | v0.17.2 |
| Eio family | 1.3 | `1.3+ochat.1` |
| `ppx_let` | v0.17.0 | v0.17.1 |
| `ppxlib` | 0.35.0 | 0.38.0 |

- The official independent installed starter passed in the GPUIO environment.
  In the Ochat environment, a separate install of GPUIO and all eight vendored
  packages linked the exact starter code in an independent Dune project.
- Both installed starters opened from an empty working directory. Native
  Accessibility observed the initial message, two increments, reset to zero
  and Close exiting 0. Both executables were arm64 Mach-O, linked Apple system
  dependencies and had no runtime search path.
- `dune runtest test/runtime test/virtual_list test/lifecycle` passed in both
  environments. The standalone native examples passed four runtime modes,
  PNM and SVG resource modes, and the streamed document smoke.
- The Ochat consumer probe built from Ochat source `83e72b290b1e03d2597a5d9b0cf1ca71beedca9a`
  with its optional test source. It used Ochat private storage and Eio release
  reporting, registered an encoded image through the native bridge, and closed
  its window, retired the scope and asset, and shut down the app. It exited 0.

These are targeted macOS checks. See the [platform scope](../platform-release-policy.md)
for Linux engineering checks, deferred desktop qualification, and the separate
accessibility and signed distribution work. Keep OCaml packages and native
archives from one source revision and one compatible package environment.
