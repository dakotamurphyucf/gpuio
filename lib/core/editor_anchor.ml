open Core
module Wire = Gpuio_protocol.Editor_document_wire.Anchor

module Target = struct
  type t =
    | Caret
    | Range of Editor_assistance.Range.t
  [@@deriving equal, sexp_of]
end

module Unavailable = Wire.Unavailable

type t =
  | Visible of
      { range : Editor_assistance.Range.t
      ; geometry : Editor_geometry.t
      }
  | Unavailable of Unavailable.t
[@@deriving equal, sexp_of]

module Expert = struct
  module Wire = Wire

  let target_to_wire (target : Target.t) : Wire.Target.t =
    match target with
    | Caret -> Caret
    | Range range ->
      Range
        { start = Int64.of_int (Editor_assistance.Range.byte_start range)
        ; end_ = Int64.of_int (Editor_assistance.Range.byte_end range)
        }
  ;;

  let of_wire ~query observation =
    if not (Wire.Observation.valid_for query observation)
    then Or_error.error_string "invalid retained editor anchor"
    else (
      match observation with
      | Unavailable reason -> Ok (Unavailable reason)
      | Visible (range, geometry) ->
        let open Or_error.Let_syntax in
        let%map range =
          Editor_assistance.Range.create
            ~byte_start:(Int64.to_int_exn range.start)
            ~byte_end:(Int64.to_int_exn range.end_)
        and geometry = Editor_geometry.Expert.of_wire geometry in
        Visible { range; geometry })
  ;;
end
