open Core
module Wire = Gpuio_protocol.Editor_document_wire.Assistance.Completion

module Candidate = struct
  type t = Wire.t

  let max_label_bytes = Wire.max_label_bytes
  let max_replacement_bytes = Wire.max_replacement_bytes

  let create ~label ~edit ~selection =
    let candidate : t =
      { label
      ; edit = Editor_document.Expert.edit_to_wire edit
      ; selection = Editor_document.Expert.selection_to_wire selection
      }
    in
    if Wire.valid candidate
    then Ok candidate
    else Or_error.error_string "invalid editor completion label, replacement or selection"
  ;;
end

module Batch = struct
  type t = Candidate.t list

  let max_candidates = Wire.max_candidates
  let max_payload_bytes = Wire.max_payload_bytes

  let create candidates =
    if Wire.valid_batch candidates
    then Ok candidates
    else
      Or_error.error_string
        "editor completion batch must fit its candidate and byte budgets"
  ;;
end

module Expert = struct
  module Wire = Wire

  let to_wire (batch : Batch.t) = batch
end
