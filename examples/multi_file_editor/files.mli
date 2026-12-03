open Core
module Document = Gpuio.Editor_document

type 'a t constraint 'a = [> Eio.Fs.dir_ty ]

(** Open one to three distinct simple filenames under the supplied directory.
    Use regular, single-link files in a dedicated demo directory with no
    concurrent writers. *)
val create : 'a Eio.Path.t -> string list -> 'a t Or_error.t

val names : _ t -> string list
val load : _ t -> string -> (Document.Contents.t * Document.Backing.Version.t) Or_error.t

(** Compare the previous contents hash before replacing the target via a
    same-directory rename. Reject links and refuse a save if the new file
    cannot preserve the original Unix mode. A coordinated writer would need
    a shared lock or a backing store with an atomic compare-and-swap. *)
val save
  :  _ t
  -> string
  -> expected:Document.Backing.t
  -> Document.Contents.t
  -> Document.Save.Outcome.t
