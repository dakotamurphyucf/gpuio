(** Source locations returned by a language provider. The application owns the
    identity namespace, lookup, permission and activation policy. *)

module Source_id : sig
  type t [@@deriving compare, equal, sexp_of]

  val of_string : string -> t Core.Or_error.t
end

module Location : sig
  type t

  (** The half-open range is measured in original UTF-8 bytes of the source
      named by [source]. The application verifies any provider-side version
      before binding the location to a retained document. *)
  val create : source:Source_id.t -> range:Editor_assistance.Range.t -> t

  val source : t -> Source_id.t
  val range : t -> Editor_assistance.Range.t
end

module Kind : sig
  type t =
    | Definition
    | Reference
  [@@deriving equal, sexp_of]
end

module Choice : sig
  type t

  val kind : t -> Kind.t
  val location : t -> Location.t
end

module Choices : sig
  type t

  val max_locations : int

  (** Keeps the provider's order. An empty response gives no choice. *)
  val create : kind:Kind.t -> Location.t list -> t Core.Or_error.t

  val items : t -> Choice.t list
end
