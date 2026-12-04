open Core

type t =
  { popup_width : float
  ; row_height : float
  ; max_visible_rows : int64
  ; empty_label : string
  ; popup_style : Style_wire.Style.t list
  ; option_style : Style_wire.Style.t list
  ; empty_style : Style_wire.Style.t list
  }
[@@deriving bin_io, equal, sexp_of]
