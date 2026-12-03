# Retained hover and signature help

Build the public Eio/Bonsai example and run it in a desktop session.

```sh
./scripts/gpuio build examples/text_input/main.exe
_build/default/examples/text_input/main.exe --retained-information
```

Focus the source editor and point at `temperature` in the first line. Press
Command–Shift–H (Control–Shift–H on Linux) to start a hover request. Move to
`offset` or outside the source during the delay to see how the exact pointer
observation changes. To see signature help, place the caret on an argument and
press Command–Shift–S (Control–Shift–S on Linux). The card highlights the active
parameter and its accessible name identifies it. Escape dismisses the card.
The editor keeps focus, selection and its original source while a card is open.

[The sample](editor_information_test.ml) uses the same retained document setup
as [completion](editor_completion_test.md). `B.Edge.lifecycle` opens the source
and starts a scoped Eio worker. When a document handle arrives, `match%sub`
mounts the corresponding retained input. `Document.Assistance.await` gives the
worker a new request together with its trigger and directed selection after the
sample configures the mounted editor. The native pointer command contributes an
original UTF-8 byte position to that observation. The worker consults fixed
in-memory information, so the example needs no files, network or credentials.

The hover reply uses `Editor_information.Hover.create` and anchors its card to
the original argument range. The signature reply builds ordered byte spans
within the signature label, selects the active argument from the observed
caret, and anchors its card to that caret. Both use
`Document.Information.present ~if_current:request`. The simulated delay makes
it easy to change the actual pointer or caret before a reply. Native validates
the original request and geometry again at delivery and keeps the card passive.
The [editor contract](../../docs/design/editor-documents.md#passive-hover-and-signature-help)
describes the public bounds, pointer episode and exact dismissal handle.
