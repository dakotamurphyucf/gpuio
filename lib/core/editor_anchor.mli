open Core

(** Visible geometry for an exact retained editor placement. Source offsets are
    the half-open original UTF-8 byte offsets used by editor assistance. *)

module Target : sig
  type t =
    | Caret
    | Range of Editor_assistance.Range.t
  [@@deriving equal, sexp_of]
end

module Unavailable : sig
  type t =
    | Hidden
    | Disabled
    | Unfocused
    | Composing
    | Unpainted
    | Clipped
  [@@deriving equal, sexp_of]
end

type t =
  | Visible of
      { range : Editor_assistance.Range.t
      ; geometry : Editor_geometry.t
      }
  | Unavailable of Unavailable.t
[@@deriving equal, sexp_of]

module Expert : sig
  module Wire = Gpuio_protocol.Editor_document_wire.Anchor

  val target_to_wire : Target.t -> Wire.Target.t
  val of_wire : query:Wire.Query.t -> Wire.Observation.t -> t Or_error.t
end
