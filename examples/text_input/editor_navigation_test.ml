open Core
module App = Gpuio_eio.App
module B = Bonsai.Cont
module Document = Gpuio_eio.Editor_document
module Scope = Gpuio_eio.Scope
module E = Bonsai.Effect
module View = Gpuio_bonsai.View
module Navigation = Gpuio.Editor_navigation
module Intent = Document.Navigation_intent
module Destination = Intent.Destination
module Range = Gpuio.Editor_assistance.Range
module Context = Gpuio.Editor_assistance.Context
module Fixture = Retained_document_test

let origin_source = "let result = target(7)\n"
let prefix = String.concat (List.init 24 ~f:(fun _ -> "let spacer = ()\n"))
let definition = "let target = 43\n"
let target_source = prefix ^ definition ^ "let λ = target\n"
let pasted_suffix = "(* a newer target revision *)\n"
let origin_name = "navigation-origin"
let target_name = "navigation-target"
let opaque_id value = Navigation.Source_id.of_string value |> Or_error.ok_exn
let target_id = opaque_id "fixture-source-7"
let missing_id = opaque_id "fixture-source-9"
let other_id = opaque_id "fixture-source-2"
let await = Fixture.await_effect
let run request = await (Fixture.document request)
let read owner = run (Document.read owner)

let location source start =
  let range = Range.create ~byte_start:start ~byte_end:(start + 6) |> Or_error.ok_exn in
  Navigation.Location.create ~source ~range
;;

let definition_choice, missing_choice, reference_choice =
  let choices kind locations =
    Navigation.Choices.create ~kind locations
    |> Or_error.ok_exn
    |> Navigation.Choices.items
  in
  match
    ( choices
        Definition
        [ location target_id (String.length prefix + 4); location missing_id 0 ]
    , choices
        Reference
        [ location target_id (String.length (prefix ^ definition ^ "let λ = ")) ] )
  with
  | [ definition; missing ], [ reference ] -> definition, missing, reference
  | _ -> assert false
;;

let check_binding_error actual expected =
  match actual with
  | Error error when Destination.equal_unavailable error expected -> ()
  | Error error ->
    raise_s [%sexp "Unexpected resolution failure", (error : Destination.unavailable)]
  | Ok _ -> failwith "Unexpected successful resolution"
;;

let bind intent resolution =
  match Destination.bind intent resolution with
  | Ok destination -> destination
  | Error error ->
    raise_s [%sexp "Could not bind destination", (error : Destination.unavailable)]
;;

let mounted ~clock owner ~expected =
  let rec observe () =
    let snapshot = read owner in
    if Bool.equal (Option.is_some (Fixture.attachment snapshot)) expected
    then snapshot
    else (
      Eio.Time.Mono.sleep clock 0.02;
      observe ())
  in
  Eio.Time.Timeout.run_exn (Eio.Time.Timeout.seconds clock 5.) observe
;;

let next_request ~clock origin =
  let rec focused () =
    run (Document.Assistance.trigger origin);
    let result = Document.Assistance.await origin in
    match result with
    | Ok request when Context.focused (Document.Assistance.Request.context request) ->
      request
    | Ok _ ->
      Eio.Time.Mono.sleep clock 0.02;
      focused ()
    | Error error -> raise_s [%sexp (error : Document.Error.t)]
  in
  Eio.Time.Timeout.run_exn (Eio.Time.Timeout.seconds clock 5.) focused
;;

let check_selection captured choice =
  let range = Navigation.Choice.location choice |> Navigation.Location.range in
  let expected =
    Fixture.selection ~anchor:(Range.byte_start range) ~head:(Range.byte_end range)
  in
  let actual = Gpuio.Editor_document.Snapshot.selection (Fixture.snapshot captured) in
  assert (Gpuio.Text_input.Selection.equal actual expected)
;;

let exercise app ~clock ~origin ~target ~mount_target =
  let before = mounted ~clock origin ~expected:true in
  let original_attachment = Fixture.attachment before in
  run (Document.Assistance.configure origin (Enabled None));
  let next () = next_request ~clock origin in
  let refused command error = Fixture.expect_edit_error (await command) error in
  let request = next () in
  let moved = Fixture.selection ~anchor:2 ~head:2 in
  ignore
    (run (Document.navigate origin ~if_current:before Select ~selection:moved)
     : Document.Snapshot.t);
  refused (Intent.admit origin ~if_current:request reference_choice) Stale_request;
  let old_revision = next () in
  let revise ~if_current ~byte_start ~byte_end replacement =
    let edits = Fixture.batch [ Fixture.edit ~byte_start ~byte_end replacement ] in
    run (Document.apply_edits origin ~if_current ~edits ~selection:moved)
  in
  let length = String.length origin_source in
  let temporarily_edited =
    revise ~if_current:(read origin) ~byte_start:length ~byte_end:length " "
  in
  refused (Intent.admit origin ~if_current:old_revision reference_choice) Stale_request;
  ignore
    (revise ~if_current:temporarily_edited ~byte_start:length ~byte_end:(length + 1) ""
     : Document.Snapshot.t);
  let as_source source document if_current : Destination.resolution =
    Resolved { source; document; if_current }
  in
  let activate intent =
    let source =
      Navigation.Choice.location (Intent.choice intent) |> Navigation.Location.source
    in
    if Navigation.Source_id.equal source target_id
    then (
      mount_target (Some target);
      as_source source target (mounted ~clock target ~expected:true))
    else Missing
  in
  let unknown = run (Intent.admit origin ~if_current:(next ()) missing_choice) in
  check_binding_error (Destination.bind unknown (activate unknown)) Missing_target;
  let detached = read target in
  assert (Option.is_none (Fixture.attachment detached));
  let current = next () in
  let intent = run (Intent.admit origin ~if_current:current reference_choice) in
  refused (Intent.admit origin ~if_current:current reference_choice) Stale_request;
  check_binding_error
    (Destination.bind intent (as_source target_id target detached))
    Stale_view;
  let first = bind intent (activate intent) in
  let current_target = read target in
  check_binding_error
    (Destination.bind intent (as_source other_id target current_target))
    Wrong_source;
  check_binding_error
    (Destination.bind intent (as_source target_id target before))
    Stale_document;
  let selected = run (Destination.navigate first Select) in
  check_selection selected reference_choice;
  assert (String.equal (Fixture.text selected) target_source);
  assert (
    Gpuio.Text_input.Revision.equal
      (Fixture.revision selected)
      (Fixture.revision current_target));
  print_endline "GPUIO_NAVIGATION_REFERENCE_OK";
  let after_edit =
    let stop = String.length target_source in
    let edits =
      Fixture.batch [ Fixture.edit ~byte_start:stop ~byte_end:stop pasted_suffix ]
    in
    run (Document.apply_edits target ~if_current:selected ~edits ~selection:moved)
  in
  refused (Destination.navigate first Reveal) Stale_revision;
  assert (
    Gpuio.Editor_document.Snapshot.equal
      (Fixture.snapshot (read target))
      (Fixture.snapshot after_edit));
  let new_intent = run (Intent.admit origin ~if_current:(next ()) reference_choice) in
  let pre_remount = bind new_intent (as_source target_id target after_edit) in
  mount_target None;
  ignore (mounted ~clock target ~expected:false : Document.Snapshot.t);
  mount_target (Some target);
  let remounted = mounted ~clock target ~expected:true in
  refused (Destination.navigate pre_remount Reveal) Stale_view;
  assert (
    Gpuio.Editor_document.Snapshot.equal
      (Fixture.snapshot (read target))
      (Fixture.snapshot remounted));
  let new_intent = run (Intent.admit origin ~if_current:(next ()) reference_choice) in
  let pre_close = bind new_intent (as_source target_id target remounted) in
  mount_target None;
  let detached = mounted ~clock target ~expected:false in
  ignore
    (run (Document.close target ~if_unchanged:(Fixture.guard detached) ~policy:Discard)
     : Document.Close_result.t);
  let replacement = run (Fixture.open_document app target_name target_source) in
  assert (
    not
      (Gpuio.Editor_document.Handle.equal
         (Document.handle target)
         (Document.handle replacement)));
  mount_target (Some replacement);
  let recreated = mounted ~clock replacement ~expected:true in
  check_binding_error
    (Destination.bind intent (as_source target_id replacement remounted))
    Stale_document;
  refused (Destination.navigate pre_close Reveal) Stale_document;
  assert (
    Gpuio.Editor_document.Snapshot.equal
      (Fixture.snapshot (read replacement))
      (Fixture.snapshot recreated));
  print_endline "GPUIO_NAVIGATION_GUARDS_OK";
  let intent = run (Intent.admit origin ~if_current:(next ()) definition_choice) in
  let exact = bind intent (as_source target_id replacement recreated) in
  let revealed = run (Destination.navigate exact Reveal) in
  check_selection revealed definition_choice;
  assert (String.equal (Fixture.text revealed) target_source);
  assert (
    Gpuio.Text_input.Revision.equal
      (Fixture.revision recreated)
      (Fixture.revision revealed));
  ignore (next () : Document.Assistance.Request.t);
  let unchanged = read origin in
  assert (String.equal (Fixture.text unchanged) origin_source);
  assert (
    Gpuio.Text_input.Selection.equal
      (Gpuio.Editor_document.Snapshot.selection (Fixture.snapshot unchanged))
      moved);
  assert (
    Option.equal
      Gpuio.Editor_document.Attachment.equal
      original_attachment
      (Fixture.attachment unchanged));
  print_endline "GPUIO_NAVIGATION_DEFINITION_OK"
;;

let editor window owner ~name ~auto_focus ~height graph =
  let open B.Let_syntax in
  let config =
    Gpuio.Text_input.Config.create ~mode:Source_code ~label:name ~auto_focus ()
    |> Or_error.ok_exn
  in
  let component =
    Document.View.create window ~document:owner ~config:(B.return config) graph
  in
  let%arr component = component in
  let open Gpuio.Style.Property in
  let px = Gpuio.Length.px_exn in
  let rgb = Gpuio.Color.rgb_exn in
  Document.View.view
    ~style:
      (Gpuio.Style.create_exn
         [ Width (px 510.)
         ; Height (px height)
         ; Background (Gpuio.Background.solid (rgb 0x161820))
         ; Foreground (rgb 0xe2e4ed)
         ])
    (Or_error.ok_exn component)
;;

let run () =
  App.run (fun env app ->
    let clock = Eio.Stdenv.mono_clock env in
    let origin = B.Expert.Var.create None in
    let target = B.Expert.Var.create None in
    let complete = B.Expert.Var.create false in
    let component window graph =
      let open B.Let_syntax in
      B.Edge.lifecycle
        ~on_activate:
          (B.return
             (E.of_thunk (fun () ->
                Scope.start
                  (App.Window.scope window)
                  ~f:(fun () ->
                    let from =
                      run (Fixture.open_document app origin_name origin_source)
                    in
                    let to_ = run (Fixture.open_document app target_name target_source) in
                    B.Expert.Var.set origin (Some from);
                    exercise
                      app
                      ~clock
                      ~origin:from
                      ~target:to_
                      ~mount_target:(B.Expert.Var.set target))
                  ~on_result:(fun result ->
                    E.of_thunk (fun () ->
                      Or_error.ok_exn result;
                      B.Expert.Var.set complete true))
                |> Or_error.ok_exn
                |> ignore)))
        graph;
      let origin =
        match%sub B.Expert.Var.value origin with
        | None -> B.return (View.text "Opening origin")
        | Some owner ->
          editor window owner ~name:"Navigation origin" ~auto_focus:true ~height:68. graph
      in
      let target =
        match%sub B.Expert.Var.value target with
        | None -> B.return (View.text "Destination closed")
        | Some owner ->
          editor
            window
            owner
            ~name:"Navigation destination"
            ~auto_focus:false
            ~height:165.
            graph
      in
      let%arr origin = origin
      and target = target
      and complete = B.Expert.Var.value complete in
      let open Gpuio.Style.Property in
      let px = Gpuio.Length.px_exn in
      let rgb = Gpuio.Color.rgb_exn in
      View.column
        ~style:
          (Gpuio.Style.create_exn
             [ Width (Gpuio.Length.percent_exn 100.)
             ; Height (Gpuio.Length.percent_exn 100.)
             ; Padding (px 12.)
             ; Gap (px 7.)
             ; Background (Gpuio.Background.solid (rgb 0x1e2431))
             ; Foreground (rgb 0xe2e4ed)
             ])
        [ View.text
            (if complete
             then "Definition and reference navigation verified"
             else "Verifying source navigation")
        ; origin
        ; target
        ]
    in
    App.open_window
      app
      ~title:"GPUIO retained navigation"
      ~focus:true
      ~width:538.
      ~height:323.
      component
    |> Or_error.ok_exn
    |> ignore)
;;
