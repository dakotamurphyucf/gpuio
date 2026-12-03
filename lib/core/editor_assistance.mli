open Core

(** Service-neutral assistance values for a retained source editor. Source ranges
    use half-open UTF-8 byte offsets in the original document. GPUIO does not
    interpret caller generations, perform language-service I/O, or convert
    coordinates from another encoding. *)

module Caller_generation : sig
  type t [@@deriving equal, sexp_of]

  (** A nonnegative value supplied by the caller. Change it when the identity or
      mapping of the producer changes, even if the retained source is identical. *)
  val of_int64 : int64 -> t Or_error.t
end

module Request_id : sig
  (** Ordered within one retained view generation of one document. *)
  type t [@@deriving compare, equal, sexp_of]
end

module View_generation : sig
  (** Ordered across placements of one document incarnation. *)
  type t [@@deriving compare, equal, sexp_of]
end

module Context : sig
  type t

  val revision : t -> Text_input.Revision.t
  val selection : t -> Text_input.Selection.t
  val caret_byte : t -> int
  val composition : t -> Text_input.Selection.t option
  val focused : t -> bool

  (** The placement is visible, enabled and belongs to the active input scope.
      A read-only placement can still request assistance. *)
  val available : t -> bool
end

module Trigger : sig
  type t =
    | Initial
    | Source_changed
    | Selection_changed
    | Eligibility_changed
    | Explicit
    | At_pointer of int
    | Pointer_left
  [@@deriving equal, sexp_of]
end

module Range : sig
  type t [@@deriving equal, sexp_of]

  (** An empty range denotes a position. Native resolution checks both endpoints
      against the exact source, including Unicode scalar and CRLF boundaries. *)
  val create : byte_start:int -> byte_end:int -> t Or_error.t

  val byte_start : t -> int
  val byte_end : t -> int
end

module Reply : sig
  type t

  val max_text_bytes : int
  val max_ranges : int

  (** At most 64 KiB of UTF-8 without NUL and 128 ranges. Range order is preserved. *)
  val create : text:string -> ranges:Range.t list -> t Or_error.t

  val text : t -> string
  val ranges : t -> Range.t list
end

module Expert : sig
  module Wire = Gpuio_protocol.Editor_document_wire.Assistance

  val caller_to_wire : Caller_generation.t -> int64
  val caller_of_wire : int64 -> Caller_generation.t Or_error.t
  val request_id_of_wire : int64 -> Request_id.t Or_error.t
  val request_id_to_wire : Request_id.t -> int64
  val view_generation_of_wire : int64 -> View_generation.t Or_error.t
  val view_generation_to_wire : View_generation.t -> int64
  val context_of_wire : Wire.Context.t -> Context.t Or_error.t
  val trigger_of_wire : Wire.Trigger.t -> Trigger.t
  val reply_to_wire : Reply.t -> Wire.Reply.t
end
