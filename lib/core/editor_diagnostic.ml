open Core
module Wire = Gpuio_protocol.Editor_document_wire.Assistance.Diagnostic
module Severity = Wire.Severity

module Entry = struct
  type t =
    { severity : Severity.t
    ; range : Editor_assistance.Range.t
    ; message : string
    }
  [@@deriving equal]

  let max_message_bytes = Wire.max_message_bytes

  let to_wire t : Wire.t =
    { severity = t.severity
    ; range =
        { start = Int64.of_int (Editor_assistance.Range.byte_start t.range)
        ; end_ = Int64.of_int (Editor_assistance.Range.byte_end t.range)
        }
    ; message = t.message
    }
  ;;

  let create ~severity ~range ~message =
    let entry = { severity; range; message } in
    if Wire.valid_entry (to_wire entry)
    then Ok entry
    else Or_error.error_string "invalid editor diagnostic message or source range"
  ;;

  let severity t = t.severity
  let range t = t.range
  let message t = t.message
end

module Batch = struct
  type t = Entry.t list [@@deriving equal]

  let max_entries = Wire.max_entries
  let max_message_bytes = Wire.max_batch_bytes
  let empty = []
  let entries t = t

  let create entries =
    if
      List.length entries <= max_entries
      && List.sum
           (module Int)
           entries
           ~f:(fun entry -> String.length (Entry.message entry))
         <= max_message_bytes
    then Ok entries
    else
      Or_error.error_string "editor diagnostic batch exceeds its entry or message budget"
  ;;
end

module Expert = struct
  module Wire = Wire

  let batch_to_wire entries = List.map entries ~f:Entry.to_wire
end
