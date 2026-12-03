open Core

(** Bounded service-neutral diagnostics over half-open original UTF-8 byte ranges. *)

module Severity : sig
  type t =
    | Hint
    | Info
    | Warning
    | Error
  [@@deriving equal, sexp_of]
end

module Entry : sig
  type t [@@deriving equal]

  val max_message_bytes : int

  val create
    :  severity:Severity.t
    -> range:Editor_assistance.Range.t
    -> message:string
    -> t Or_error.t

  val severity : t -> Severity.t
  val range : t -> Editor_assistance.Range.t
  val message : t -> string
end

module Batch : sig
  type t [@@deriving equal]

  val max_entries : int
  val max_message_bytes : int

  (** Keeps input order, including distinct overlapping messages. Empty clears
      the current layer. Total size counts original UTF-8 message bytes. *)
  val create : Entry.t list -> t Or_error.t

  val empty : t
  val entries : t -> Entry.t list
end

module Expert : sig
  module Wire = Gpuio_protocol.Editor_document_wire.Assistance.Diagnostic

  val batch_to_wire : Batch.t -> Wire.t list
end
