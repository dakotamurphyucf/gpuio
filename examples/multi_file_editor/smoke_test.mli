val filenames : string list

(** The directory must be empty and owned by the caller. *)
val run
  :  _ Eio.Path.t
  -> clock:_ Eio.Time.Mono.t
  -> report:(string -> unit)
  -> closed_checkpoint:(int -> unit)
  -> Gpuio_eio.App.t
  -> _ Multi_file_editor_support.Workspace.t
  -> unit
