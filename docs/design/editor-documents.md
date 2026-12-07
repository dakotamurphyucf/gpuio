# Retained source editor documents

The native application session owns open source documents. Each document has a
caller-provided logical ID and a native incarnation. Its editor placement uses
the exact window and node generations. The application supplies the source
bytes and backing version, performs persistence, and chooses how to resolve a
conflict. Save and reload guards cover the source revision and the persisted
checkpoint of the captured document incarnation.

A retained tab keeps one native editor instance with its draft and undo
history. Use `Gpuio_eio.Editor_document.View.create` with a source editor
configuration inside `View.tab_panel`. Moving between active and inactive
tabs keeps their placements. A document can own one mounted source editor
across the application, including a hidden tab. Register
`App.Window.on_editor_document_mount_error` to receive the offending handle
and `Already_mounted` or `Stale_document`. The last accepted native tree and
its lifecycles remain current. The runtime reports an unchanged invalid
placement once. Fix the desired view and, for a transfer between windows,
await detachment before mounting the new placement.

Removing the view or closing its window transfers the committed draft,
selection and last painted scroll position to the session. An incomplete
composition is cancelled during the transfer, restoring the pre-mark bytes
and selection and advancing the source revision. Once the platform commits
marked text, the draft keeps the committed bytes and subsequent edits, even
when the platform omits a separate unmark callback. The application can read
or save a detached document, mount it again, or close it. A remount restores
the draft and selection and clamps both scroll axes to the new layout. A new
document or a reload while detached starts with the default viewport. A
remount uses a new view lease and starts a fresh undo history, including
when the caller reuses the same view key. Effects that require an attachment
use the corresponding document snapshot to bind the action to that exact
native view.

The retained source editor uses its resolved solid, opaque background and
foreground for the line-number gutter. The current line number uses the full
foreground and other line numbers use a softer tint. Unspecified colors keep
the native theme defaults. Restyling the same view preserves the attachment,
source revision, selection, and undo history.

## Atomic edits and navigation

Capture an attached snapshot with `Gpuio_eio.Editor_document.read`. Build edit
values with `Gpuio.Editor_document.Edit.create`, which takes a half-open UTF-8
byte range and a replacement. `Gpuio.Editor_document.Edit_batch.create` sorts
ranges into source order and accepts up to 128 disjoint ranges with distinct
starts. Adjacent ranges are allowed. An empty range inserts at its offset. All
endpoints refer to the one original source revision. Byte offsets may fall
between Unicode code points within a grapheme. Exact UTF-8 bytes and line endings are preserved.

The `Gpuio_eio.Editor_document.apply_edits` effect takes the batch, snapshot and
a directed post-edit selection. Native validation checks every range, the
output size and the selection before touching the editor. A selection endpoint
must be a UTF-8 byte boundary outside a CRLF pair. A changed source advances the
revision once, and one undo restores the entire source and prior selection.
Redo restores the edited selection. If the whole history group cannot replay
within the remaining revision range, the view command returns `Limit_exceeded`
and preserves source, selection and both history stacks. A bytes-identical edit
changes only the selection, including at the maximum revision. A valid batch that changes bytes
at the maximum revision returns `Revision_exhausted` before mutation. The total
replacement bytes and final source each have the same 262,144-byte limit.

The `Gpuio_eio.Editor_document.navigate` effect sets a validated selection
without advancing the source revision, even at the maximum revision. `Reveal`
also brings the head into the native viewport on layout and leaves focus alone.
An enabled hidden view still supports edits and `Select`. Its `Reveal`
returns `View_hidden`. An editor disabled by its own configuration or an
ancestor returns `Not_editable` for editing and either navigation action.
Read-only views allow navigation and reject editing with `Not_editable`.

Both commands bind the exact document incarnation, source revision and
placement. Save acknowledgements do not invalidate an unchanged source
revision. Removed or remounted views return `Stale_view`. A closed or replaced
document incarnation returns `Stale_document` and a closed session returns
`Closed`. A newer source returns `Stale_revision`. An active mark returns
`Composing`, preserving its bytes and history. Errors leave the draft intact.

## Asynchronous source revision notifications

A consumer can capture a source snapshot with
`Gpuio_eio.Editor_document.Changes.resnapshot` and obtain its exact cursor with
`Changes.cursor snapshot`. A cursor belongs to the application's document
incarnation and covers its source bytes through that revision. Save
acknowledgements, focus, selection and placement can change without advancing
the source revision. Marked-text edits advance the revision and a commit or
cancellation advances it again, even if a commit keeps the marked bytes.
Inspect the snapshot's composition status before starting work that needs
committed bytes. A client that sees a composing snapshot can wait from its
cursor for the commit or another change.

In an Eio fiber on the UI domain, call `Changes.await document ~after`. When it
returns `Advanced through`, the interval contains native progress after
`after` through `through`, possibly coalescing several native revisions.
Notifications carry only the new cursor and expose no historical text or byte
deltas. A reader can update a single local latest-revision value to invalidate
outdated work, fan out to independent features, and call `resnapshot` once
when it is ready to analyze current source. Start again at the snapshot's
cursor. An edit arriving during analysis is still observable after that cursor.
Guard any application of results with the captured snapshot.

The journal holds the last 32 observation intervals per open document, with
at most 8 KiB of retained revision endpoints across all 32 open documents.
`Resnapshot_required` signals that the requested cursor fell behind the
retained boundary. Obtain a fresh snapshot and use its cursor for the next
wait. One parked waiter per document reserves a normal bridge response.
A second concurrent waiter receives `Busy`. Eio cancellation withdraws
the exact correlation before a replacement request issued after the canceled
call unwinds. Closing the document or session resolves a pending wait with
`Closed` when its fiber is still active. Canceling the fiber's scope follows
normal Eio cancellation. Detach and remount keep the journal and pending wait. Reopening a
logical ID creates a fresh journal and invalidates its former cursors.
At the maximum revision, the journal does no further arithmetic and the
current cursor can wait for cancellation or close.

## Revision-bound foreground spans

Capture an attached, unmarked snapshot with `Editor_document.Changes.resnapshot`
before starting lexical or semantic analysis. For each result, construct a
`Gpuio.Editor_document.Highlight.Span.t` with an opaque
`Gpuio.Color_value.Rgba.t` and a nonempty half-open byte range. Map any
embedded-language offsets to the whole source before constructing spans.
Endpoints can fall between scalars inside a grapheme, and both endpoints
must be UTF-8 boundaries outside a CRLF pair. Native shaping determines how
a glyph cluster is painted.

`Highlight.Spans.create` sorts up to 4,096 disjoint spans within one layer.
If the lexical layer is already available when opening the source, pass it as
`~initial_lexical` to `Gpuio_eio.Editor_document.open_document`. Native validates
it against the supplied text before admitting the document. Its first editor
attachment applies the layer before painting. A reload before attachment
discards the initial layer.

Pass the complete layer to `Gpuio_eio.Editor_document.set_highlights` using
the same snapshot as `~if_current`. Submit `Highlight.Spans.empty` to clear
that layer. Semantic foreground wins where it overlaps lexical foreground.
Uncovered bytes keep existing native syntax colors. Both layers work with
or without a native highlighter, and existing font properties, backgrounds
and underlines remain available. The command acknowledges acceptance and
schedules a redraw. It emits no source revision notification.

Stale snapshots and invalid ranges leave either layer intact. Replacing one
layer preserves the other. A source revision advance, including IME input,
undo, redo, or same-text reload, retires both layers. Active composition
rejects new spans. Selection, save acknowledgement, and hiding a retained
attachment preserve spans. A remounted editor has a new lease and starts
with the retained lexical layer of its exact committed revision. Semantic
spans and any lexical layer invalidated by composition are dropped. Resnapshot
before applying results to the new attachment. A hidden retained, read-only,
or disabled editor can accept presentation updates.

At full capacity each layer holds 48 KiB of native span data. The semantic
layer uses the mounted editor budget. The lexical layer transfers with the
exact committed draft and uses the retained-document reservation when detached.
The layer-update request and revision notifications carry no source text.

## Save and reload

Save preparation captures unmarked source bytes and their backing version.
Successful acknowledgement of that exact revision establishes the clean
checkpoint. Subsequent undo and redo compare exact bytes to the persisted
source. A late successful acknowledgement returns `Saved_earlier` and leaves
the current revision dirty. The next unmarked source revision can compare
against the newly persisted bytes. A write conflict or failure consumes the
matched capture and reports its own outcome. The draft and prior checkpoint
remain available for the application's next decision. Open with an unbacked
document for a new file. Save preparation returns the backing version along
with the exact bytes. Compare that version during the application's write and
acknowledge the capture with the outcome of that write.

Reload requires a current source/checkpoint guard and an explicit dirty
policy. It rejects active composition and an outstanding save. Successful
reload installs the supplied backing version, resets selection and history
and advances both counters. Closing a document follows view detachment. An
exact close can require clean state, discard, or deliver a recovery snapshot
before releasing the document. Close also rejects an outstanding save so the
application can acknowledge the write and make a fresh close decision.

## Bounds

The paired value encodings keep the existing source limit of 262,144 UTF-8
bytes without NUL. A logical ID and a backing version each allow 1–256 UTF-8
bytes without NUL. Rust fixtures exercise their maximum lengths, full-width
counters, attached window/node generations and source selections.

| Encoded value | Maximum bytes |
| --- | ---: |
| Open request | 262,669 |
| Open request with lexical spans | 324,112 |
| Reload request | 262,696 |
| Attached snapshot response | 262,755 |
| Save preparation response | 262,705 |

The 1,048,576-byte bridge envelope accommodates each value with room for
correlation and batch metadata. Each request or response carries at most one
full source. Existing live-editor limits include 2 MiB of history, an 8 MiB
reservation per mounted editor, and a 256 MiB session ceiling. Windows use a
64 MiB retained-tree budget by default. When the window keeps several editor
tabs, a console and an editing sheet mounted at once, use the 80 MiB
`Editor_workspace` profile.

```ocaml
Gpuio_eio.App.open_window
  app
  ~title:"Editor"
  ~width:1280.
  ~height:800.
  ~retained_tree_profile:Editor_workspace
  component
```

For configured opening, pass the same option to `Gpuio.Window.Config.create`.
On reopen, supply the profile again for the new window. The profile limits the
retained tree and checks intermediate operations during a transaction. A
transaction that exceeds either the window or shared limit leaves its prior
revision and contents in place.

The retained registry reserves a further 1 MiB plus 48 KiB per open document
within the shared session budget, up to 32 open documents. This covers the
detached draft and lexical layer, persisted checkpoint, pending capture and
transfer scratch.

The native document registry and public view API are exercised by the source
editor example's `--retained-document-self-test`. The native harness's
`--retained-background` mode drives the marked-text callback on a hidden
window and checks marked-text rejection, committed draft restoration and window-close
transfer. It also paints the hidden editor to verify two-axis reveal and checks
undo and redo at the source-size limit.

On macOS, run that native harness with `--features native-image-tests` to
exercise live foreground layering through Metal readback. The fixture uses
both the stock editor without a grammar and an injected baseline syntax
highlighter. It also checks IME cancellation and unmark through the native
text-input callbacks. The scrolled fixture verifies clipped highlights and
checks the visible selection and caret bounds against the same frame's
accessibility cells and the AppKit range frame.

[Native text input example](../../examples/text_input/README.md)

[Native source editor qualification](../evidence/native-source-editor-qualification.md)

## Asynchronous assistance

The [combined public example](../../examples/text_input/editor_assistance_test.md)
uses one scoped producer for diagnostics, completion, hover, signature help and
navigation across two retained documents. It includes a self-closing smoke and
a physical keyboard and input-method driver for macOS.

Enable `Gpuio_eio.Editor_document.Assistance` on an attached retained source
editor. An Eio fiber in the consumer scope reads semantic observations through
`await`. Configure emits an initial observation and `trigger` requests an
explicit observation. Native source, selection, focus, availability and
composition changes produce subsequent observations. The editor observes
placement and input state without serializing the source. Use
`Editor_document.read` if a producer needs bytes, and compare its document
incarnation and source revision with the observation before using them.
Native result admission also checks the retained placement and input context.

Each retained placement holds one newest request, one unread copy of its
metadata and one parked reader. A burst coalesces to the newest observation,
which supersedes the earlier request even at the same source revision. The
reader receives an opaque observation with the document incarnation, placement
generation, request identity, optional caller generation, original UTF-8 byte
selection/caret, focus, availability and composition. A second parked reader
returns `Busy`. Eio cancellation withdraws that exact wait. A detached
placement returns `Stale_view` to its reader, a closed application returns
`Closed`, and a remount starts with assistance disabled. Reapply configuration
when the caller's source mapping changes.

`cancel` and `resolve` take the exact observation. Native rechecks the current
placement and current input context, then consumes only the matching request.
A late, repeated or superseded operation returns `Stale_request` and leaves any
replacement available. Composing or unavailable placements cannot admit a result.
A reply can contain at most 64 KiB of UTF-8 without NUL and 128 half-open ranges.
Endpoints use original source bytes and must be within the source and at
Unicode scalar and CRLF boundaries. An invalid range leaves the current
request available for correction. `Limit_exceeded` covers exhausted native
identity or bridge capacity, and constructors reject over-limit payloads
before transport. A successful resolve acknowledges admission. It performs
no edit, displays no result and grants no future mutation authority.

## Visible caret and range anchors

Use `Gpuio_eio.Editor_document.Anchor.Scope` to capture the mounted placement
and source revision from an existing document snapshot or an assistance
observation. The latter needs no source read. `Anchor.read` returns a
`Gpuio.Editor_anchor` value. The caret target follows the active selection's
directed head and returns zero width with the native line height. A range uses
half-open original UTF-8 byte offsets and the geometry of its laid-out glyphs
and endpoint carets. A range that splits a Unicode scalar or a CRLF pair
returns `Invalid_range`.

Visible coordinates use logical pixels relative to the window content. An
anchor requires a completed paint, an active focused editor and a range wholly
inside the editor's content clip. A hidden, disabled, unfocused or composing
editor, a pending layout or a clipped range yields a typed unavailable
observation. The existing ordinary range geometry query can also describe
unclipped overscan. A changed revision or retired attachment ends the anchor's
scope.

Pass the returned observation to `Anchor.await_change` to react to native
selection, viewport and paint changes, including scrolling and resizing at the
same source revision. The bridge parks one waiter per placement, coalesces
changes to the latest sample and withdraws the exact waiter on Eio
cancellation. An unchanged paint requests no extra frame and sends no new
result. The anchor API leaves source, undo history, selection and focus intact.

## Revisioned diagnostics

Build each diagnostic with `Gpuio.Editor_diagnostic.Entry.create`. A severity,
a half-open original-byte source range, and a nonempty UTF-8 message form one
entry. `Batch.create` keeps caller order and bounds the layer to 256 entries,
1,024 bytes per message, and 32 KiB across all messages.

Apply the batch through `Gpuio_eio.Editor_document.Diagnostics.replace` with the
exact current assistance observation. Native validates every range against the
same source revision before consuming the request. Invalid batches leave the old
layer and the pending request intact. An empty batch clears the current layer.
Publishing does not read or edit source, move focus or selection, or change undo.

Higher severity wins where decorations overlap. A zero-width range paints a
point marker without inserting a character. Both forms preserve lexical and
semantic foregrounds. Diagnostics clear on source revision changes or when the
caller disables or replaces its assistance generation. Existing entries remain
distinct even when their painted spans coincide.

Each returned `Detail.t` identifies one exact batch entry in caller order.
`Detail.read_anchor` locates the result as visible window-content geometry.
`Anchor.await_change` follows the same entry until it becomes unavailable or
its revision, view, or batch is retired. A caller can scope its passive
presentation and cancel that observer on explicit dismissal. Geometry and
displayed messages should be removed as soon as their observation retires.

The native text input example's `--retained-diagnostics` window shows all three
decoration forms. Command–Shift–D (Control–Shift–D on Linux) shows the point
detail while the editor keeps focus. Escape dismisses it. Editing the source
retires the previous diagnostic detail.

## Guarded completion

A completion candidate carries a nonempty single-line label, one
`Editor_document.Edit.t` in the observed source's UTF-8 byte coordinates, and a
directed selection in the resulting source. Build the candidate and its batch
with `Gpuio.Editor_completion`. Use `Candidate.create_with_detail` to attach a
single-line UTF-8 description, up to 128 bytes. The completion row presents the
label and describes the optional detail to assistive technologies. A batch
preserves order and accepts up to 32 candidates, 256 bytes per label, 16 KiB per
replacement, and 64 KiB of combined label, detail and replacement bytes.
`Candidate.create` retains its original signature and plain offers retain their
original payload. Described offers use operation 12, introduced in [bridge epoch 9](bridge-v1.md#exact-version-boundary).
Install the matching
OCaml and native libraries together.

`Gpuio_eio.Editor_document.Completion.present` uses the exact current assistance
request and a caret from a completed native paint. The retained view must be
focused, visible and editable, with no marked input. The list fits inside the
editor's visible text viewport and needs room for at least one full, usable
candidate row. Native checks candidate ranges against the original source
without copying the document. Showing a list leaves editor focus, selection,
text and undo intact.

Call `Completion.present_with_placement` with `Caret_or_editor_strip` to use
the same list at the upper trailing edge of the editor's visible text viewport
when the caret has scrolled out of view. The viewport must still come from a
current paint and fit a full candidate row. Presenting the list does not scroll
the source or move the caret.

For an application-styled list, create a `Completion.Appearance` from a
`Choice.Appearance` and use `Completion.present_with_appearance`. The heading
names the list to assistive technologies. Option highlight uses the choice's
`Focused` appearance. An optional registered SVG decorates the heading
without adding a focus stop. The editor keeps the full row description
available to assistive technologies when the visual detail needs ellipsis.
The bounded inset and maximum height participate in the same complete-row
fit check on both placement paths. Existing completion entry points keep
their appearance.

Up and Down move the list highlight. Plain Tab and Return accept its current
eligible row. Escape dismisses. A pointer can accept a row while focus stays in
the editor. Modified Tab follows the native editor routing.
`Completion.Offer.dismiss` dismisses only its exact offer. Native retires the
list when its attachment, revision, selection, eligibility or request changes,
when its anchor is no longer available, or when resize or scrolling leaves
insufficient room for a full row. Normal editor keys and input-method handling
resume as soon as the offer retires.

Acceptance rechecks the native context and applies one edit through the
retained document's guarded edit path. The requested selection is validated
against the edited bytes. Invalid edits preserve text, selection and undo.
One undo restores the pre-completion text and selection after a successful
source change. Candidate generation and file access belong to the caller.

Run the text input example with `--retained-completion`. Place the caret after
the first line's `c` and press Command–Shift–J (Control–Shift–J on Linux) to try
the delayed candidates. In `--retained-completion-strip` mode, scroll the same
caret out of view while keeping editor focus, then use the same shortcut.

## Passive hover and signature help

`Gpuio.Editor_information.Hover.create` accepts up to 4,096 bytes of plain
UTF-8 text. `Hover.create_styled` accepts up to 8,192 UTF-8 bytes and 256
ordered UTF-8 foreground runs from `Gpuio.Text_content` resolved against the
supplied theme. Its passive card wraps within the visible editor viewport and
can scroll long content. Accessibility exposes the exact underlying text.
A signature has a single-line label of up to 1,024 bytes, optional
plain documentation of up to 4,096 bytes, and at most 16 ordered nonempty
parameter spans. Parameter endpoints are UTF-8 byte boundaries in the label.
`Signatures.create` admits up to eight signatures with an active signature and
optional active parameter, within 32 KiB of combined label and documentation
text. The card shows the active signature, highlights the active parameter and
includes its name in accessibility.

Use `Gpuio_eio.Editor_document.Information.present` with the exact current
assistance observation and its original caret or source range. Native places a
passive card against the visible editor anchor. Rendering, replacing or
`Information.Offer.dismiss` leaves the editor's text, selection, focus and undo
unchanged. Escape dismisses a visible card. Changing the input context,
superseding the request or detaching the retained view retires it. Scrolling or
resizing can move a card while its anchor stays visible. A clipped card anchor
retires, and returning to the original position requires a fresh observation.

`Assistance.trigger_at_pointer` starts a pointer observation on a focused,
painted source view. It resolves an original byte position without reading the
source into the application. A hover reply must still match the hit-tested
byte. When its range includes that byte, the same offer stays visible over its
source range, the painted panel, and the short gap between their facing edges.
Resizing or scrolling checks the region again against the latest visible paint.
Moving to other source text produces `At_pointer`, and leaving the region
without entering source produces `Pointer_left`. Neither changes editor focus
or selection. Changing native input context or requesting a regular observation
ends the episode. The consumer can start a new pointer episode explicitly.
Composition retires old offers until native input is eligible again.

The [public native sample](../../examples/text_input/editor_information_test.md)
uses `--retained-information` to show both kinds of card with delayed replies.

## Source locations and navigation intents

Use `Gpuio.Editor_navigation` to give a definition or reference an opaque source
identity and an original UTF-8 byte range. A provider can return up to 32 ordered
choices. The application interprets the source identity and owns its resolver,
permissions, route freshness and activation policy.

When the user chooses a location, `Editor_document.Navigation_intent.admit`
consumes the exact current observation of the focused origin. A later caret,
revision, retained placement or caller-generation change invalidates an old
request. Finish any asynchronous provider lookup before admitting the choice
for activation. Admission grants no file or project access. The application
keeps its route and authority current while the destination mounts. Verify its
provider-side source version before binding, including after a delayed mount.

Bind the resolved source and intended destination snapshot with
`Navigation_intent.Destination.bind`. A missing source, a substituted identity,
a foreign document or a detached snapshot gives a typed failure. The bound
capability holds only identity, revision, placement and range. The existing
retained navigation command rechecks that exact destination at execution. A
reopened document, changed revision or replaced placement cannot receive the
old range. `Select` selects it and `Reveal` also scrolls its head into view.
Both preserve focus, bytes and undo history, so an application can choose any
additional focus behavior through its existing editor view command.

The [public native sample](../../examples/text_input/editor_navigation_test.md)
uses `--retained-navigation` for a deterministic definition and reference
journey across two retained documents.
