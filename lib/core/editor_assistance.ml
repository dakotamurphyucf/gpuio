open Core
module Wire = Gpuio_protocol.Editor_document_wire.Assistance

module Caller_generation = struct
  type t = int64 [@@deriving equal, sexp_of]

  let of_int64 value =
    if Int64.(value >= 0L)
    then Ok value
    else Or_error.error_string "caller generation must be nonnegative"
  ;;
end

module Request_id = struct
  type t = int64 [@@deriving compare, equal, sexp_of]
end

module View_generation = struct
  type t = int64 [@@deriving compare, equal, sexp_of]
end

module Context = struct
  type t =
    { revision : Text_input.Revision.t
    ; selection : Text_input.Selection.t
    ; composition : Text_input.Selection.t option
    ; focused : bool
    ; available : bool
    }

  let revision t = t.revision
  let selection t = t.selection
  let caret_byte t = Text_input.Selection.head t.selection
  let composition t = t.composition
  let focused t = t.focused
  let available t = t.available
end

module Trigger = Wire.Trigger

module Range = struct
  type t = Wire.Range.t [@@deriving equal, sexp_of]

  let create ~byte_start ~byte_end =
    let value =
      { Wire.Range.start = Int64.of_int byte_start; end_ = Int64.of_int byte_end }
    in
    if Wire.Range.valid value
    then Ok value
    else
      Or_error.error_string "assistance range must fit in the original source byte budget"
  ;;

  let byte_start (t : t) = Int64.to_int_exn t.start
  let byte_end (t : t) = Int64.to_int_exn t.end_
end

module Reply = struct
  type t = Wire.Reply.t

  let max_text_bytes = Wire.max_reply_bytes
  let max_ranges = Wire.max_reply_ranges

  let create ~text ~ranges =
    let value = { Wire.Reply.text; ranges } in
    if Wire.Reply.valid value
    then Ok value
    else Or_error.error_string "assistance reply exceeds the range or UTF-8 text limits"
  ;;

  let text (t : t) = t.text
  let ranges (t : t) = t.ranges
end

module Expert = struct
  module Wire = Wire

  let caller_to_wire (value : Caller_generation.t) = value
  let caller_of_wire = Caller_generation.of_int64

  let request_id_of_wire value : Request_id.t Or_error.t =
    if Int64.(value > 0L)
    then Ok value
    else Or_error.error_string "invalid assistance request"
  ;;

  let request_id_to_wire (value : Request_id.t) = value

  let view_generation_of_wire value : View_generation.t Or_error.t =
    if Int64.(value > 0L)
    then Ok value
    else Or_error.error_string "invalid editor view generation"
  ;;

  let view_generation_to_wire (value : View_generation.t) = value

  let context_of_wire
        ({ revision; selection; composition; focused; available } as wire :
          Wire.Context.t)
    =
    if not (Wire.Context.valid wire)
    then Or_error.error_string "invalid editor assistance context"
    else (
      let selection_of_wire ({ anchor; head } : Gpuio_protocol.Editor_wire.Selection.t) =
        Text_input.Selection.create
          ~anchor:(Int64.to_int_exn anchor)
          ~head:(Int64.to_int_exn head)
      in
      let open Or_error.Let_syntax in
      let%map revision = Text_input.Revision.of_int64 revision
      and selection = selection_of_wire selection
      and composition =
        match composition with
        | None -> Ok None
        | Some range -> Or_error.map (selection_of_wire range) ~f:Option.some
      in
      { Context.revision; selection; composition; focused; available })
  ;;

  let trigger_of_wire trigger = trigger
  let reply_to_wire (reply : Reply.t) = reply
end
