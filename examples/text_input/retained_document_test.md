# Retaining source drafts across editor views

Build the text input example from the repository root and pass
`--retained-document-self-test` to its executable. The check starts with an
inactive window, a temporary second window, two in-memory sources and a simulated
backing version. It then restores a larger batch across three additional
inactive windows. It prints
`GPUIO_RETAINED_EDITOR_PUBLIC_OK` after the assertions and orderly shutdown.
[Build instructions](README.md)

The window's `component` starts with an empty Bonsai state cell. Its activation
effect opens the two native documents with distinct `Editor_document.Id` values
and checked UTF-8 contents. The effect stores the returned owners in the cell.
`match%sub` activates the loaded graph when those owners arrive, and
`let%arr` consumes the current reactive inputs to build the view. Each
`Editor_document.View.create` pairs a document owner with a source editor
configuration and its window. The two `View.tab_panel` descriptions keep the
editors mounted when their active flags flip.

The check starts with a captured document snapshot. It calls
`Gpuio_eio.Editor_document.navigate` to reveal a reversed selection, then passes
three original byte ranges to `Gpuio.Editor_document.Edit_batch.create` out of
order. `Gpuio_eio.Editor_document.apply_edits` validates the complete batch and
the supplied post-edit selection. The fixture checks that a range splitting a Greek
character and a selection splitting CRLF both fail without changing the
draft. The valid batch inserts an emoji and CRLF, preserves the requested
selection, and advances one revision. A single native undo and redo restore
the corresponding bytes and directed selections. Resubmitting an earlier
snapshot reports `Stale_revision`. The fixture changes the source editor
configuration and its panel style independently to check that either source of
disabled policy rejects edits and navigation while leaving the draft intact.
A read-only configuration still permits navigation.

The check captures a save while the first document is clean. It changes one
occurrence using the editor's existing search/replace command. It then tries
to mount the dirty document in a separate panel, to reuse the same view twice,
and to place the document in another window. The window's typed mount-error
callback reports each rejection. The original document keeps its exact draft
and placement while the example removes the rejected views. The fixture then
activates the other panel and reads both documents to check independent drafts. The hidden
editor declines a new search and a reveal request. It accepts a guarded
selection and edit while hidden, then undoes that edit before switching back. Returning to the first tab and undoing the
replacement restores the persisted bytes. Acknowledging the earlier save then
reports `Saved_earlier` and keeps the later source revision dirty even though
its bytes match. A separate simulated conflict leaves the draft and checkpoint
intact. The fixture uses the current Bonsai view with `Bonsai.Cont.peek` before
issuing commands and passes each command its captured attachment.

The fixture redoes the edit, sets a direction-sensitive UTF-8 byte selection
and omits the first panel. The native session retains the committed draft and
selection. It remounts the panel with the same key, checks the new attachment
and empty undo history. The previous attachment rejects a guarded edit before
the fixture reloads using a current source/checkpoint guard.
After one more edit, it uses a `Busy` response to prove a change waiter is
parked. The fixture omits the panel and mounts the same document in the
temporary window. The waiter stays pending through the move and advances to
the exact revision of the first destination edit. A second waiter starts at
that revision. `App.Window.request_close` runs the close decision and detaches
the draft. The fixture closes the document with `Recover` to obtain the final
dirty bytes, then observes `Closed` from the second waiter. The transfer case
has an eight-second timeout and prints `GPUIO_EDITOR_CHANGES_TRANSFER_OK` on
success. Reopening the ID creates a fresh incarnation.
An attempt to mount the retired owner reports `Stale_document` before the
fixture confirms the fresh incarnation is still readable.
An application can use the same API with its own backing store and conflict
handling. [Test source](retained_document_test.ml)

## Waiting for source changes

The self-test also runs a reader in an Eio task using the application's scope.
`Changes.resnapshot` captures authoritative native bytes and `Changes.cursor`
marks the revision they cover. `Changes.await` parks the reader without blocking
the runtime. A second waiter returns `Busy`. The test cancels the first, starts a
replacement with the same cursor, and confirms it receives the next native edit.

The test checks replay in revision order, then advances the source past the
retention window. It expects `Resnapshot_required`, recovers the source bytes
and latest revision, and resumes from that cursor. It also closes a detached
document with a pending waiter and checks that the waiter receives `Closed`.
For real analysis, share one reader across features. Read once when ready to
process the latest bytes and discard analysis results from older revisions.

## Restoring many placements

`exercise_bulk_mounts` opens 18 documents at the source size limit and mounts
six retained panels in each of three windows. The combined source exceeds the
4 MiB input mailbox. Mounting carries placement through the acknowledged tree.
It takes a `Changes.resnapshot` to read the source. The fixture uses those real
attachments for selection and search in each window.

The first panel is removed and its document closed. The fixture reopens the
same document ID and mounts the new incarnation at the same Bonsai controller
key. Earlier commands report `Stale_editor`. A command for the live replacement
reports `Closed` when run after its window closes. During app shutdown, a parked
window-scoped waiter receives Eio cancellation. A wait protected from
cancellation receives the typed `Closed` response. Both were admitted and
parked before shutdown.

## Asynchronous assistance

`exercise_assistance` enables assistance on the real first retained editor and
reads an observation in the app's Eio scope. It cancels the initial request,
parks a reader, confirms a second reader receives `Busy` and cancels the parked
fiber. A new reader receives the next explicit observation at the same source
revision. The old reply returns `Stale_request`, while the replacement is
admitted once. Disabling the feature stops delivery and the complete document
snapshot stays identical. The fixture prints `GPUIO_EDITOR_ASSISTANCE_OK`.

## Visible caret and range anchors

`exercise_anchors` explicitly focuses the first retained editor and reads its
native caret and source range without fetching another source snapshot. The
caret has zero width. A parked Eio reader observes a moved caret at the same
source revision and a competing reader receives `Busy`. The fixture restores the
original directed selection and prints `GPUIO_EDITOR_ANCHORS_OK`.
