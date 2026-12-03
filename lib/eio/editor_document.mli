open Core

(** A native-owned source document scoped to one [App.t]. Call from the UI
    domain. Filesystem and service writes are supplied by the application. *)
type t

module Error = Gpuio.Editor_document.Error

val open_document
  :  App.t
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

(** Atomically replaces one foreground layer for [if_current]'s exact source
    revision and attachment. Empty spans clear that layer. Endpoints must be
    UTF-8 scalar boundaries within the source and cannot split CRLF. Map any
    embedded-language spans to absolute source bytes before submitting them.
    Over a shared interval, semantic foreground takes precedence over lexical.

    A successful command schedules painting and leaves source, selection, undo
    and revision intact. The last accepted command for a layer at the same
    revision wins. A change of revision or attachment discards both layers.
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
