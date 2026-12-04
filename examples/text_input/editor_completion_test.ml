open Core
module App = Gpuio_eio.App
module B = Bonsai.Cont
module Document = Gpuio_eio.Editor_document
module Value = Gpuio.Editor_completion
module E = Bonsai.Effect
module Scope = Gpuio_eio.Scope
module View = Gpuio_bonsai.View

let prefix = "let λ = "
let source = prefix ^ "c\nlet next = λ\n"
let await = Retained_document_test.await_effect
let ok = Retained_document_test.document

let batch =
  let byte_start = String.length prefix in
  let candidate ~label replacement =
    let next = byte_start + String.length replacement in
    let selection =
      Gpuio.Text_input.Selection.create ~anchor:next ~head:next |> Or_error.ok_exn
    in
    let edit =
      Gpuio.Editor_document.Edit.create
        ~byte_start
        ~byte_end:(byte_start + 1)
        ~replacement:
          (Gpuio.Editor_document.Contents.of_string replacement |> Or_error.ok_exn)
      |> Or_error.ok_exn
    in
    Value.Candidate.create ~label ~edit ~selection |> Or_error.ok_exn
  in
  Value.Batch.create
    [ candidate ~label:"constant" "constant"; candidate ~label:"café" "café" ]
  |> Or_error.ok_exn
;;

(* Building the example also checks the original public module signature. *)
module Caret_completion : sig
  val present
    :  Document.t
    -> if_current:Document.Assistance.Request.t
    -> Value.Batch.t
    -> (Document.Completion.Offer.t, Document.Error.t) result E.t
end =
  Document.Completion

let serve clock owner ~with_strip =
  let present =
    if with_strip
    then Document.Completion.present_with_placement owner ~placement:Caret_or_editor_strip
    else Caret_completion.present owner
  in
  let rec await_placement () =
    let view = await (ok (Document.Changes.resnapshot owner)) in
    if Option.is_none (Retained_document_test.attachment view)
    then (
      Eio.Time.Mono.sleep clock 0.02;
      await_placement ())
  in
  Eio.Time.Timeout.run_exn (Eio.Time.Timeout.seconds clock 5.) await_placement;
  await (ok (Document.Assistance.configure owner (Enabled None)));
  print_endline "GPUIO_COMPLETION_READY";
  let rec loop () =
    match Document.Assistance.await owner with
    | Error (Closed | Stale_view) -> ()
    | Error error -> raise_s [%sexp (error : Document.Error.t)]
    | Ok request ->
      let context = Document.Assistance.Request.context request in
      if Option.is_some (Gpuio.Editor_assistance.Context.composition context)
      then print_endline "GPUIO_COMPLETION_MARKED";
      (match Document.Assistance.Request.trigger request with
       | Explicit ->
         print_endline "GPUIO_COMPLETION_REQUEST";
         Eio.Time.Mono.sleep clock 0.35;
         let result = await (present ~if_current:request batch) in
         (match result with
          | Ok _ -> print_endline "GPUIO_COMPLETION_PRESENTED"
          | Error error ->
            printf
              "GPUIO_COMPLETION_REFUSED %s\n%!"
              (Sexp.to_string_mach (Document.Error.sexp_of_t error)))
       | Initial
       | Source_changed
       | Selection_changed
       | Eligibility_changed
       | At_pointer _
       | Pointer_left -> ());
      loop ()
  in
  loop ()
;;

let run ~with_strip () =
  App.run (fun env app ->
    let clock = Eio.Stdenv.mono_clock env in
    let opened = B.Expert.Var.create None in
    let source =
      if with_strip
      then source ^ String.concat (List.init 32 ~f:(fun _ -> "(* scroll witness *)\n"))
      else source
    in
    let configuration =
      Gpuio.Text_input.Config.create
        ~mode:Source_code
        ~label:"Completion source"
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
                ok (Retained_document_test.open_document app "completion-example" source)
              in
              E.of_thunk (fun () ->
                B.Expert.Var.set opened (Some owner);
                ignore
                  (Scope.start
                     (App.Window.scope window)
                     ~f:(fun () -> serve clock owner ~with_strip)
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
        let shortcut =
          Gpuio.Shortcut.create
            ~key:"j"
            ~modifiers:[ Primary; Shift ]
            ~priority:Override
            ()
          |> Or_error.ok_exn
        in
        let command =
          Gpuio.Command.create
            ~id:
              (Gpuio.Command.Id.of_string "completion-example.trigger" |> Or_error.ok_exn)
            ~label:"Request completion"
            ~shortcuts:[ shortcut ]
            ~on_invoke:(fun () -> ok (Document.Assistance.trigger owner))
            ()
          |> Or_error.ok_exn
        in
        let commands = Gpuio.Command.Registry.create [ command ] |> Or_error.ok_exn in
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
              [ View.text "Request completion · Command–Shift–J"
              ; Document.View.view
                  ~style:
                    (style
                       [ Width (px 430.)
                       ; Height (px 200.)
                       ; fill 0x161820
                       ; Foreground (rgb 0xe2e4ed)
                       ])
                  (Or_error.ok_exn editor)
              ]
          ]
    in
    App.open_window
      app
      ~title:"GPUIO retained completion"
      ~width:458.
      ~height:285.
      component
    |> Or_error.ok_exn
    |> ignore)
;;
