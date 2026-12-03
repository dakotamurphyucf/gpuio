open Core
module Document = Gpuio_eio.Editor_document

type 'a t constraint 'a = [> Eio.Fs.dir_ty ]

module Discard_confirmation : sig
  type t [@@deriving sexp_of]
end

type discard_target =
  | Current_file
  | Last_checkpoint
[@@deriving sexp_of]

type action =
  | Open of int
  | Select of int
  | Close
  | Save
  | Reload
  | Review_discard
  | Keep_draft of Discard_confirmation.t
  | Confirm_discard of Discard_confirmation.t * discard_target
  | Undo
  | Redo
  | Page of int
[@@deriving sexp_of]

val create : Gpuio_eio.App.t -> _ Eio.Time.Mono.t -> 'a Files.t -> 'a t
val request_window_close : _ t -> Gpuio.Window.Close_decision.t Bonsai.Effect.t

val component
  :  _ t
  -> Gpuio_eio.App.Window.t
  -> unit Bonsai.Effect.t Gpuio.View.t Bonsai.Computation.t

(** The caller serializes actions. The buttons share one producer slot. *)
val perform : _ t -> action -> unit Or_error.t

val discard_confirmation : _ t -> Discard_confirmation.t option
val owner : _ t -> int -> Document.t option
val coverage : _ t -> Source.Coverage.t option
val stop_highlighting : _ t -> unit
val await_effect : 'a Bonsai.Effect.t -> 'a
