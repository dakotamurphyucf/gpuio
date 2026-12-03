open Core
module App = Gpuio_eio.App
module B = Bonsai.Cont
module Document = Gpuio_eio.Editor_document
module Info = Gpuio.Editor_information
module E = Bonsai.Effect
module Scope = Gpuio_eio.Scope
module View = Gpuio_bonsai.View

let source = "let result = convert(temperature, offset)\nlet offset = 2\n"
let argument_start = String.length "let result = convert("
let offset_start = argument_start + String.length "temperature, "
let await = Retained_document_test.await_effect
let ok = Retained_document_test.document

let range start end_ =
  Gpuio.Editor_assistance.Range.create ~byte_start:start ~byte_end:end_ |> Or_error.ok_exn
;;

let hover ~start ~name ~text pointer =
  let stop = start + String.length name in
  Option.some_if
    (start <= pointer && pointer < stop)
    ( Gpuio.Editor_anchor.Target.Range (range start stop)
    , Info.Hover (Info.Hover.create ~text |> Or_error.ok_exn) )
;;

let hover_at pointer =
  match
    hover
      ~start:argument_start
      ~name:"temperature"
      ~text:"Temperature in degrees Celsius."
      pointer
  with
  | Some _ as result -> result
  | None ->
    hover
      ~start:offset_start
      ~name:"offset"
      ~text:"Calibration offset in degrees."
      pointer
;;

let signature =
  let parameter byte_start byte_end =
    Info.Parameter.create ~byte_start ~byte_end |> Or_error.ok_exn
  in
  Info.Signature.create
    ~label:"convert(temperature, offset)"
    ~parameters:[ parameter 8 19; parameter 21 27 ]
    ~documentation:"Converts a temperature with a calibration offset."
    ()
  |> Or_error.ok_exn
;;

let signatures_at caret =
  let active_parameter = if caret < offset_start then 0 else 1 in
  let value =
    Info.Signatures.create
      ~signatures:[ signature ]
      ~active_signature:0
      ~active_parameter
      ()
    |> Or_error.ok_exn
  in
  Gpuio.Editor_anchor.Target.Caret, Info.Signature_help value
;;

let serve clock owner =
  let rec await_placement () =
    let view = await (ok (Document.Changes.resnapshot owner)) in
    if Option.is_none (Retained_document_test.attachment view)
    then (
      Eio.Time.Mono.sleep clock 0.02;
      await_placement ())
  in
  Eio.Time.Timeout.run_exn (Eio.Time.Timeout.seconds clock 5.) await_placement;
  await (ok (Document.Assistance.configure owner (Enabled None)));
  print_endline "GPUIO_INFORMATION_READY";
  let rec loop () =
    match Document.Assistance.await owner with
    | Error (Closed | Stale_view) -> ()
    | Error error -> raise_s [%sexp (error : Document.Error.t)]
    | Ok request ->
      let context = Document.Assistance.Request.context request in
      if Option.is_some (Gpuio.Editor_assistance.Context.composition context)
      then print_endline "GPUIO_INFORMATION_MARKED";
      let caret_byte = Gpuio.Editor_assistance.Context.caret_byte context in
      let result =
        match Document.Assistance.Request.trigger request with
        | At_pointer byte -> hover_at byte
        | Explicit -> Some (signatures_at caret_byte)
        | Initial
        | Source_changed
        | Selection_changed
        | Eligibility_changed
        | Pointer_left -> None
      in
      Option.iter result ~f:(fun (anchor, information) ->
        print_endline "GPUIO_INFORMATION_REQUEST";
        Eio.Time.Mono.sleep clock 0.3;
        match
          await
            (Document.Information.present owner ~if_current:request ~anchor information)
        with
        | Ok _ -> print_endline "GPUIO_INFORMATION_PRESENTED"
        | Error error ->
          printf
            "GPUIO_INFORMATION_REFUSED %s\n%!"
            (Sexp.to_string_mach (Document.Error.sexp_of_t error)));
      loop ()
  in
  loop ()
;;

let command ~id ~label ~key on_invoke =
  let shortcut =
    Gpuio.Shortcut.create ~key ~modifiers:[ Primary; Shift ] ~priority:Override ()
    |> Or_error.ok_exn
  in
  Gpuio.Command.create
    ~id:(Gpuio.Command.Id.of_string id |> Or_error.ok_exn)
    ~label
    ~shortcuts:[ shortcut ]
    ~on_invoke
    ()
  |> Or_error.ok_exn
;;

let run () =
  App.run (fun env app ->
    let clock = Eio.Stdenv.mono_clock env in
    let opened = B.Expert.Var.create None in
    let configuration =
      Gpuio.Text_input.Config.create
        ~mode:Source_code
        ~label:"Information source"
        ~auto_focus:true
        ()
      |> Or_error.ok_exn
    in
    let component window graph =
      let open B.Let_syntax in
      B.Edge.lifecycle
        ~on_activate:
          (B.return
             (let open E.Let_syntax in
              let%bind owner =
                ok (Retained_document_test.open_document app "information-example" source)
              in
              E.of_thunk (fun () ->
                B.Expert.Var.set opened (Some owner);
                ignore
                  (Scope.start
                     (App.Window.scope window)
                     ~f:(fun () -> serve clock owner)
                     ~on_result:(fun result ->
                       E.of_thunk (fun () -> Or_error.ok_exn result))
                   |> Or_error.ok_exn
                   : Scope.Task.t))))
        graph;
      match%sub B.Expert.Var.value opened with
      | None -> B.return (View.text "Opening source")
      | Some owner ->
        let editor =
          Document.View.create
            window
            ~document:owner
            ~config:(B.return configuration)
            graph
        in
        let%arr owner = owner
        and editor = editor in
        let commands =
          Gpuio.Command.Registry.create
            [ command ~id:"information.hover" ~label:"Request hover" ~key:"h" (fun () ->
                E.map (Document.Assistance.trigger_at_pointer owner) ~f:(function
                  | Ok () -> ()
                  | Error error ->
                    printf
                      "GPUIO_INFORMATION_POINTER_REFUSED %s\n%!"
                      (Sexp.to_string_mach (Document.Error.sexp_of_t error))))
            ; command
                ~id:"information.signature"
                ~label:"Request signature"
                ~key:"s"
                (fun () -> ok (Document.Assistance.trigger owner))
            ]
          |> Or_error.ok_exn
        in
        let open Gpuio.Style.Property in
        let px = Gpuio.Length.px_exn in
        let style = Gpuio.Style.create_exn in
        let rgb = Gpuio.Color.rgb_exn in
        let fill color = Background (Gpuio.Background.solid (rgb color)) in
        View.command_scope
          ~commands
          ~style:
            (style
               [ Width (Gpuio.Length.percent_exn 100.)
               ; Height (Gpuio.Length.percent_exn 100.)
               ; fill 0x1e2431
               ; Foreground (rgb 0xe2e4ed)
               ])
          [ View.column
              ~style:(style [ Padding (px 12.); Gap (px 6.) ])
              [ View.text "Hover · Command–Shift–H    Signature · Command–Shift–S"
              ; Document.View.view
                  ~style:
                    (style
                       [ Width (px 510.)
                       ; Height (px 185.)
                       ; fill 0x161820
                       ; Foreground (rgb 0xe2e4ed)
                       ])
                  (Or_error.ok_exn editor)
              ]
          ]
    in
    App.open_window
      app
      ~title:"GPUIO retained information"
      ~width:538.
      ~height:290.
      component
    |> Or_error.ok_exn
    |> ignore)
;;
