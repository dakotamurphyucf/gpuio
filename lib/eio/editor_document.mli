open Core

(** A native-owned source document scoped to one [App.t]. Call from the UI
    domain. Filesystem and service writes are supplied by the application. *)
type t

module Error = Gpuio.Editor_document.Error

(** [initial_lexical] supplies the lexical foreground for [contents] before
    the editor's first paint. All endpoints are UTF-8 byte boundaries that
    cannot split CRLF. Invalid spans fail the open before creating a document.
    An unopened reload discards it. A later attachment can restore the
    accepted lexical layer of the same committed source revision. *)
val open_document
  :  ?initial_lexical:Gpuio.Editor_document.Highlight.Spans.t
  -> App.t
  -> id:Gpuio.Editor_document.Id.t
  -> contents:Gpuio.Editor_document.Contents.t
  -> backing:Gpuio.Editor_document.Backing.t
  -> (t, Error.t) Result.t Bonsai.Effect.t

val handle : t -> Gpuio.Editor_document.Handle.t

type document = t

module Guard : sig
  (** An exact source and persisted checkpoint, scoped to its application. *)
  type t
end

module Snapshot : sig
  type t

  val value : t -> Gpuio.Editor_document.Snapshot.t
  val guard : t -> Guard.t
end

(** Reads the authoritative source at execution, including a hidden or detached
    document. A composing snapshot contains provisional bytes. *)
val read : t -> (Snapshot.t, Error.t) Result.t Bonsai.Effect.t

module Changes : sig
  module Cursor : sig
    (** Source bytes through this revision of one document incarnation.
        Marked text is provisional. Its commit or cancellation advances the
        revision, even if a commit preserves the marked bytes. Selection,
        focus, attachment and persisted checkpoint are outside the coverage. *)
    type t

    val revision : t -> Gpuio.Text_input.Revision.t
  end

  type t =
    | Advanced of Cursor.t
    | Resnapshot_required

  (** Obtain the authoritative source and derive an exact cursor with [cursor].
      Coalesce notification intervals before reading when work can use the latest
      source. Check composition status when consumers require committed bytes. *)
  val resnapshot : document -> (Snapshot.t, Error.t) Result.t Bonsai.Effect.t

  val cursor : Snapshot.t -> Cursor.t

  (** Await the next ordered interval after [after], on the Eio UI domain.
      [Advanced through] covers revisions after [after] through [through], inclusive.
      Several native revisions may be coalesced. There are no textual deltas.
      If the cursor is older than the retained 32 intervals, read again with
      [resnapshot] and resume with its cursor.

      One wait can be parked per open document. Share a reader across interested
      features or handle [Busy]. Eio cancellation withdraws that exact wait.
      A replacement wait issued after the canceled call unwinds can proceed.
      A parked wait returns [Closed] on document or application close when
      its fiber is still active. Scope cancellation follows normal Eio rules.
      At the maximum source revision, a current cursor can await closure. *)
  val await : document -> after:Cursor.t -> (t, Error.t) Result.t
end

module Assistance : sig
  module Value = Gpuio.Editor_assistance

  module Request : sig
    (** An exact native observation owned by the document and its mounted view. *)
    type t

    val document : t -> Gpuio.Editor_document.Handle.t
    val id : t -> Value.Request_id.t
    val view_generation : t -> Value.View_generation.t
    val caller_generation : t -> Value.Caller_generation.t option
    val context : t -> Value.Context.t
    val trigger : t -> Value.Trigger.t
  end

  module Mode : sig
    type t =
      | Disabled
      | Enabled of Value.Caller_generation.t option
  end

  (** Enable metadata delivery on the current retained placement. An actual
      generation change invalidates old requests. A remount starts disabled. *)
  val configure : document -> Mode.t -> (unit, Error.t) Result.t Bonsai.Effect.t

  (** Request an explicit native observation on the current enabled placement.
      The result arrives through [await]. This command never reads the source. *)
  val trigger : document -> (unit, Error.t) Result.t Bonsai.Effect.t

  (** Samples the pointer against the focused editor's completed source
      paint. Until a pointer episode leaves or is superseded, changes in its
      source byte coalesce into the same assistance waiter. The observation
      never copies source. *)
  val trigger_at_pointer : document -> (unit, Error.t) Result.t Bonsai.Effect.t

  (** Read the latest semantic trigger on the Eio UI domain. The native placement
      retains one unread trigger and one pending request. New triggers coalesce and
      supersede older requests, including at the same source revision. There can
      be one parked waiter per placement. A second receives [Busy]. Eio
      cancellation withdraws that exact waiter. Detach wakes a parked reader with
      [Stale_view], and application closure returns [Closed]. Use [read] separately
      when a producer needs the source. *)
  val await : document -> (Request.t, Error.t) Result.t

  (** Withdraw this exact pending request. A superseded or already consumed
      request returns [Stale_request] and leaves its replacement intact. *)
  val cancel : document -> Request.t -> (unit, Error.t) Result.t Bonsai.Effect.t

  (** Validate against the live placement, request identity and original source
      boundaries, then consume this exact request once. Failure has no effect on
      a newer request. A successful receipt does not edit or paint source. *)
  val resolve
    :  document
    -> Request.t
    -> Value.Reply.t
    -> (unit, Error.t) Result.t Bonsai.Effect.t
end

module Anchor : sig
  module Value = Gpuio.Editor_anchor

  module Scope : sig
    (** A concrete mounted placement and expected source revision. *)
    type t

    val of_snapshot : Snapshot.t -> t option

    (** Obtain a scope from exact assistance metadata without reading source.
        The assistance ticket's admission remains a separate operation. *)
    val of_assistance : Assistance.Request.t -> t
  end

  module Observation : sig
    type t

    val value : t -> Value.t
  end

  (** Locates a visible caret or range in window-content logical pixels from a
      completed native paint. Caret follows the directed active selection head.
      A partially clipped range is unavailable. Requires an active, focused,
      eligible editor without marked text. It neither moves focus nor reads or
      changes source. An old attachment or source revision is a terminal error. *)
  val read
    :  document
    -> scope:Scope.t
    -> Value.Target.t
    -> (Observation.t, Error.t) Result.t Bonsai.Effect.t

  (** Waits for a change in range, geometry or availability, including a
      layout-only change at the same source revision. At most one waiter is
      parked per placement. A second returns [Busy], and Eio cancellation
      withdraws the exact waiter. A closed placement or changed source revision
      terminates this observation. A returned geometry describes its completed
      native paint and should be replaced when the next observation arrives. *)
  val await_change : document -> after:Observation.t -> (Observation.t, Error.t) Result.t
end

module Diagnostics : sig
  module Value = Gpuio.Editor_diagnostic

  module Detail : sig
    (** One entry in an exact applied diagnostic batch. *)
    type t

    val entry : t -> Value.Entry.t

    (** Read anchor geometry without moving focus. [Anchor.await_change] on the
        result also checks that the batch is still current. Paint invalidation,
        replacement and placement retirement cannot carry the old message into
        a new batch. Keep a separate caller lifetime for explicit dismissal. *)
    val read_anchor : t -> (Anchor.Observation.t, Error.t) Result.t Bonsai.Effect.t
  end

  (** Atomically replaces the native diagnostic layer and consumes the exact
      current assistance request. Empty clears. Invalid or superseded requests
      do not change the displayed layer. Results maintain batch input order. *)
  val replace
    :  document
    -> if_current:Assistance.Request.t
    -> Value.Batch.t
    -> (Detail.t list, Error.t) Result.t Bonsai.Effect.t
end

module Completion : sig
  module Value = Gpuio.Editor_completion

  module Offer : sig
    type t

    (** Dismisses this offer only. An already retired offer returns
        [Stale_request] while the document still has its placement. *)
    val dismiss : t -> (unit, Error.t) Result.t Bonsai.Effect.t
  end

  module Placement : sig
    type t =
      | Caret
      | Caret_or_editor_strip
  end

  module Appearance : sig
    type t

    (** Styled editor menu appearance. The heading names the accessible list.
        A decorative SVG occupies a 14 logical pixel slot while available in
        this app; a released or foreign registration leaves the title readable.
        [inset] is in 0..24 logical pixels. [max_height] includes the inset,
        border, heading and at least one row, up to 1024 logical pixels. The
        supplied choice row height is in 16..128 logical pixels. The popup
        uses the choice's decoration properties. Options can also style their
        single-line text, with no line height or placement overrides. Heading
        and detail styles accept base foreground and font properties. Font
        size is 8..12 for the heading and 8..min(18, row height - 4) for
        option and detail text. *)
    val create
      :  choice:Gpuio.Choice.Appearance.t
      -> label:string
      -> inset:float
      -> max_height:float
      -> ?heading_style:Gpuio.Style.t
      -> ?detail_style:Gpuio.Style.t
      -> ?heading_icon:Gpuio.Asset.Handle.t
      -> theme:Gpuio.Theme.t
      -> unit
      -> t Or_error.t
  end

  (** Consumes the exact request and presents a bounded list at the painted
      caret inside the editor's visible text viewport. Requires a focused,
      visible, editable source editor with no marked text. An unavailable caret
      or insufficient room for a full, usable candidate row returns
      [View_hidden]. The editor keeps focus. Up, Down, plain Tab, Return and
      Escape are handled only while the offer is current. A context change or
      loss of room for a full row after resize or scrolling retires the offer and
      restores normal key handling. Acceptance reapplies the edit guard and
      validates the edit and resulting selection atomically. *)
  val present
    :  document
    -> if_current:Assistance.Request.t
    -> Value.Batch.t
    -> (Offer.t, Error.t) Result.t Bonsai.Effect.t

  (** Like [present], with an explicit placement. [Caret_or_editor_strip]
      can use the visible viewport's top edge when the caret is clipped in an
      otherwise eligible, painted editor. Both anchors require room for a
      full usable row, and the same guarded edit is used on acceptance.
      Compiled OCaml and native runtimes must come from the same checkout. *)
  val present_with_placement
    :  document
    -> placement:Placement.t
    -> if_current:Assistance.Request.t
    -> Value.Batch.t
    -> (Offer.t, Error.t) Result.t Bonsai.Effect.t

  (** Like [present_with_placement], using the supplied visual treatment.
      The editor retains focus and the active option's full detail is exposed
      to accessibility clients even when visually shortened. *)
  val present_with_appearance
    :  document
    -> placement:Placement.t
    -> appearance:Appearance.t
    -> if_current:Assistance.Request.t
    -> Value.Batch.t
    -> (Offer.t, Error.t) Result.t Bonsai.Effect.t
end

module Information : sig
  module Value = Gpuio.Editor_information

  module Offer : sig
    type t

    val dismiss : t -> (unit, Error.t) Result.t Bonsai.Effect.t
  end

  (** Consumes the exact request to display read-only hover or signature help.
      The native card preserves editor focus, selection and undo. It follows a
      visible anchor across completed layouts, and retires on escape, request,
      pointer or eligibility change, clipping, or placement close. *)
  val present
    :  document
    -> if_current:Assistance.Request.t
    -> anchor:Gpuio.Editor_anchor.Target.t
    -> Value.t
    -> (Offer.t, Error.t) Result.t Bonsai.Effect.t
end

(** Applies all edits against [if_current]'s exact source revision and attached
    view. The directed selection uses post-edit UTF-8 byte offsets and cannot
    split CRLF. Validation and composition checks precede mutation. One undo
    restores the old bytes and selection. A bytes-identical edit changes only
    the selection, including at the revision limit. A valid edit that would
    change bytes at that limit returns [Revision_exhausted]. A read-only view
    or one disabled by its own configuration or ancestry returns [Not_editable].
    A failed command leaves source, selection and history intact. *)
val apply_edits
  :  t
  -> if_current:Snapshot.t
  -> edits:Gpuio.Editor_document.Edit_batch.t
  -> selection:Gpuio.Text_input.Selection.t
  -> (Snapshot.t, Error.t) Result.t Bonsai.Effect.t

(** Selects a directed range at [if_current]'s exact revision and attachment.
    [Reveal] also scrolls its head into view on the next layout and returns
    [View_hidden] if the placement is inactive. Either action returns
    [Not_editable] for a disabled view. Both actions are available on read-only
    views and at the revision limit. Navigation leaves focus and revision intact. *)
val navigate
  :  t
  -> if_current:Snapshot.t
  -> Gpuio.Editor_document.Navigation.t
  -> selection:Gpuio.Text_input.Selection.t
  -> (Snapshot.t, Error.t) Result.t Bonsai.Effect.t

module Navigation_intent : sig
  type t

  (** Consumes the original exact assistance observation when the user chooses
      a location. This succeeds only while its focused native context remains
      current. It has no effect on a target editor. Finish any asynchronous
      lookup needed for the choice before admitting it to activate a route.
      The application keeps its own activation intent and authority current
      while the destination mounts. *)
  val admit
    :  document
    -> if_current:Assistance.Request.t
    -> Gpuio.Editor_navigation.Choice.t
    -> (t, Error.t) Result.t Bonsai.Effect.t

  val choice : t -> Gpuio.Editor_navigation.Choice.t

  type intent = t

  module Destination : sig
    type t

    type resolution =
      | Missing
      | Resolved of
          { source : Gpuio.Editor_navigation.Source_id.t
          ; document : document
          ; if_current : Snapshot.t
          }

    type unavailable =
      | Missing_target
      | Wrong_source
      | Stale_document
      | Stale_view
    [@@deriving equal, sexp_of]

    (** Captures only the resolved document's identity, revision and attachment.
        The application supplies the exact identity and a snapshot of the
        intended placement after any authorized activation. *)
    val bind : intent -> resolution -> (t, unavailable) Result.t

    (** Selects the original byte range with the existing native revision and
        attachment guards. [Reveal] also scrolls to its head. Neither action
        edits the destination or moves focus. *)
    val navigate
      :  t
      -> Gpuio.Editor_document.Navigation.t
      -> (Snapshot.t, Error.t) Result.t Bonsai.Effect.t
  end
end

(** Atomically replaces one foreground layer for [if_current]'s exact source
    revision and attachment. Empty spans clear that layer. Endpoints must be
    UTF-8 scalar boundaries within the source and cannot split CRLF. Map any
    embedded-language spans to absolute source bytes before submitting them.
    Over a shared interval, semantic foreground takes precedence over lexical.

    A successful command schedules painting and leaves source, selection, undo
    and revision intact. The last accepted command for a layer at the same
    revision wins. A change of revision discards both layers. A change of
    attachment keeps only lexical spans for the same committed revision.
    Composing editors reject updates. Hidden retained, read-only and disabled
    editors can accept them. Failed updates leave both layers intact. *)
val set_highlights
  :  t
  -> if_current:Snapshot.t
  -> layer:Gpuio.Editor_document.Highlight.Layer.t
  -> spans:Gpuio.Editor_document.Highlight.Spans.t
  -> (unit, Error.t) Result.t Bonsai.Effect.t

module Save : sig
  type t

  val contents : t -> Gpuio.Editor_document.Contents.t
  val backing : t -> Gpuio.Editor_document.Backing.t
  val guard : t -> Guard.t
end

(** Captures unmarked source for one pending save. Compare [Save.backing] at
    the backing store when writing. Report the result to release the capture. *)
val prepare_save : t -> (Save.t, Error.t) Result.t Bonsai.Effect.t

(** A late success records the saved bytes and leaves the later source revision
    dirty. Conflict and failure release the capture and preserve the preceding
    checkpoint and current draft. *)
val acknowledge_save
  :  t
  -> Save.t
  -> Gpuio.Editor_document.Save.Outcome.t
  -> (Gpuio.Editor_document.Save.Acknowledgement.t, Error.t) Result.t Bonsai.Effect.t

(** Applies validated loaded bytes if the source and checkpoint still match.
    Success resets selection and undo history. *)
val reload
  :  t
  -> if_unchanged:Guard.t
  -> policy:Gpuio.Editor_document.Reload_policy.t
  -> contents:Gpuio.Editor_document.Contents.t
  -> backing:Gpuio.Editor_document.Backing.Version.t
  -> (Snapshot.t, Error.t) Result.t Bonsai.Effect.t

module Close_result : sig
  type t =
    | Closed
    | Recovered of Gpuio.Editor_document.Snapshot.t
end

(** Close after the attached view has been omitted and detached. A stale
    guard leaves the draft available for further recovery or remount. *)
val close
  :  t
  -> if_unchanged:Guard.t
  -> policy:Gpuio.Editor_document.Close_policy.t
  -> (Close_result.t, Error.t) Result.t Bonsai.Effect.t

module View : sig
  type t

  (** Use the same view inside [Gpuio.View.tab_panel] to retain undo while
      inactive. Removing it releases its attachment. This reports an error for
      a foreign application or for a configuration other than [Source_code].
      Use [App.Window.on_editor_document_mount_error] to observe rejection of
      an attempted duplicate or stale placement. *)
  val create
    :  App.Window.t
    -> document:document Bonsai.Cont.t
    -> config:Gpuio.Text_input.Config.t Bonsai.Cont.t
    -> Bonsai.Cont.graph
    -> t Or_error.t Bonsai.Cont.t

  val view : ?style:Gpuio.Style.t -> t -> Gpuio_bonsai.View.t

  module Action : sig
    type t =
      | Focus
      | Select of Gpuio.Text_input.Selection.t
      | Undo
      | Redo
  end

  (** Uses the captured snapshot's exact view lease in the acknowledged window
      tree. Take a snapshot with [read] or [Changes.resnapshot] after mount.
      An omitted or replaced placement returns [Stale_editor]. Undo and redo return
      [Limit_exceeded] when replaying the entire group would exceed the revision
      limit. The source, selection and history stay intact in that case. *)
  val command
    :  t
    -> if_attached:Snapshot.t
    -> Action.t
    -> (unit, Gpuio.Text_input.Command_error.t) Result.t Bonsai.Effect.t

  (** Uses the same attachment check as [command]. The result comes from the
      live native search session. Replacement also checks the search stamp. *)
  val search
    :  t
    -> if_attached:Snapshot.t
    -> Gpuio.Text_input.Search.Command.t
    -> (Gpuio.Text_input.Search.Response.t, Gpuio.Text_input.Command_error.t) Result.t
         Bonsai.Effect.t
end
