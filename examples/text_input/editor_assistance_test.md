# Retained editor assistance

Build and run the two-document public example from the repository root.

```sh
./scripts/gpuio build examples/text_input/main.exe
_build/default/examples/text_input/main.exe --retained-assistance
```

The example opens one source editor. Before it accepts commands, it checks
request coalescing, cancels a parked reader, remounts the original placement,
and closes and reopens the document. Wait for `GPUIO_ASSISTANCE_READY` in the
terminal. Its source includes a multibyte character, CRLF line endings, and an
embedded OCaml expression. Both documents live in memory.

With the source focused, hold Command+Shift on macOS or Control+Shift on Linux.

| Key | Action |
| --- | --- |
| D | Paint error, warning and zero-width diagnostic spans. |
| J | Offer two completions for the first argument `c`. Use Down then Tab or Return to insert `café`, then Undo once to restore `c`. |
| H | Show hover information when the pointer is over `offset`. Escape dismisses it. |
| S | Show the signature. Move the caret across the argument boundary to change the active parameter on the next call. |
| G | Open the second editor and reveal the selected `convert` definition below its initial viewport. The source keeps keyboard focus. |

Move the caret during the 250 ms signature delay to see a stale reply refused
at the same source revision. With an input method composing text, native editor
commands preserve the marked text and retire the signature. Closing the window
cancels any pending provider work and joins the scope.

## Producer and native presentation

[The producer's fixed answers](assistance_answers.ml) translate ranges from the
embedded expression by adding its starting byte offset in the original source.
Each completion uses `Candidate.create_with_detail` to bind a separate description
to its exact edit. Try resizing the window to see how the candidate label and
its trailing detail share a bounded row. Use UTF-8 bytes for a GPUIO range, including bytes consumed by CRLF and preceding
non-ASCII text. The macOS accessibility driver uses UTF-16 offsets instead. It
verifies the exact bytes through the exposed text, native Undo and the selected
word returned after navigation.

[The consumer](editor_assistance_test.ml) starts one Eio task in
`App.Window.scope` and uses the native `Document.Assistance.await` reader. It
tags each shortcut with one caller generation, keeping only the latest command.
The sample dispatches one delayed response at a time. Native assistance events
carry context and no source text. The producer explicitly reads and verifies
this example's small original document when it computes a response. Production
consumers can keep a separately verified source snapshot and translate provider
ranges from it.

The resulting operations share the request's document, native incarnation,
placement, revision and input context. Diagnostics replace one batch. Completion
offers a guarded edit that the editor accepts as one Undo step. Information
renders a passive card against a current anchor. Definition navigation binds
the chosen opaque source identity to the consumer-resolved native destination
and its captured revision. Consult the
[editor contract](../../docs/design/editor-documents.md#asynchronous-assistance)
for lifetime and admission details. The consumer owns source resolution and
permissions.

## Qualification

The automatic native smoke exercises the shared scopes and the five
presentation paths, then exits on its own. The installed consumer smoke submits
plain and described completion offers through the matching epoch 9 native
library and requires both admissions.

```sh
_build/default/examples/text_input/main.exe --retained-assistance-smoke
python3 scripts/test_extension_consumer.py --cleanup --example text_input
./scripts/gpuio exec dune runtest
./scripts/gpuio exec cargo test --workspace --locked
```

The preflight reports 64 successive triggers and one latest delivered
observation, tests the single parked reader's Busy result and cancellation, and
requires stale replies to be refused after presentation, remount and reopen.
The interactive path retains one delayed operation and one current command.
Its native close receipt requires the window task to join.

On a macOS arm64 desktop with Accessibility access, the physical driver runs the
actual keyboard, pointer, IME, resize, reveal, focus and native close checks.
The pointer moves into the already displayed information panel, stays there
through a compact reflow, and then moves to an unrelated source symbol to
dismiss it. Typing from the same editor focus also dismisses the panel. The
driver writes captures and a JSON receipt. Pass a new output directory.

```sh
python3 scripts/test_editor_assistance_macos.py \
  --binary _build/default/examples/text_input/main.exe \
  --output scratch/editor-assistance-physical
```

The Foundation checks build the independent consumer on macOS and Linux and
run its self-closing native smoke on macOS with Rust library backtraces
enabled. This checks that a dropped focus subscriber cannot strand the
native loop during detach, remount, or close. The Linux build is a compile/link
receipt even on a runner without graphics. The physical keyboard and Japanese
IME receipt is macOS-specific.
