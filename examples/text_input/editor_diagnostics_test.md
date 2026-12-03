# Revisioned retained diagnostics

Build the example and open the diagnostic sample from the repository root.

```sh
./scripts/gpuio build examples/text_input/main.exe
_build/default/examples/text_input/main.exe --retained-diagnostics
```

The fixed source shows overlapping severity marks and a zero-width annotation.
Command–Shift–D (Control–Shift–D on Linux) displays the point's detail without
moving the source editor's keyboard focus. Escape dismisses it. A real edit
retires the old detail. The sample uses memory-only source and fixture messages.

[The example's `run`](editor_diagnostics_test.ml) opens the Eio app and retains
the document handle in a Bonsai variable. The activation effect opens the
document, then a window-scoped task waits for its first placement. `match%sub`
switches from the opening label to the source editor. `let%arr` combines the
current document handle, view and optional detail into a reactive render.
Source, selection and undo are still native.

`batch` creates three entries with typed severities and UTF-8 byte ranges.
The task configures assistance, awaits its first request and passes the exact
ticket to `Document.Diagnostics.replace`. Native checks all endpoints before
replacing the layer. The return value identifies one detail per entry in
input order, including the overlapping entries. The example saves its final
detail handle independently of the source.

The inspect command calls `Detail.read_anchor`. Its observer then follows
`Anchor.await_change`, which keeps placement, revision and diagnostic batch
identity. The current geometry positions a passive card. Escape cancels the
window-scoped observer. A local generation prevents a deferred result from
a cancelled observer from displaying a card again. Editing invalidates the
applied diagnostic and the observer closes.

Replace the fixed entries with results from an application validator to adapt
the sample. Preserve each result's originating ticket and original-byte
ranges. Empty results can clear a layer using a current ticket. The
[editor contract](../../docs/design/editor-documents.md#revisioned-diagnostics)
documents the bounds and anchor lifetime. The real keyboard detail and
dismissal route has been exercised on macOS.
