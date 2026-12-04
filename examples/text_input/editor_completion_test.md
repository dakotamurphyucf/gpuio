# Retained source completion

Build and run the public Eio/Bonsai sample from the repository root.

```sh
./scripts/gpuio build examples/text_input/main.exe
_build/default/examples/text_input/main.exe --retained-completion
```

Use an active desktop session. In the first line, place the caret after `c`
and press Command–Shift–J (Control–Shift–J on Linux). After the fixture delay,
Down selects `café` and Return replaces `c` with that identifier. One Undo restores
the original bytes and caret. Try requesting again and moving the caret before
the results arrive. Escape dismisses a currently displayed list. The sample is
interactive and supplies both candidates from memory. It needs no language
server, network, credentials or data files.

For the opt-in placement, pass `--retained-completion-strip`. Set the same caret,
then scroll its line offscreen without clicking another control. Request
completion again. The list opens at the upper trailing edge of the editor if
the visible viewport can fit a full row. The source stays scrolled while the
offer is open. Accept a suggestion and undo to restore the prior text and caret.

## Document and graph ownership

[The example's `run`](editor_completion_test.ml) opens one application window
and builds its component graph. `B.Edge.lifecycle` runs the opening effect after
activation, and a Bonsai variable holds the resulting document handle.
`match%sub` switches the graph from an opening label to a retained source view
once the handle arrives. `Document.View.create` mounts the existing native
document, and `let%arr` combines the document and mounted view into a reactive
render. Native owns the live text, focus, composition, selection and undo
throughout. The Bonsai variable carries only the handle.

The opening effect starts `serve` inside the window's Eio scope. It waits for
mount, configures assistance, and then waits for exact request observations.
Closing the window cancels the task and withdraws its parked wait. Only the
initial mount check resnapshots source. Later observations yield metadata such
as the exact request, revision, caret and whether input is marked.

## One completion request

The scoped keyboard command calls `Document.Assistance.trigger`. The producer
observes that explicit trigger, pauses on the application's monotonic clock
to model a delayed language reply, and returns `batch` through
`Document.Completion.present`. The opt-in mode uses
`Document.Completion.present_with_placement` with `Caret_or_editor_strip`.
The fixture constructs each member with
`Editor_document.Edit.create` and `Editor_completion.Candidate.create`. The edit
range is in original UTF-8 bytes. The selection is measured in the resulting
bytes. Both the prefix and one candidate include multibyte characters, so OCaml
byte lengths are used rather than displayed character counts.

GPUIO consumes only the exact current request for an eligible, painted editor.
Ordinary placement requires a painted caret. If the context changed during the delay, the sample logs the
refusal. Native owns the popup and its keyboard/accessible selection. Plain Tab
and Return apply the current eligible row through the retained atomic edit path. Neither
showing nor dismissing results changes the source, selection or undo history.

A real provider can replace the fixed `batch` with a bounded result derived
from the observed document. Keep the original request when delivering it, and
use original byte ranges and resulting directed selections. Never remap a
delayed edit onto newer source. The public limits, dismissal handle and
behavior are in the [editor contract](../../docs/design/editor-documents.md#guarded-completion).
The native key, pointer and marked-input replay has been exercised on macOS.
