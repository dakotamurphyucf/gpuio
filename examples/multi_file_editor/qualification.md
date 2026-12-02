# Multi-file editor qualification

The synthetic fixtures were set using public OChat source examples at
`83e72b290b1e03d2597a5d9b0cf1ca71beedca9a`. The corpus consists of the 97
tracked `.chatmd`, `.chatml`, and `.chatmli` files under `docs-src/examples`.
The byte counts use committed files. The lexical proxy counts ASCII
identifiers, decimal runs, and complete single-line quoted strings. These
counts describe sizing for this toy highlighter. They are independent of any
OChat service, grammar, or model tokenization.

| Source | Files | Bytes, median / p90 / max | Lines, median / p90 / max | Max proxy spans |
| --- | ---: | --- | --- | ---: |
| ChatMD | 56 | 694 / 1,821 / 7,601 | 15 / 33 / 109 | 673 |
| ChatML | 31 | 2,106 / 11,869 / 17,078 | 42 / 202 / 326 | 1,782 |
| ChatML interface | 10 | 1,084 / 2,538 / 2,815 | 20 / 43 / 45 | 346 |

Documentation Lab has 7 source files totaling 26,191 bytes. Persistent Review
Team has 5 totaling 9,611. Shared Counter has 7 totaling 610. Across the
corpus, the largest rolling 40-line proxy count was 389 and the largest
single-line proxy count was 49.

## Fixture and admission limits

[smoke_test.ml](smoke_test.ml) writes three synthetic sources of 1,536, 7,600
and 12,178 bytes with 30, 109 and 326 lines. The first uses CRLF and includes
multibyte characters and a combining mark. The stress file has exactly 262,144
bytes, more than 4,096 spans across short lines, and distinguishable first
and distant highlight pages. A dense single-line fixture exceeds 4,096 spans
and stays editable with a plain layer. The [expect tests](test/source_test.ml)
check exact 4,096-span admission, 4,097-span fallback, and UTF-8/CRLF offsets.

The runner retains at most three mounted tabs. Native reservations for this
case are 24 MiB for views plus 3 MiB for document owners. One lexical layer
has at most 4,096 spans. The sample caches one validated file checkpoint per
open tab, up to 768 KiB of source bytes across all three tabs. It runs one
backing or view operation, one active highlight producer, and at most one parked
source revision wait.

The public runtime test checks retained tab undo/redo, a stale highlight,
save conflicts with a real external edit, rejection of canceled and stale
discard confirmations, and recovery with no writes to a changed, invalid
or missing backing file. It also checks permissions, guarded tab and window
close, distant page navigation and 16 detach/close/reopen cycles. Every closed
checkpoint checks stale native ownership and stable logical task counts.
The driver requires a clean process exit within 75 seconds. With
`--residency` it samples `ps` RSS at each checkpoint while the child waits
for an acknowledgement. The first four checkpoints warm up the process.
Across the last 12, peak-to-trough RSS must stay within 64 MiB and net growth
within 32 MiB. RSS reports process residency. It does not measure live
native entity count or allocation cost.

## Run the checks

```sh
./scripts/gpuio exec dune build @examples/multi_file_editor/test/runtest
./scripts/gpuio build examples/multi_file_editor/main.exe
python3 scripts/test_multi_file_editor.py --binary _build/default/examples/multi_file_editor/main.exe
python3 scripts/test_extension_consumer.py --cleanup --example multi_file_editor
```

On macOS, add `--residency` to the runtime driver or `--run` to the
independent consumer check. The consumer check stages the installed GPUIO
SDK into a temporary prefix, copies only the sample sources and Dune
configuration into a separate workspace, and builds against the installed
libraries. The scripts record the executable SHA-256.

Foundation requires the independent build and pure tests on Linux. The
existing informational X11 and Wayland display jobs additionally invoke the
public sample and the retained native and public harnesses. Check the hosted
Linux job artifacts for execution outcomes.

[Retained document contract and native harness](../../docs/design/editor-documents.md)

The sample's AppKit client can be tested with synthetic marked-text
callbacks independently of the installed keyboard source. For physical
Japanese input-source coverage, run the existing macOS IME driver on an
isolated test desktop with the required Japanese input source and AX access.
This is a manual test. The current Foundation workflow has no opt-in
physical-input step.

```sh
./scripts/gpuio build examples/multi_file_editor/main.exe
python3 scripts/test_macos_ime.py --editor retained --output scratch/ime-retained
```

## Local qualification

An earlier local sample checkpoint used OCaml 5.3.0, Dune 3.24.2, Core
v0.17.1, Eio 1.3 and Rust/Cargo 1.97.1
on macOS 14.5 (23F79), Apple Silicon. The local integration used the complete
native Cargo workspace staging for targeted Dune builds.

Both binary runs exited successfully with all 16 closed checkpoints. The
size-limit fixture reported 160 spans on the first page and 80 on the
distant page, at byte 64,000. The closed-checkpoint ranges are from the 12
post-warmup observations. Peaks include all 16 observations.

| Binary | SHA-256 | Elapsed | Peak closed RSS | Final RSS span / net growth |
| --- | --- | ---: | ---: | ---: |
| Workspace sample | `116a68c62f7f0f13921614a3b758f79821add5ae4c41c3f42404a2ddbec11436` | 5.606 s | 130,711,552 B | 1,572,864 / 1,572,864 B |
| Independent installed sample | `b387d42da78dbe955dfad53b07c6ddc29f13d2ccdbc1541e42b9d6abd8d20b42` | 5.578 s | 127,614,976 B | 1,802,240 / 1,802,240 B |

The sample's own AppKit `NSTextInputClient` received an ordinary insertion,
marked text, a replacement commit, an empty-mark cancellation, and a
same-byte unmark. The accessible sample reported composing and ready states
as expected, saved the exact result, and closed. These calls stayed in the
test process. The Japanese input source and candidate UI were outside this
local check.

The retained native harness
(`58ba9d60160dd72f2af6350cdd3342029469e955ebc1540e3dca01683f588222`)
passed marked input, Metal foreground paint and same-frame geometry. The
retained public harness
(`d320e9da9a704654163f52a1b469b58c3e35db6a7bfea8d340db0acc9da5ae10`)
passed bulk mount, source changes, highlight application and waiter shutdown.
The Foundation commands for both harnesses are in
[the workflow](../../.github/workflows/foundation.yml).

Linux build, unit and installed-consumer outcomes still need the Ubuntu
Foundation run. Linux display outcomes and physical-source macOS IME
outcomes need their corresponding test sessions.

[Integrated editor checks](../../docs/evidence/native-source-editor-qualification.md)
