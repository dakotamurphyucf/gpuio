open Core
module Wire = Gpuio_protocol.Editor_document_wire.Assistance.Information

module Hover = struct
  type t =
    | Plain of string
    | Styled of Gpuio_protocol.Text_content_wire.t

  let max_text_bytes = Wire.max_hover_bytes
  let max_styled_text_bytes = Wire.max_styled_hover_bytes
  let max_spans = Wire.max_hover_spans

  let create ~text =
    if Wire.valid_hover text
    then Ok (Plain text)
    else Or_error.error_string "invalid editor hover text"
  ;;

  let create_styled content ~theme =
    if
      (not (Wire.valid_text ~max_bytes:max_styled_text_bytes (Text_content.text content)))
      || List.length (Text_content.spans content) > max_spans
    then Or_error.error_string "invalid editor hover text or foreground span count"
    else
      Text_content.Expert.to_wire content ~theme
      |> Result.map ~f:(fun content -> Styled content)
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
    | Hover (Plain text) -> Wire.Hover text
    | Hover (Styled content) -> Wire.Styled_hover content
    | Signature_help signatures -> Wire.Signature_help signatures
  ;;
end
