open Core
module Document = Gpuio.Editor_document
module Highlight = Document.Highlight

let lines_per_page = 40

let page_start text ~page =
  if page < 0 || page > Document.Limits.max_source_bytes / lines_per_page
  then None
  else (
    let rec find offset remaining =
      if remaining = 0
      then Some offset
      else (
        match String.index_from text offset '\n' with
        | None -> None
        | Some newline -> find (newline + 1) (remaining - 1))
    in
    find 0 (page * lines_per_page))
;;

module Coverage = struct
  type t =
    | Whole of int
    | Page of int
    | Plain
  [@@deriving equal, sexp_of]
end

let word_start char = Char.is_alpha char || Char.equal char '_'
let word char = word_start char || Char.is_digit char
let color hex = Gpuio.Color_value.Rgba.of_hex hex |> Or_error.ok_exn
let identifier_color = color "#477cca"
let number_color = color "#ad713e"
let string_color = color "#48925e"

let scan text ~start ~stop =
  let rec run offset keep =
    if offset < stop && keep text.[offset] then run (offset + 1) keep else offset
  in
  let rec quote offset =
    if offset >= stop
    then None
    else (
      match text.[offset] with
      | '"' -> Some (offset + 1)
      | '\r' | '\n' -> None
      | _ -> quote (offset + 1))
  in
  let rec scan offset count spans =
    if offset = stop
    then Some (count, Highlight.Spans.create spans |> Or_error.ok_exn)
    else (
      let char = text.[offset] in
      let token =
        if word_start char
        then Some (run (offset + 1) word, identifier_color)
        else if Char.is_digit char
        then Some (run (offset + 1) Char.is_digit, number_color)
        else if Char.equal char '"'
        then Option.map (quote (offset + 1)) ~f:(fun next -> next, string_color)
        else None
      in
      match token with
      | None -> scan (offset + 1) count spans
      | Some _ when count = Document.Limits.max_highlight_spans_per_layer -> None
      | Some (next, foreground) ->
        let span =
          Highlight.Span.create ~byte_start:offset ~byte_end:next ~foreground
          |> Or_error.ok_exn
        in
        scan next (count + 1) (span :: spans))
  in
  scan start 0 []
;;

let highlights text ~page =
  let stop = String.length text in
  match scan text ~start:0 ~stop with
  | Some (count, spans) -> Coverage.Whole count, spans
  | None ->
    (match page_start text ~page with
     | None -> Plain, Highlight.Spans.empty
     | Some start ->
       let stop = page_start text ~page:(page + 1) |> Option.value ~default:stop in
       (match scan text ~start ~stop with
        | Some (count, spans) -> Page count, spans
        | None -> Plain, Highlight.Spans.empty))
;;
