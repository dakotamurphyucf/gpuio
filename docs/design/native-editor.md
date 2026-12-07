# Native editor contract (OCH-10)

Use a native-owned editing session with a Bonsai controller observing snapshots.
An observation never writes text back. Initial text applies only when a native
node is created; later replacements are explicit commands. Single-line input and
multiline composer share these semantics, including while other windows or
streaming responses cause Bonsai recomputation.

## Reuse decision

Vendor the unstyled `gpui-base` crate from GPUI Kit commit
`84f57fdfcb4910623fb0bb7f795b077e249f9271` (0.6.1, Apache-2.0), retaining source,
license, the original manifest, and explicit adaptation patches. The current
published package uses a different GPUI package identity. The adapted manifest
uses our existing Zed GPUI commit `a57ba9b17c433ea1ebfdec8f649f4fa5a402d03b`
for GPUI, macros and sum-tree. The OCaml/Rust toolchains and Bonsai pin stay fixed.

The standalone compatibility probe compiled without Rust source changes and
passed all 154 upstream `input::state::tests` against our GPUI pin. Those use
GPUI TestAppContext and are not OS IME acceptance. GPUI Base supplies rope-backed
editing, composition, undo/redo, clipboard, focus, auto-grow
and reusable control behavior. GPUIO adapts ordinary cursor/deletion movement to
extended grapheme boundaries (the upstream defaults use Unicode scalars).
GPUIO must supply revisioned bridge commands,
resource budgets, explicit submit policy, observation delivery and semantic
integration; successful reuse tests do not establish those additional contracts.

Source and manifest references: [upstream base crate](https://github.com/longbridge/gpui-kit/tree/84f57fdfcb4910623fb0bb7f795b077e249f9271/crates/base),
[workspace dependencies](https://github.com/longbridge/gpui-kit/blob/84f57fdfcb4910623fb0bb7f795b077e249f9271/Cargo.toml).
Reconstruct deliberately with `scripts/vendor_gpui_base.py`; normal builds use the
committed snapshot and Cargo.lock. The source archive and patch hashes are pinned
in `third_party/sources.json`.

## Public interface

`Gpuio.Text_input` provides validated configuration, revision, selection,
snapshot, submission and command value types. `Gpuio_eio.Text_input.create`
receives the owning window and returns a Bonsai controller value. Its `view`
produces a typed view; `snapshot` is absent until the native editor mounts.
Explicit focus/select/replace/clear operations return typed response effects.
`clear_if_unchanged controller submission` uses the submitted revision, so delayed
send completion cannot erase subsequent typing. Implementation and local/hosted validation are recorded in
[the evidence report](../evidence/native-editor-och10.md) and
[PR #6](https://github.com/dakotamurphyucf/gpuio/pull/6).

The native node generation is the editing-session lease. Commands capture that
lease, not a name that silently resolves to a replacement. A controller has one
native placement; duplicate placement fails validation. Reordering a keyed editor
retains its native state. Unmount/close invalidates old commands, observations and
pending deliveries. Configuration changes do not replay initial or observed text.
Changing single-line/multiline mode creates a new native session.

Single-line inputs also accept `~privacy:(Password Hidden)` or
`~privacy:(Password Revealed)`; omitted privacy defaults to Plain. Hide/reveal
retains the editing session. Hidden blocks native Copy/Cut; both password modes
omit the accessibility value. Application snapshots and submissions still contain
plaintext. See the [password contract](plain-input-extensions.md#password-policy--implemented-contract)
for exact behavior, validation scope and remaining native acceptance.

An optional [bound edit menu](editor-menu.md) is available through
`View.editor_menu (Gpuio_eio.Text_input.view editor)`. It supplies native Cut,
Copy, Paste and Select all, with current password/read-only/composition rules and
identity checks through deferred delivery. Keep the wrapper mounted; disable its
menu through `Editor_menu.create ~enabled:false ()` to retain the editing session.

Selections use UTF-8 byte boundaries with explicit anchor/head direction. OS
UTF-16 coordinates are converted inside Rust. Command ranges are validated before
mutation. Replacements specify selection policy and whether the edit is undoable
or resets history. A native edit counter advances synchronously on every accepted
text mutation, including composition and undo/redo; typing then deleting back to
the same text must still invalidate a stale conditional clear. Revision counters
never wrap.

An application accepting a completion can call
`Gpuio_eio.Text_input.replace_if_selection_unchanged` with the snapshot that
identified the insertion site. The native command checks the mounted lease,
edit revision, directed byte selection and absence of marked text before
editing. Movement can leave the edit revision unchanged. In that case a
different anchor or head causes `Stale_selection`. The rejected operation leaves
text, selection, composition and undo history intact.

Use `Require_focused` for an action tied to the current editor, such as Tab or a
click on a suggestion button configured with `Button.Focus.Preserve`. The editor
must still own focus in the active window and remain eligible for focus.
`Allow_unfocused` permits a guarded programmatic replacement. The operation
keeps the current focus and uses the ordinary replacement and undo policies.
The existing `replace_if_unchanged` remains the revision-only operation for an
explicit programmatic replacement where caret movement need not cancel it.

For caret movement or a programmatic range relative to an observed caret, use
`Gpuio_eio.Text_input.select_if_selection_unchanged`. The same lease,
revision, directed selection, focus and composition checks protect the
movement. The editor applies the destination through its ordinary selection
path and retains text, edit revision and Undo/Redo history. A destination
must use valid UTF-8 boundaries in the current editor. The unconditional
`select` operation is still available when an observed caret and revision are
irrelevant. This conditional selection operation requires a matched
epoch-14 native bridge.

Bridge-owned single-line and multiline editors retain the bounded draft and
active selection at the start of native composition. Cancelling marked text
restores both, including when an input method explicitly reconverts preceding
committed text. Provisional edits add no undo entry when cancelled; the previous
commit's undo/redo history remains available. Restoration still advances the
native revision, so old conditional commands cannot become valid again. This
uses the existing text admission bound and does not change ordinary unbridged
Base inputs. Native regression tests cover selected and explicit UTF-16
replacement ranges with multibyte text.

Native declared key rules decide whether Enter submits or inserts a newline;
Shift+Enter inserts a newline in a chat composer. `Text_input.Config` defaults
to submit-on-Enter; ordinary notes/document editors should explicitly pass
`~submit_on_enter:false`. Composition suppresses submit.
A submit event captures exact native text and revision. No late OCaml callback
can cancel an already performed native default action.

Bounds apply to live text, undo history (including pending composition), editor
count, command count and queued event bytes. Snapshots can coalesce by editor;
submit and command-result boundaries retain their ordering. Closing/unmounting
releases subscriptions, input handlers, focus and cursor timers. Tests must
separate mock engine behavior, real native input callbacks, OS IME candidate UI,
and Linux build-only coverage.

## Implemented API and bounds

The public implementation is in `lib/core/text_input.mli` and
`lib/eio/text_input.mli`; the executable example is `examples/text_input`.
Configuration requires an accessible label and selects single-line or multiline
mode. It includes placeholder, read-only/disabled, submit-on-Enter, initial focus,
and minimum/maximum rows. Tab and Shift+Tab navigate controls. A disabled input
is excluded from tab navigation; explicit focus is a no-op and returns its current
snapshot. Programmatic replacement remains permitted for read-only/disabled
editors, while native user edits are rejected.

Text is limited to 256 KiB of valid UTF-8 without NUL. Single-line commands also
reject CR/LF. Selection offsets are scalar-aligned UTF-8 byte offsets; ordinary
keyboard movement/deletion uses extended grapheme boundaries. Explicit selection
and platform IME ranges may target scalar boundaries inside a grapheme.

Each editor reserves 8 MiB against the existing 64 MiB/window and 256 MiB/session
logical budgets. Undo history has a 2 MiB logical payload/selection budget,
including pending composition. Oversized composition transactions are discarded
from history as a whole so undo never replays only part of one. These budgets
bound retained logical data; they are not claims of exact allocator or RSS usage.
The OCaml runtime permits at most 64 pending editor commands. Native input output
is bounded by event count and 4 MiB of estimated encoded bytes; drains remain
within the 1 MiB envelope limit. Adjacent change observations can coalesce;
submissions and command results are ordering barriers.

The native counter is independent of retained-tree revisions and always advances
synchronously before observation delivery. Submit captures text, selection, focus
and edit revision at the native action. A command checks both the window/node
generation and any requested edit revision before changing text. Closing completes
pending commands with a typed error; unmount makes existing leases stale.

## Native adaptation and verification

`third_party/patches/gpui-base.patch` records the changes to the pinned base:
bounded text/history, synchronous revisions and submit payloads, grapheme boundary
traversal over rope chunks, disabled focus policy, and a Rust-only decorator on
the actual focus-owning editor element. The decorator lets GPUIO attach labels,
values, semantic state and accessibility actions without registering duplicate
tab stops on an outer wrapper. It does not transfer callbacks across the FFI.

The input-format investigation also repairs Unicode mask validation (scalar
counts, required slot matching) and makes history replay restore recorded text
without applying a newer format/validation policy to intermediate states.
Replaying history is distinct from suppressing history during a normal `set_value`:
new assignments must still format. Native regressions cover composition commit,
undo/redo, rejected edits and policy changes; these are TestPlatform checks,
not physical IME acceptance. The public formatting API remains pending; see the
[formatting contract](input-formatting.md).

A retained editor can lose focus while its pointer selection drag is still held
(for example, its navigation panel becomes inert). The vendored blur path stops
its auto-scroll task and transient drag/column/word state before returning, while
preserving the actual selected range for menu Copy and restoration. OCH-37's
native regression first establishes a real active textarea drag timer, then makes
its ancestor inert without mouse-up and requires the whole window to become idle.
The unpatched widget continued about 10 redraws per 180 ms; the adaptation passes.
The source pin stays unchanged and the reconstructible patch digest is updated.

The visible byte-range geometry lookup also preserves gaps between source lines.
Folded and earlier scrolled-out offsets return no position rather than clamping
to the next visible line. The native diff regression clicks actual gutter controls,
checks hidden and later ranges, unfolds them, and verifies selection precedence;
source-scroll checks also reject a range above the laid-out viewport. This affects
geometry lookup, not the stored text, selection offsets or folding policy.

The ordinary test command runs OCaml expect/codec/reconciliation tests and Rust
protocol/session/mailbox tests without opening application windows. The optional
`native-tests` feature builds an actual-window harness; run it locally for fast iteration and on macOS CI for the final gate.
It checks native NSTextInputClient marked/committed text, composition submission
suppression, undo/redo, graphemes, clipboard, Tab/Shift+Tab, auto-grow, disabled and
read-only behavior, revision races, and native accessibility focus/value actions.
The public example's `--self-test` exercises two windows through the OCaml API.
Linux compiles these tests and runs the non-Mac scenarios in the informational
X11/Wayland jobs. Full Linux GUI/IME acceptance is deferred to OCH-47.

Direct NSTextInputClient and accessibility calls exercise actual native callback
paths. They do not automate a physical input-method candidate panel or constitute
a complete screen-reader audit. The linked evidence report records the hosted editor checks; completion also
requires the protected-branch merge. Local foreground GUI tests are authorized for fast iteration when focus is
necessary. Prefer background checks where valid and retain macOS CI validation.

`View.input_frame` adds retained prefix/suffix content, guarded native clear,
loading/busy state and application-controlled password reveal. Apply the bound
edit menu after the frame. See the [frame contract](input-frame.md) and
[local validation](../evidence/input-frame-och41.md). Physical acceptance remains open.
