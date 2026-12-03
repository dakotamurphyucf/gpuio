open Core
module Wire = Gpuio_protocol.Editor_document_wire.Assistance.Information

module Hover = struct
  type t = string

  let max_text_bytes = Wire.max_hover_bytes

  let create ~text =
    if Wire.valid_hover text
    then Ok text
    else Or_error.error_string "invalid editor hover text"
  ;;
end

module Parameter = struct
  type t = Wire.Parameter.t

  let create ~byte_start ~byte_end =
    let range : t = { start = byte_start; end_ = byte_end } in
    if Wire.Parameter.valid range
    then Ok range
    else Or_error.error_string "invalid parameter label byte range"
  ;;
end

module Signature = struct
  type t = Wire.Signature.t

  let max_label_bytes = Wire.max_label_bytes
  let max_documentation_bytes = Wire.max_documentation_bytes
  let max_parameters = Wire.max_parameters

  let create ~label ~parameters ?documentation () =
    let signature : t = { label; parameters; documentation } in
    if Wire.Signature.valid signature
    then Ok signature
    else
      Or_error.error_string "invalid signature label, parameter ranges or documentation"
  ;;
end

module Signatures = struct
  type t = Wire.Signatures.t

  let max_signatures = Wire.max_signatures
  let max_payload_bytes = Wire.max_payload_bytes

  let create ~signatures ~active_signature ?active_parameter () =
    let batch : t = { signatures; active_signature; active_parameter } in
    if Wire.Signatures.valid batch
    then Ok batch
    else Or_error.error_string "invalid signature help size or active selection"
  ;;
end

type t =
  | Hover of Hover.t
  | Signature_help of Signatures.t

module Expert = struct
  module Wire = Wire

  let to_wire = function
    | Hover text -> Wire.Hover text
    | Signature_help signatures -> Wire.Signature_help signatures
  ;;
end
