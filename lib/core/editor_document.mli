open Core

(** Values for native-owned source drafts. The application supplies the source
    bytes and backing version and performs persistence itself. *)
module Limits : sig
  val max_source_bytes : int

  (** A session-wide upper bound. The native shared byte budget can impose an
      earlier limit. *)
  val max_open_documents : int

  val max_edits_per_batch : int
  val max_highlight_spans_per_layer : int
end

module Id : sig
  type t [@@deriving compare, equal, sexp_of]

  (** A logical ID is 1–256 UTF-8 bytes without NUL. *)
  val of_string : string -> t Or_error.t
end

module Incarnation : sig
  type t [@@deriving compare, equal, sexp_of]
end

module Handle : sig
  type t [@@deriving equal, sexp_of]

  val id : t -> Id.t
  val incarnation : t -> Incarnation.t
end

module Mount_error : sig
  type t =
    | Already_mounted
    | Stale_document
  [@@deriving equal, sexp_of]
end

module Guard : sig
  (** Exact source revision and backing checkpoint for one document incarnation. *)
  type t [@@deriving equal, sexp_of]

  val document : t -> Handle.t
  val revision : t -> Text_input.Revision.t
end

module Attachment : sig
  (** A particular native placement of a document. A remount gets a new
      attachment even when the document and its source revision are unchanged. *)
  type t [@@deriving equal, sexp_of]

  val document : t -> Handle.t
end

module Contents : sig
  type t [@@deriving equal]

  (** At most [Text_input.max_text_bytes] of UTF-8 without NUL. *)
  val of_string : string -> t Or_error.t

  val text : t -> string
end

module Edit : sig
  type t

  (** A half-open range in UTF-8 bytes of the original source. Equal start/end
      means insertion. The command checks boundaries against its exact revision. *)
  val create : byte_start:int -> byte_end:int -> replacement:Contents.t -> t Or_error.t
end

module Edit_batch : sig
  type t

  (** Sorts edits in source order. Requires 1–[Limits.max_edits_per_batch]
      disjoint ranges with distinct starts. Adjacent ranges are allowed. The
      combined replacement bytes must fit within [Limits.max_source_bytes]. *)
  val create : Edit.t list -> t Or_error.t
end

module Navigation : sig
  type t =
    | Select
    | Reveal
  [@@deriving equal, sexp_of]
end

module Highlight : sig
  module Layer : sig
    type t =
      | Lexical
      | Semantic
    [@@deriving equal, sexp_of]
  end

  module Span : sig
    type t

    (** A nonempty half-open range in absolute UTF-8 bytes of the source and an
        opaque foreground color. Native admission checks both ends against
        the exact source revision. *)
    val create
      :  byte_start:int
      -> byte_end:int
      -> foreground:Color_value.Rgba.t
      -> t Or_error.t
  end

  module Spans : sig
    type t

    val empty : t

    (** Sorts by start byte. Adjacent spans are allowed. Overlapping spans
        and counts above [Limits.max_highlight_spans_per_layer] are rejected. *)
    val create : Span.t list -> t Or_error.t
  end
end

module Backing : sig
  module Version : sig
    type t [@@deriving equal, sexp_of]

    (** An opaque application version in 1–256 UTF-8 bytes without NUL. *)
    val of_string : string -> t Or_error.t

    val to_string : t -> string
  end

  type t =
    | Unbacked
    | Version of Version.t
  [@@deriving equal, sexp_of]
end

module Status : sig
  type t =
    | Clean
    | Dirty
    | Composing
  [@@deriving equal, sexp_of]
end

module Snapshot : sig
  type t [@@deriving equal]

  val guard : t -> Guard.t
  val contents : t -> Contents.t
  val selection : t -> Text_input.Selection.t
  val composition : t -> Text_input.Selection.t option
  val backing : t -> Backing.t
  val status : t -> Status.t
  val attachment : t -> Attachment.t option
end

module Save : sig
  (** An exact capture of unmarked source and its backing version. The receiver
      must acknowledge this capture with the outcome of the corresponding write. *)
  type t [@@deriving equal]

  val guard : t -> Guard.t
  val contents : t -> Contents.t
  val backing : t -> Backing.t

  module Outcome : sig
    type t =
      | Persisted of Backing.Version.t
      | Conflict
      | Failed
    [@@deriving equal, sexp_of]
  end

  module Acknowledgement : sig
    type t =
      | Saved_current
      | Saved_earlier
      | Conflict_recorded
      | Failure_recorded
    [@@deriving equal, sexp_of]
  end
end

module Reload_policy : sig
  type t =
    | If_clean
    | Discard_local
  [@@deriving equal, sexp_of]
end

module Close_policy : sig
  type t =
    | Require_clean
    | Discard
    | Recover
  [@@deriving equal, sexp_of]
end

module Error : sig
  type t =
    | Closed
    | Stale_document
    | Stale_guard
    | Stale_view
    | Already_open
    | Invalid_text
    | Limit_exceeded
    | Busy
    | Revision_exhausted
    | Save_in_progress
    | Stale_save
    | Composing
    | Mounted
    | Dirty
    | Native_failure
    | Stale_revision
    | Invalid_range
    | Invalid_selection
    | Not_editable
    | View_hidden
    | Stale_request
    | Assistance_disabled
  [@@deriving equal, sexp_of]
end

module Expert : sig
  module Wire = Gpuio_protocol.Editor_document_wire

  val mount_error_of_wire : Wire.Mount_error.t -> Mount_error.t
  val id_to_wire : Id.t -> string
  val handle_of_wire : Wire.Handle.t -> Handle.t Or_error.t
  val handle_to_wire : Handle.t -> Wire.Handle.t
  val guard_to_wire : Guard.t -> Wire.Guard.t
  val target_of_snapshot : Snapshot.t -> Wire.Target.t option
  val edit_to_wire : Edit.t -> Wire.Edit.t
  val edits_to_wire : Edit_batch.t -> Wire.Edit.t list
  val selection_to_wire : Text_input.Selection.t -> Gpuio_protocol.Editor_wire.Selection.t
  val navigation_to_wire : Navigation.t -> Wire.Navigation.t
  val highlight_layer_to_wire : Highlight.Layer.t -> Wire.Highlight.Layer.t
  val highlight_spans_to_wire : Highlight.Spans.t -> Wire.Highlight.Span.t list
  val backing_to_wire : Backing.t -> Wire.Backing.t
  val snapshot_of_wire : Wire.Snapshot.t -> Snapshot.t Or_error.t
  val save_of_wire : Wire.Save.t -> Save.t Or_error.t
  val save_sequence : Save.t -> int64
  val outcome_to_wire : Save.Outcome.t -> Wire.Save.Outcome.t
  val acknowledgement_of_wire : Wire.Save.Acknowledgement.t -> Save.Acknowledgement.t
  val reload_policy_to_wire : Reload_policy.t -> Wire.Reload_policy.t
  val close_policy_to_wire : Close_policy.t -> Wire.Close_policy.t
  val error_of_wire : Wire.Error.t -> Error.t
  val attachment_to_wire : Attachment.t -> Wire.Attachment.t
end
