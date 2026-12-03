(** Service-neutral completion candidates for a single retained source editor. *)

module Candidate : sig
  type t

  val max_label_bytes : int
  val max_detail_bytes : int
  val max_replacement_bytes : int

  (** [label] is nonempty, single-line UTF-8. The edit uses byte offsets in
      the observed source. [selection] uses directed byte offsets in the
      resulting source. The native editor validates both against that source. *)
  val create
    :  label:string
    -> edit:Editor_document.Edit.t
    -> selection:Text_input.Selection.t
    -> t Core.Or_error.t

  (** [detail] is a nonempty, single-line UTF-8 annotation displayed and
      announced with this candidate. It does not participate in the edit. *)
  val create_with_detail
    :  label:string
    -> detail:string
    -> edit:Editor_document.Edit.t
    -> selection:Text_input.Selection.t
    -> t Core.Or_error.t
end

module Batch : sig
  type t

  val max_candidates : int
  val max_payload_bytes : int

  (** Preserves presentation order. Repeated labels may identify distinct
      edits. A batch is nonempty, and label, detail and replacement bytes share
      the payload budget. *)
  val create : Candidate.t list -> t Core.Or_error.t
end

module Expert : sig
  module Wire = Gpuio_protocol.Editor_document_wire.Assistance.Completion

  val to_wire : Batch.t -> Wire.t list
  val to_described_wire : Batch.t -> Wire.Described.t list option
end
