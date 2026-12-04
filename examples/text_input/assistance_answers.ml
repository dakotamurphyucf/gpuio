open Core
module Document = Gpuio.Editor_document
module Range = Gpuio.Editor_assistance.Range
module Diagnostic = Gpuio.Editor_diagnostic
module Completion = Gpuio.Editor_completion
module Information = Gpuio.Editor_information
module Navigation = Gpuio.Editor_navigation

let ok = Or_error.ok_exn
let header = "<prompt λ>\r\n<script>\r\n"
let script = "let result = convert(c, offset)\r\n"
let source = header ^ script ^ "</script>\r\n"
let replacement = "café"
let destination_prefix = String.concat (List.init 22 ~f:(fun _ -> "(* context *)\r\n"))

let destination =
  destination_prefix ^ "let convert = fun temperature offset -> temperature + offset\r\n"
;;

let destination_id = Navigation.Source_id.of_string "captured-helper" |> ok
let range start end_ = Range.create ~byte_start:start ~byte_end:end_ |> ok

let original_span token =
  let embedded_byte = String.substr_index_exn script ~pattern:token in
  let start = String.length header + embedded_byte in
  range start (start + String.length token)
;;

let argument =
  let c = original_span "(c," in
  Range.byte_start c + 1
;;

let offset = original_span "offset"

let diagnostics =
  let entry severity range message =
    Diagnostic.Entry.create ~range ~severity ~message |> ok
  in
  Diagnostic.Batch.create
    [ entry Error (range argument (argument + 1)) "Complete the first argument"
    ; entry Warning offset "Offset is expressed in degrees"
    ; entry Info (range (argument + 1) (argument + 1)) "Argument boundary"
    ]
  |> ok
;;

let completion_batch ~describe =
  let candidate ~detail label =
    let replacement = Document.Contents.of_string label |> ok in
    let edit =
      Document.Edit.create ~byte_start:argument ~byte_end:(argument + 1) ~replacement
      |> ok
    in
    let head = argument + String.length label in
    let selection = Gpuio.Text_input.Selection.create ~anchor:head ~head |> ok in
    (if describe
     then Completion.Candidate.create_with_detail ~label ~detail ~edit ~selection
     else Completion.Candidate.create ~label ~edit ~selection)
    |> ok
  in
  Completion.Batch.create
    [ candidate
        "constant"
        ~detail:"A long captured declaration detail that leaves the identifier visible"
    ; candidate replacement ~detail:"Captured declaration"
    ]
  |> ok
;;

let plain_completions = completion_batch ~describe:false
let completions = completion_batch ~describe:true

let hover byte =
  Option.some_if
    (Range.byte_start offset <= byte && byte < Range.byte_end offset)
    ( Gpuio.Editor_anchor.Target.Range offset
    , Information.Hover
        (Information.Hover.create ~text:"Calibration offset in degrees." |> ok) )
;;

let signature caret =
  let parameter byte_start byte_end =
    Information.Parameter.create ~byte_start ~byte_end |> ok
  in
  let signature =
    Information.Signature.create
      ~label:"convert(temperature, offset)"
      ~parameters:[ parameter 8 19; parameter 21 27 ]
      ~documentation:"Converts a temperature with a calibration offset."
      ()
    |> ok
  in
  let active_parameter = if caret < Range.byte_start offset then 0 else 1 in
  let signatures =
    Information.Signatures.create
      ~signatures:[ signature ]
      ~active_signature:0
      ~active_parameter
      ()
    |> ok
  in
  Information.Signature_help signatures
;;

let definition =
  let start = String.length destination_prefix + String.length "let " in
  let location =
    Navigation.Location.create ~source:destination_id ~range:(range start (start + 7))
  in
  Navigation.Choices.create ~kind:Definition [ location ]
  |> ok
  |> Navigation.Choices.items
  |> List.hd_exn
;;
