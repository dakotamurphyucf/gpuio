# Native source editor qualification

The current source editor pairs the native GPUI editor with OCaml/Bonsai/Eio.
An application can keep an editable document across tab switches, watch
revision intervals, save through its own backing store, and supply foreground
spans for an exact retained source revision. The integrated bridge requires
epoch 7, with an appended focused-input kind for source editors.

## Reproduce the integrated checks

Run these commands from a checkout containing the retained editor, with the
repository's [pinned development toolchain](../development.md). The native
archive is built through Dune's complete Cargo workspace staging. The
[preview build evidence](preview-2-compatibility.md) documents that build
change and the portable Bonsai PPX. The
[Foundation workflow](../../.github/workflows/foundation.yml) specifies
the required Linux build, unit tests, and independent consumer.

```sh
./scripts/gpuio bootstrap
./scripts/gpuio check-fmt
./scripts/gpuio exec dune runtest --force -j 3
./scripts/gpuio exec cargo test --locked -p gpuio-protocol -j 3
./scripts/gpuio exec cargo test --locked -p gpuio-native --lib editor_document
./scripts/gpuio build examples/text_input/main.exe examples/multi_file_editor/main.exe
python3 scripts/test_extension_consumer.py --cleanup --example multi_file_editor
```

On Apple Silicon macOS, add the native display and installed runtime checks.

```sh
_build/default/examples/text_input/main.exe --retained-document-self-test
./scripts/gpuio exec cargo test --locked -p gpuio-native --features native-image-tests --test native_editor -- --retained-background
python3 scripts/test_multi_file_editor.py --residency --binary _build/default/examples/multi_file_editor/main.exe
python3 scripts/test_extension_consumer.py --cleanup --example multi_file_editor --run
```

The retained public test checks guarded editing, native history, revision
notifications, cross-window waiter transfer and close, bulk attach, highlighting
and active-wait shutdown. The
retained native mode checks composition callbacks, Metal foreground paint and
accessibility geometry. The [multi-file walkthrough](../../examples/multi_file_editor/README.md)
and its [qualification](../../examples/multi_file_editor/qualification.md) describe the
backed file fixture, revision fences, and resource limits. Physical IME
candidate-panel behavior and screen-reader use need separate platform checks.

## Integrated Apple Silicon results

Local runs used macOS 14.5 (23F79) arm64, OCaml 5.3.0, Dune 3.24.2 and
Rust 1.97.1. The pinned format command, full OCaml test alias, 475 Rust
protocol crate tests, and four native document store tests passed. The source
editor's focused-input kind encoded as 7 in Rust and decoded as
`Source_editor` in OCaml. The paired OCaml fixture rejected 8 and truncated
packets.

Both native and public retained checks passed, including Metal foreground
paint, selection and caret geometry, bulk placement and active-wait shutdown.
The public test also kept a waiter parked during detach and placement in a
second window. The first destination edit delivered its exact revision.
Closing the detached document completed a new parked waiter with `Closed`.
The sample recovered from a real external overwrite without changing the
backing file. It rejected a canceled token and a confirmation for an earlier
revision, and it recovered a clean draft from its cached checkpoint after
the current file became invalid and then disappeared. An AppKit test used
synthetic callbacks on the sample's own text client. It observed ordinary
insertion, preedit, replacement commit, cancellation, and same-byte unmark.
After the test opened the discard prompt and started a new composition, the
accessible confirmation was rejected, the marked text stayed visible, and
the external file stayed intact. A fresh confirmation loaded the external
file and the tab and window closed.
The workspace sample and independently installed sample each completed 16
close/reopen cycles. Their post-warmup RSS spans were 3,522,560 and
753,664 bytes respectively against the 64 MiB budget.

The standalone switch used Core v0.17.1, Eio 1.3, `ppx_let` v0.17.0 and
`ppxlib` 0.35.0. The alternate OChat switch used Core v0.17.2,
Eio `1.3+ochat.1`, `ppx_let` v0.17.1 and `ppxlib` 0.38.0. Both used
`ppx_jane` v0.17.0. In the alternate switch the runtime, protocol, document
and sample unit aliases passed. Its separately installed sample passed
the same disk recovery and close/reopen checks with a 1,998,848-byte
post-warmup RSS span. The public transfer test passed in both switches.

| Locally executed arm64 artifact | SHA-256 |
| --- | --- |
| Retained native harness | `7b76de1fe05e19fcf463ba8e3edc1b1cdb1e619c4be070e4fe4fbfcc6dde8660` |
| Retained public example | `0dfd51efb67e18be7e1e048e4bfa5028bc3c0b42d46686ba229470eab1564e96` |
| Multi-file workspace sample | `3113ad6a7660544d14b9c29fcfdc1bd095df761b0b84b0e1fc8fd2986bb861c4` |
| Multi-file installed sample | `9d2c34ac39093ecdbd728c9aa502f23a2e6073d25202d17937cec479840c58a2` |
| Alternate-switch retained public example | `e371bb6d3a90f190f1b2417c7b1adb03651d95af5b39ecf68bc49069e32efdae` |
| Alternate-switch installed multi-file sample | `efa192cfd7ead65c98e82a90457fbf161d7ba84d56178e1c003d4dace1faa78d` |

## Earlier Apple Silicon observations

The first local source-input checkpoint ran on macOS 14.5 (23F79) arm64 using
Rust 1.97.1, OCaml 5.3.0 and Dune 3.24.2. It used the initial public source
input with the clean Cargo workspace staging. The binaries and results below
record that historical run independently of the integrated tests.

`Gpuio.Text_input.Mode.Source_code` mounts the native GPUI Base editor through
the existing Bonsai/Eio text-input controller. A native window dispatch test
exercises the distinct source editor kind, indentation, Enter versus submit,
the two focus-traversal chords, UTF-8 text, cut/copy/paste, undo/redo, and
opt-in search. It drives marked and committed input through the real AppKit
text client. The test observed that Tab preserved composition and that the
committed text formed one undo transaction.

That earlier checkpoint exercised bridge epoch 4. OCaml and Rust verify the
independent node payload fixture and the appended focused-input tag. Both
session boundaries reject earlier and future epochs. The positive capability
mask and the existing kind tags are preserved.

### Earlier commands and results

Commands ran from the isolated checkout using the pinned opam switch. Cargo
and Dune had private build output and used macOS deployment target 14.4 for
the native binaries.

| Command | Result |
| --- | --- |
| `dune runtest --root "$PWD" -j 3 test/view_api test/bridge_codec test/canvas test/link test/text_content test/notification` | Passed |
| `cargo test -j 3 --locked -p gpuio-protocol` | 469 tests passed |
| `cargo test -j 3 --locked -p gpuio-native --features native-tests --test session` | 6 tests passed |
| `cargo test -j 3 --locked -p gpuio-native --features native-tests --test native_editor` | Actual macOS native window checks passed with `GPUIO_SOURCE_EDITOR_NATIVE_OK` and `GPUIO_EDITOR_MACOS_TEXT_CLIENT_OK` |
| `dune build --root "$PWD" -j 3 examples/text_input/main.exe` followed by `_build/default/examples/text_input/main.exe --self-test` | `GPUIO_EDITOR_PUBLIC_OK` across single-line, multiline and source editor modes |
| `python3 scripts/vendor_gpui_base.py --output <new-directory>` with a recursive byte comparison | Exact reproduction of the committed GPUI Base snapshot |

| Executed arm64 binary | SHA-256 |
| --- | --- |
| `target/debug/deps/native_editor-218397c25ecbec81` | `37c2a612ffaed8a5c65b8448c6e6deae350be788c0517f976403aec455615519` |
| `_build/default/examples/text_input/main.exe` | `60b5446ccb6c7d4629850508790f510b3a3221afb0187504958585f5230408e8` |

Those initial observations covered the standalone source input. The retained
checks above exercise the later document API and its source highlight layers.
