(** Read-only language assistance supplied by an editor consumer. *)

module Hover : sig
  type t

  val max_text_bytes : int
  val max_styled_text_bytes : int
  val max_spans : int
  val create : text:string -> t Core.Or_error.t

  (** The same plain text is used for layout and accessibility. Foreground
      spans resolve against [theme] and the text wraps in the native monospace
      face within the visible editor. Requires nonempty UTF-8 text without NUL,
      up to [max_styled_text_bytes] bytes and [max_spans] foreground runs. *)
  val create_styled : Text_content.t -> theme:Theme.t -> t Core.Or_error.t
end

module Parameter : sig
  type t

  (** A nonempty half-open byte range within a signature label. *)
  val create : byte_start:int -> byte_end:int -> t Core.Or_error.t
end

module Signature : sig
  type t

  val max_label_bytes : int
  val max_documentation_bytes : int
  val max_parameters : int

  (** Parameters are in label order, disjoint and on UTF-8 boundaries. *)
  val create
    :  label:string
    -> parameters:Parameter.t list
    -> ?documentation:string
    -> unit
    -> t Core.Or_error.t
end

module Signatures : sig
  type t

  val max_signatures : int
  val max_payload_bytes : int

  (** Both indices are zero-based. The parameter, when present, belongs to
      the active signature. The list is nonempty and stays in input order. *)
  val create
    :  signatures:Signature.t list
    -> active_signature:int
    -> ?active_parameter:int
    -> unit
    -> t Core.Or_error.t
end

type t =
  | Hover of Hover.t
  | Signature_help of Signatures.t

module Expert : sig
  module Wire = Gpuio_protocol.Editor_document_wire.Assistance.Information

  val to_wire : t -> Wire.t
end
