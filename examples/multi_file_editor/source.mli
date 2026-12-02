open Core

val lines_per_page : int

(** Zero-based navigation uses logical lines and UTF-8 byte offsets. An empty
    final line after a newline is a valid destination. *)
val page_start : string -> page:int -> int option

module Coverage : sig
  type t =
    | Whole of int
    | Page of int
    | Plain
  [@@deriving equal, sexp_of]
end

(** Color the whole source when it fits. Otherwise color the selected page.
    A page over the span limit returns an empty layer. The scanner recognizes
    ASCII identifiers, decimals and complete single-line double-quoted strings. *)
val highlights
  :  string
  -> page:int
  -> Coverage.t * Gpuio.Editor_document.Highlight.Spans.t
