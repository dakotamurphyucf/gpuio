module Reveal = struct
  type t =
    | Always
    | Hover_or_focus
  [@@deriving bin_io, equal, sexp_of]
end

type t =
  | Row of Reveal.t
  | Strip
[@@deriving bin_io, equal, sexp_of]
