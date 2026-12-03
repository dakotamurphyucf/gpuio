# Windows and workspace lifetimes

Status: OCH-15 implemented in [PR #12](https://github.com/dakotamurphyucf/gpuio/pull/12).
See the [M4 evidence ledger](../evidence/agent-workspace-m4.md) for validation and platform limits.

## Application and window ownership

Window-wide read-only selection helpers are documented in the
[selection contract](window-selection.md). They inspect, clear or end registered
text/document selection through the asynchronous window request lane, without
reading editable inputs or the clipboard.

`App.run` owns one native GPUI application and one OCaml UI domain. Each
`App.Window.t` has a generation-checked native identity, its own Bonsai driver,
and a child task scope. Applications may share immutable values or explicit
UI-domain stores across drivers. A window handle never becomes a replacement
window when a native slot is reused.

`App.open_window` retains its existing defaults; `open_window_config` accepts a
validated `Gpuio.Window.Config`. Configuration selects title, initial logical
bounds, focus, standard/hidden/custom chrome, user resizability and optional
`Window_frame` geometry. `focus=false`
opens without application activation. Chrome is a platform preference; Linux
compositors may determine decorations. Global positioning is not offered as a
portable Wayland command.

`Chrome.Custom` configures a transparent title bar and application-owned drag
handling. `View.title_bar` composes normal content with native drag/double-click
regions, using the observed backend and fullscreen state for its layout defaults.
`View.with_window_region` additionally exposes explicit exclusions and resize
edges. Rust handles these gestures without synchronous OCaml calls. See the
[window-region contract](window-regions.md) for lifetime rules and the
[client-frame contract](window-frame.md) for automatic tiling-aware layout.
Physical platform acceptance is recorded separately.

`App.Window.command` returns a correlated effect with either an observed
snapshot or a typed error. Commands include title, content resize, activation,
zoom, fullscreen toggle, minimization, native edited indicator, and observation. Up to 64
requests are pending across an application. A delayed effect targets its exact
window generation. An acknowledgement is not a promise that an asynchronous
compositor transition has finished.

`Snapshot.presentation` reports the actual decorations, tiled edges, native
resizability policy and backend-supported controls. This can differ from the
requested chrome and can change without a size change. `View.window_controls`
uses that observation to compose supported client controls while avoiding
duplicates on macOS/server-decorated windows. Native minimize/zoom/fullscreen
commands recheck current support and return `Unsupported` when unavailable;
an old observation cannot bypass the native policy. See
[window presentation](window-presentation.md) for the complete contract.

`App.Window.focused_input` queries the current eligible native text-input owner
without copying its value. The opaque `Window.Input` observation reports its kind
and can match an existing typed controller snapshot by exact window/node generation.
It covers ordinary editors and native composite text fields, excluding controls
such as buttons and sliders. Read-only inputs remain discoverable; hidden,
disabled, removed and modal-blocked owners do not. See the
[focused-input contract](window-input-query.md). The window-wide read-only
selection helpers above are separate operations; focused-input lookup neither
reads nor clears selection.

`Minimize` asks GPUI to minimize the current native window. It does not close the
window, cancel Eio tasks, unmount Bonsai or reset native editors. The returned
snapshot has no minimized-state field; it is not proof that the OS animation has
finished. Restore using the platform's window controls. This additive command is
unpublished epoch-3 window-command tag8; existing tags remain unchanged. The
Runtime gallery includes an explicit button. Physical minimization/restoration
and scope/editor retention qualification remain required.

Custom client frames wrap the retained host tree, with popup and overlay fitting
inside the usable content bounds. The window family remains under OCH-41 review;
see [the source review](../catalog/window-review.md). Hidden chrome alone does
not implement dragging, double-click policy, traffic-light placement or native
edge/corner resizing.

`Snapshot.appearance` preserves the native Light/Vibrant_light/Dark/Vibrant_dark
value. `Window.Appearance.is_dark` lets an application choose a two-palette theme
in response, while explicit application themes can ignore native appearance
changes. `App.Window.set_theme` changes application tokens, not OS decorations.
See the [appearance contract](window-appearance.md).

`Window.snapshot` caches the latest observation. `Window.on_change` delivers
changes on the OCaml UI domain. Bounds, activation and appearance observations coalesce per
window in a separate bounded control lane; they do not consume user-input
capacity. Snapshot width/height describe outer native bounds; content_width and
content_height describe the drawable viewport. Resize requests content size.
All dimensions use logical pixels. Wayland positions are compositor-relative
observations, not a promise of global screen coordinates.

## Close, quit and reopen

`Window.request_close` asks the installed close handler for `Allow` or
`Keep_open`. The handler returns a Bonsai effect and can finish asynchronously
through scoped Eio work or an application dialog. Window work remains live
while the decision is pending. Duplicate requests coalesce. `Window.close` is
an explicit force-close, bypasses the handler, cancels window work and
invalidates delayed decisions. Closing one window leaves other drivers live.

`App.set_quit_handler` supplies an optional app-owned decision for a normal
Quit. The handler returns an asynchronous `Allow` or `Keep_open` effect on the
UI domain. During that decision the app can reopen its workbench or create a
confirmation window after its last window closes. App-owned work remains live.
`Keep_open` ends the attempt. After `Allow`, `App.request_quit` asks all
then-live windows for approval before initiating shutdown. New windows are
rejected during the window decisions. With no app handler, Quit goes directly
to the window decisions.

Repeated Quit requests coalesce until the current attempt finishes. A denial
keeps the application running. At most one close and one current quit waiter
are retained per window, including repeated denied quit attempts while another
window is still deciding. A pending ordinary close shares its original decision
and reason with Quit. Late replies from retired attempts have no effect.
`App.shutdown` forces cleanup without consulting either decision.

The default exits after the last approved window close. With
`exit_on_last_window=false`, application/conversation scopes can keep working
with no windows. `App.on_reopen` receives the native reopen request; applications
choose whether to activate an existing window or create a new one. Session
restoration and desktop single-instance/deep-link services belong to later work.

The pinned GPUI `Platform::on_quit` callbacks are **cleanup-only on both OSes**;
macOS calls it from `applicationWillTerminate`, and Linux after its loop ends.
Their Boolean result does not provide a veto. GPUIO preserves those callbacks.
A small macOS adapter adds AppKit `applicationShouldTerminate` to a no-ivar
subclass of this application's existing delegate instance. It queues an intent
and returns `NSTerminateCancel`; approved quit uses GPUIO's embedded shutdown
path so `App.run` returns. The adapter inherits GPUI's other delegate methods,
holds the delegate alive, and restores its original class during cleanup. It
never calls OCaml or borrows GPUI from the OS decision callback.

A programmatic window close can produce a second native notification after its
GPUI window slot has retired. The vendored GPUI callback checks that the exact
slot is live before attempting a window update. A native close that arrives
during an application or window update is delivered after that update, with
the same system tab cleanup as a close outside an update. The existing macOS
retained-editor smoke enables Rust library backtraces to cover teardown.

`App.window_capabilities` explicitly reports that macOS supports this native
quit decision. Linux application/menu commands can request asynchronous quit;
termination of the compositor/event loop is not presented as vetoable. OS
force-kill is not a save protocol on either platform.

## Tabs and retained panels

`Gpuio.Workspace` is an immutable ordered tab model, bounded to128 tabs. IDs
remain stable through selection and reordering. Each tab carries an
application-owned payload; updating one payload preserves the others. Removing
the active tab selects its next neighbor, or its previous neighbor at the end.
The removed payload is returned so the application decides whether to close a
conversation, detach a view, or keep background work running. No tab operation
implicitly cancels tasks.

`View.tab_bar` accepts a validated choice configuration and emits stable ID
selection intents. Native arrows/Home/End navigate and skip disabled tabs; the
bar is one Tab stop. Native accessibility exposes TabList/Tab roles, selected
state and set position. Reordering preserves the active native navigation ID.
The committed selected value remains application-owned. Selected-state styling
uses the existing style vocabulary; a default underline identifies selection.

`View.tab_panel ~active:false` keeps its descendants mounted with hidden display
and a TabPanel role. Switching retained panels changes visibility and selection
without recreating editor/list nodes. Focus is released from hidden descendants,
and explicit editor Focus commands return FocusBlocked until visible again.
Native draft, selection and focus identity survive a hide/show cycle. Applications
should keep a bounded number of retained panels; unmounting a panel is an explicit
choice with the normal resource-release semantics. Conversation scopes belong to
the application/store, not to whether a tab or virtual row is visible.

## Native split panes

`View.split_pane ~config ~first ~second` exposes a two-pane horizontal or vertical
layout; nested splits compose ordinary workspaces. Rust owns live sizing through
GPUI Base. Pointer movement never round-trips through OCaml. Optional `on_resize`
receives logical pixel sizes once a pointer gesture completes or a keyboard/AX
resize occurs, so applications can save layout preferences.

`Split_pane.Config` validates a nonempty accessible label, finite initial first
size, first minimum/maximum, second minimum, keyboard step, and nonnegative reset
generation. Initial size applies on mount, axis change, or generation reset;
ordinary rerenders preserve native geometry. Resetting a split preserves the
identities, drafts and selections of its child editors. Container resize uses
native proportional redistribution. The parent must provide bounded dimensions;
minimum sizes may exceed a small parent and clip content. Applications should
choose a responsive layout or a suitable window size. This is not a docking or
drag-to-detach implementation.

The divider is one keyboard tab stop and a native accessibility Splitter, with
label, orientation, current/min/max/step values and increment/decrement actions.
Arrows along the layout axis resize by one step; Home/End move to the permitted
limits. Hiding, removing, resetting, window deactivation/close, and Escape cancel
an owned drag without a completion callback, retaining the current geometry.
Pointer-events styling blocks new pointer drags and cancels existing ones while
keyboard access remains available. Stale callback handler/reset generations are
rejected at the OCaml reconciler.

The reviewed GPUI Base adaptation adds a weak lease tied to the actual drag
entity, public ownership/cancellation queries, and live-state event guards. A
stale painted handler cannot restart a cancelled drag; an expired lease cannot
cancel an unrelated native drag. No OCaml closures are stored in Rust. Split
configuration and events are part of the current private window/workspace
protocol; the two runtimes ship together.

## Local evidence and remaining work

`examples/window_lifecycle` exercises two public OCaml windows, title commands,
delayed deny/allow, duplicate requests, scope cancellation, stale callbacks,
repeated denied quit attempts, and all-window approval. Its `--last-window`
mode checks the default exit policy. Native `native_window` invokes actual
macOS `performClose`, application termination, and delegate reopen paths;
its parent process requires a marker emitted after all assertions and cleanup,
so an early OS `exit(0)` cannot pass the test.

All eight local window-family validation commands passed on macOS on2026-09-24:
paired Rust/OCaml wire fixtures, public example build, decision/resize scenario,
last-window scenario, native OS callback/reopen scenario, Clippy with warnings
denied, and mailbox/session tests. `native_window` includes the parent marker
check. Hosted checks and delivery are linked in the M4 evidence ledger. Linux
build/unit checks are required; Linux GUI checks remain informational per
the owner's platform policy. Native tabs and retained panels additionally passed the complete OCaml/Rust
suites, native keyboard/macOS accessibility/hidden-panel checks, the full native
controls regression, Clippy, and formatting. Split panes additionally passed native pointer/keyboard/macOS AX increment and
decrement checks, cancellation on hide/Escape/reset, both axes, native child-editor
identity preservation, disposal, and independent Rust/OCaml binary fixtures.
The integrated agent application passes local controller and native macOS AX
scenarios. Final consolidated gates are recorded in the [M4 evidence ledger](../evidence/agent-workspace-m4.md).

The reference-workspace integration adds two composition APIs. `List_paging.append`
adds live rows only at a known latest boundary (`After = End`), preserving the
collection generation and any in-flight older-history request. Duplicate IDs fail
atomically. `Gpuio_eio.Text_input.submit` obtains an exact native snapshot before
invoking the editor's configured submit handler; it does not use a potentially
older Bonsai observation. Active IME composition and hidden/disabled placements
reject submission. `clear_if_unchanged` remains the conditional clear after
application acceptance. Native Submit returns its snapshot without emitting a
second Submitted event, so button and Enter paths invoke the handler once.

`Text_input.read_snapshot` reads current native draft and marked-composition state
without editing, submitting or focusing. Retained hidden/disabled editors remain
readable. Close guards should use it when the last asynchronous Bonsai observation
might lag native input; the agent-workspace example demonstrates this contract.

Window titles are host-owned application state. Snapshots retain the configured
title and successful `Set_title` commands; they do not discover external window-manager
retitling. The pinned GPUI Linux backends inherit an empty title getter, so native
OS title readback is deliberately not used as this state source.
