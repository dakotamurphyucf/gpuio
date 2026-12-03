open Core
module App = Gpuio_eio.App
module B = Bonsai.Cont
module Document = Gpuio_eio.Editor_document
module Diagnostic = Gpuio.Editor_diagnostic
module E = Bonsai.Effect
module Scope = Gpuio_eio.Scope
module View = Gpuio_bonsai.View

let source = "let λ = validate ()\nlet result = λ\n"
let await = Retained_document_test.await_effect
let ok = Retained_document_test.document
let px = Gpuio.Length.px_exn
let style = Gpuio.Style.create_exn
let rgb = Gpuio.Color.rgb_exn

let batch =
  let entry severity ~from ~until message =
    let range =
      Gpuio.Editor_assistance.Range.create ~byte_start:from ~byte_end:until
      |> Or_error.ok_exn
    in
    Diagnostic.Entry.create ~severity ~range ~message |> Or_error.ok_exn
  in
  Diagnostic.Batch.create
    [ entry Warning ~from:4 ~until:20 "Check this expression."
    ; entry Error ~from:9 ~until:17 "The validation result needs handling."
    ; entry Info ~from:21 ~until:21 "An annotation can be added at this point."
    ]
  |> Or_error.ok_exn
;;

let command ?text_input ~id ~label ~key ~modifiers ~enabled on_invoke =
  let shortcut =
    Gpuio.Shortcut.create ~key ~modifiers ?text_input ~priority:Override ()
    |> Or_error.ok_exn
  in
  Gpuio.Command.create
    ~id:(Gpuio.Command.Id.of_string id |> Or_error.ok_exn)
    ~label
    ~shortcuts:[ shortcut ]
    ~enabled
    ~on_invoke
    ()
  |> Or_error.ok_exn
;;

let card ~width ~height (entry, geometry) =
  let open Gpuio.Style.Property in
  let module Geometry = Gpuio.Editor_geometry in
  let margin = 8. in
  let card_width = Float.min 270. (Float.max 1. (width -. (2. *. margin))) in
  let left =
    Float.max margin (Float.min (Geometry.x geometry) (width -. card_width -. margin))
  in
  let below = Geometry.y geometry +. Geometry.height geometry +. 6. in
  let top = if Float.(below + 71. > height) then Geometry.y geometry -. 77. else below in
  View.column
    ~style:
      (style
         [ Position Absolute
         ; Left (px left)
         ; Top (px (Float.max margin top))
         ; Width (px card_width)
         ; Padding (px 10.)
         ; Gap (px 3.)
         ; Radius 6.
         ; Background (Gpuio.Background.solid (rgb 0x242b3a))
         ; Foreground (rgb 0xf1f3f8)
         ; Pointer_events false
         ; Pointer_occlusion None
         ])
    [ View.text "Diagnostic"; View.text (Diagnostic.Entry.message entry) ]
;;

let run () =
  App.run (fun env app ->
    let clock = Eio.Stdenv.mono_clock env in
    let opened = B.Expert.Var.create None in
    let detail = B.Expert.Var.create None in
    let visible = B.Expert.Var.create None in
    let observer = ref None in
    let epoch = ref 0 in
    let cancel () =
      Int.incr epoch;
      Option.iter !observer ~f:Scope.Task.cancel;
      observer := None;
      B.Expert.Var.set visible None
    in
    let scope_start window ~f ~on_result =
      Scope.start (App.Window.scope window) ~f ~on_result |> Or_error.ok_exn
    in
    let configure owner =
      let rec mounted () =
        let view = await (ok (Document.Changes.resnapshot owner)) in
        if Option.is_none (Retained_document_test.attachment view)
        then (
          Eio.Time.Mono.sleep clock 0.02;
          mounted ())
      in
      Eio.Time.Timeout.run_exn (Eio.Time.Timeout.seconds clock 5.) (fun () ->
        mounted ();
        await (ok (Document.Assistance.configure owner (Enabled None)));
        let request =
          Document.Assistance.await owner
          |> Result.map_error ~f:(fun error ->
            Sexp.to_string_hum (Document.Error.sexp_of_t error))
          |> Result.ok_or_failwith
        in
        let details =
          await (ok (Document.Diagnostics.replace owner ~if_current:request batch))
        in
        List.last_exn details)
    in
    let component window graph =
      let open B.Let_syntax in
      B.Edge.lifecycle
        ~on_activate:
          (B.return
             (let open E.Let_syntax in
              let%bind owner =
                ok (Retained_document_test.open_document app "diagnostic-example" source)
              in
              E.of_thunk (fun () ->
                B.Expert.Var.set opened (Some owner);
                ignore
                  (scope_start
                     window
                     ~f:(fun () -> configure owner)
                     ~on_result:(fun result ->
                       E.of_thunk (fun () ->
                         B.Expert.Var.set detail (Some (Or_error.ok_exn result));
                         print_endline "GPUIO_DIAGNOSTIC_READY"))))))
        graph;
      match%sub B.Expert.Var.value opened with
      | None -> B.return (View.text "Opening source")
      | Some owner ->
        let configuration =
          Gpuio.Text_input.Config.create
            ~mode:Source_code
            ~label:"Diagnostic source"
            ~auto_focus:true
            ()
          |> Or_error.ok_exn
          |> B.return
        in
        let editor =
          Document.View.create window ~document:owner ~config:configuration graph
        in
        let%arr owner = owner
        and editor = editor
        and point = B.Expert.Var.value detail
        and shown = B.Expert.Var.value visible in
        let inspect () =
          E.of_thunk (fun () ->
            cancel ();
            Option.iter point ~f:(fun entry ->
              let current = !epoch in
              let present next =
                E.Expert.handle
                  (E.of_thunk (fun () ->
                     if !epoch = current
                     then (
                       let shown =
                         match next with
                         | Ok observation ->
                           (match Document.Anchor.Observation.value observation with
                            | Visible { geometry; _ } ->
                              Some (Document.Diagnostics.Detail.entry entry, geometry)
                            | Unavailable _ -> None)
                         | Error _ -> None
                       in
                       B.Expert.Var.set visible shown;
                       if Option.is_some shown
                       then print_endline "GPUIO_DIAGNOSTIC_VISIBLE")))
              in
              let rec observe = function
                | Error _ as terminal -> present terminal
                | Ok observation as next ->
                  (match Document.Anchor.Observation.value observation with
                   | Unavailable _ -> present next
                   | Visible _ ->
                     present next;
                     observe (Document.Anchor.await_change owner ~after:observation))
              in
              observer
              := Some
                   (scope_start
                      window
                      ~f:(fun () ->
                        observe (await (Document.Diagnostics.Detail.read_anchor entry)))
                      ~on_result:(fun result ->
                        E.of_thunk (fun () ->
                          Or_error.ok_exn result;
                          if !epoch = current
                          then (
                            B.Expert.Var.set visible None;
                            print_endline "GPUIO_DIAGNOSTIC_RETIRED"))))))
        in
        let dismiss () =
          E.of_thunk (fun () ->
            cancel ();
            print_endline "GPUIO_DIAGNOSTIC_DISMISSED")
        in
        let commands =
          [ command
              ~id:"diagnostic-example.inspect"
              ~label:"Inspect diagnostic"
              ~key:"d"
              ~modifiers:[ Primary; Shift ]
              ~enabled:(Option.is_some point)
              inspect
          ; command
              ~id:"diagnostic-example.dismiss"
              ~label:"Dismiss diagnostic"
              ~key:"escape"
              ~modifiers:[]
              ~text_input:Always
              ~enabled:(Option.is_some shown)
              dismiss
          ]
        in
        let commands = Gpuio.Command.Registry.create commands |> Or_error.ok_exn in
        let width, height =
          match App.Window.snapshot window with
          | Some snapshot -> snapshot.content_width, snapshot.content_height
          | None -> 458., 275.
        in
        let open Gpuio.Style.Property in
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
              ~style:(style [ Padding (px 12.); Gap (px 6.); Position Relative ])
              ([ View.text "Diagnostic details · Command–Shift–D"
               ; Document.View.view
                   ~style:
                     (style
                        [ Width (px 430.)
                        ; Height (px 188.)
                        ; fill 0x161820
                        ; Foreground (rgb 0xe2e4ed)
                        ])
                   (Or_error.ok_exn editor)
               ]
               @ Option.to_list (Option.map shown ~f:(card ~width ~height)))
          ]
    in
    App.open_window
      app
      ~title:"GPUIO retained diagnostics"
      ~width:458.
      ~height:275.
      component
    |> Or_error.ok_exn
    |> ignore)
;;
