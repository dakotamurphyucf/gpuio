open Core
module Wire = Gpuio_protocol.Editor_document_wire.Assistance.Completion

module Candidate = struct
  type t = Wire.Described.t

  let max_label_bytes = Wire.max_label_bytes
  let max_detail_bytes = Wire.Described.max_detail_bytes
  let max_replacement_bytes = Wire.max_replacement_bytes

  let make ~label ~detail ~edit ~selection =
    let described : t =
      { candidate =
          { label
          ; edit = Editor_document.Expert.edit_to_wire edit
          ; selection = Editor_document.Expert.selection_to_wire selection
          }
      ; detail
      }
    in
    if Wire.Described.valid described
    then Ok described
    else
      Or_error.error_string
        "invalid editor completion label, detail, replacement or selection"
  ;;

  let create ~label ~edit ~selection = make ~label ~detail:None ~edit ~selection

  let create_with_detail ~label ~detail ~edit ~selection =
    make ~label ~detail:(Some detail) ~edit ~selection
  ;;
end

module Batch = struct
  type t = Candidate.t list

  let max_candidates = Wire.max_candidates
  let max_payload_bytes = Wire.max_payload_bytes

  let create candidates =
    if Wire.Described.valid_batch candidates
    then Ok candidates
    else
      Or_error.error_string
        "editor completion batch must fit its candidate and byte budgets"
  ;;
end

module Expert = struct
  module Wire = Wire

  let to_wire (batch : Batch.t) = List.map batch ~f:(fun described -> described.candidate)

  let to_described_wire (batch : Batch.t) =
    Option.some_if
      (List.exists batch ~f:(fun described -> Option.is_some described.detail))
      batch
  ;;
end
