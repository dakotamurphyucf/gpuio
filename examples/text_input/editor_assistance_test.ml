open Core
module App = Gpuio_eio.App
module Scope = Gpuio_eio.Scope
module Document = Gpuio_eio.Editor_document
module Request = Document.Assistance.Request
module Context = Gpuio.Editor_assistance.Context
module Generation = Gpuio.Editor_assistance.Caller_generation
module Answers = Assistance_answers
module Fixture = Retained_document_test
module B = Bonsai.Cont
module E = Bonsai.Effect
module View = Gpuio_bonsai.View

type command =
  | Diagnostics
  | Completion
  | Hover
  | Signature
  | Definition

let name = function
  | Diagnostics -> "diagnostics"
  | Completion -> "completion"
  | Hover -> "hover"
  | Signature -> "signature"
  | Definition -> "definition"
;;

let await = Fixture.await_effect
let run command = await (Fixture.document command)
let read document = run (Document.read document)

let mount clock document ~expected =
  Editor_navigation_test.mounted ~clock document ~expected
;;

let next clock document = Editor_navigation_test.next_request ~clock document
let command_count = 64

let observe document =
  match Document.Assistance.await document with
  | Ok request -> request
  | Error error -> raise_s [%sexp (error : Document.Error.t)]
;;

let expect_error result expected =
  match result with
  | Error actual when Document.Error.equal actual expected -> ()
  | Error actual ->
    raise_s
      [%sexp
        "Unexpected assistance error"
      , (actual : Document.Error.t)
      , (expected : Document.Error.t)]
  | Ok _ -> raise_s [%sexp "Expected assistance error", (expected : Document.Error.t)]
;;

let stale result = expect_error result Stale_request

let navigate clock origin target show_target request =
  match
    await (Document.Navigation_intent.admit origin ~if_current:request Answers.definition)
  with
  | Error error -> Error error
  | Ok intent ->
    show_target (Some target);
    let snapshot = mount clock target ~expected:true in
    assert (String.equal (Fixture.text snapshot) Answers.destination);
    let module Destination = Document.Navigation_intent.Destination in
    let bound =
      Editor_navigation_test.bind
        intent
        (Resolved
           { source = Answers.destination_id; document = target; if_current = snapshot })
    in
    Result.map
      (await (Destination.navigate bound Reveal))
      ~f:(fun result -> Editor_navigation_test.check_selection result Answers.definition)
;;

type presentation =
  | Presented
  | No_answer

let present clock origin target show_target request operation =
  let context = Request.context request in
  let before = read origin in
  if
    not
      (Gpuio.Text_input.Revision.equal
         (Fixture.revision before)
         (Context.revision context))
  then Error Document.Error.Stale_request
  else if Option.is_some (Context.composition context)
  then Error Composing
  else if not (String.equal (Fixture.text before) Answers.source)
  then Error Stale_revision
  else (
    let published result = Result.map result ~f:(fun _ -> Presented) in
    match operation with
    | Diagnostics ->
      Result.bind
        (await
           (Document.Diagnostics.replace origin ~if_current:request Answers.diagnostics))
        ~f:(fun details ->
          assert (List.length details = 3);
          Ok Presented)
    | Completion ->
      published
        (await
           (Document.Completion.present origin ~if_current:request Answers.completions))
    | Hover ->
      (match Request.trigger request with
       | At_pointer byte ->
         (match Answers.hover byte with
          | None ->
            Result.map
              (await (Document.Assistance.cancel origin request))
              ~f:(fun () -> No_answer)
          | Some (anchor, information) ->
            published
              (await
                 (Document.Information.present
                    origin
                    ~if_current:request
                    ~anchor
                    information)))
       | _ -> Error Stale_request)
    | Signature ->
      let information = Answers.signature (Context.caret_byte context) in
      published
        (await
           (Document.Information.present
              origin
              ~if_current:request
              ~anchor:Caret
              information))
    | Definition -> published (navigate clock origin target show_target request))
;;

let verify_reader clock document =
  let busy () =
    Eio.Fiber.yield ();
    expect_error (Document.Assistance.await document) Busy
  in
  Eio.Time.Timeout.run_exn (Eio.Time.Timeout.seconds clock 5.) (fun () ->
    Eio.Fiber.first
      (fun () ->
         ignore (observe document : Request.t);
         failwith "unexpected reader result")
      busy);
  let current = next clock document in
  run (Document.Assistance.cancel document current);
  stale (await (Document.Assistance.cancel document current));
  print_endline "GPUIO_ASSISTANCE_SINGLE_READER_BUSY_CANCELLED"
;;

let open_origin app = run (Fixture.open_document app "assistance-main" Answers.source)

let preflight app clock origin mount_origin =
  ignore (mount clock origin ~expected:true : Document.Snapshot.t);
  run (Document.Assistance.configure origin (Enabled None));
  let old = next clock origin in
  for _ = 1 to command_count do
    run (Document.Assistance.trigger origin)
  done;
  let recent = observe origin in
  assert (
    Gpuio.Editor_assistance.Request_id.compare (Request.id recent) (Request.id old) > 0);
  let details =
    run (Document.Diagnostics.replace origin ~if_current:recent Answers.diagnostics)
  in
  assert (List.length details = 3);
  stale (await (Document.Completion.present origin ~if_current:old Answers.completions));
  stale
    (await
       (Document.Information.present
          origin
          ~if_current:old
          ~anchor:Caret
          (Answers.signature 0)));
  printf
    "GPUIO_ASSISTANCE_BURST %d triggers one delivered newest observation\n%!"
    command_count;
  verify_reader clock origin;
  let rec await_detachment () =
    match Document.Assistance.await origin with
    | Ok _ -> await_detachment ()
    | Error error -> expect_error (Error error) Stale_view
  in
  printf "GPUIO_ASSISTANCE_REPLACING_PLACEMENT\n%!";
  (try
     Eio.Time.Timeout.run_exn (Eio.Time.Timeout.seconds clock 5.) (fun () ->
       Eio.Fiber.both await_detachment (fun () ->
         Eio.Fiber.yield ();
         mount_origin None))
   with
   | Eio.Time.Timeout -> failwith "detaching the assistance reader did not settle");
  print_endline "GPUIO_ASSISTANCE_WAITER_RETIRED";
  let detached = read origin in
  assert (Option.is_none (Fixture.attachment detached));
  print_endline "GPUIO_ASSISTANCE_PLACEMENT_DETACHED";
  mount_origin (Some origin);
  let mounted =
    match mount clock origin ~expected:true with
    | mounted -> mounted
    | exception Eio.Time.Timeout -> failwith "the assistance placement did not remount"
  in
  print_endline "GPUIO_ASSISTANCE_PLACEMENT_REMOUNTED";
  assert (String.equal (Fixture.text mounted) Answers.source);
  expect_error (Document.Assistance.await origin) Assistance_disabled;
  run (Document.Assistance.configure origin (Enabled None));
  stale
    (await (Document.Completion.present origin ~if_current:recent Answers.completions));
  print_endline "GPUIO_ASSISTANCE_MOUNT_SCOPE_RETIRED";
  mount_origin None;
  let detached = mount clock origin ~expected:false in
  ignore
    (run (Document.close origin ~if_unchanged:(Fixture.guard detached) ~policy:Discard)
     : Document.Close_result.t);
  expect_error (Document.Assistance.await origin) Stale_document;
  let reopened = open_origin app in
  mount_origin (Some reopened);
  let mounted = mount clock reopened ~expected:true in
  assert (String.equal (Fixture.text mounted) Answers.source);
  expect_error (Document.Assistance.await reopened) Assistance_disabled;
  run (Document.Assistance.configure reopened (Enabled None));
  expect_error
    (await (Document.Completion.present reopened ~if_current:recent Answers.completions))
    Stale_document;
  print_endline "GPUIO_ASSISTANCE_DOCUMENT_REOPENED";
  reopened
;;

let serve clock origin target show_target current =
  print_endline "GPUIO_ASSISTANCE_READY";
  let rec loop () =
    match Document.Assistance.await origin with
    | Error (Closed | Stale_view) -> ()
    | Error error -> raise_s [%sexp (error : Document.Error.t)]
    | Ok request ->
      if Option.is_some (Context.composition (Request.context request))
      then print_endline "GPUIO_ASSISTANCE_MARKED";
      (match !current, Request.caller_generation request, Request.trigger request with
       | Some (generation, operation), Some at, (Explicit | At_pointer _)
         when Generation.equal generation at ->
         printf "GPUIO_ASSISTANCE_REQUEST %s\n%!" (name operation);
         Eio.Time.Mono.sleep clock 0.25;
         (match present clock origin target show_target request operation with
          | Ok Presented -> printf "GPUIO_ASSISTANCE_PRESENTED %s\n%!" (name operation)
          | Ok No_answer -> printf "GPUIO_ASSISTANCE_NO_ANSWER %s\n%!" (name operation)
          | Error error ->
            printf
              "GPUIO_ASSISTANCE_REJECTED %s %s\n%!"
              (name operation)
              (Sexp.to_string_mach (Document.Error.sexp_of_t error)))
       | _ -> ());
      loop ()
  in
  loop ()
;;

let binding owner sequence current key label operation =
  Editor_information_test.command
    ~id:("assistance." ^ name operation)
    ~label
    ~key
    (fun () ->
       let open E.Let_syntax in
       let%bind generation =
         E.of_thunk (fun () ->
           Int64.incr sequence;
           let generation = Generation.of_int64 !sequence |> Or_error.ok_exn in
           current := Some (generation, operation);
           generation)
       in
       let%bind () =
         Fixture.document
           (Document.Assistance.configure owner (Enabled (Some generation)))
       in
       if
         Option.exists !current ~f:(fun (newest, _) -> Generation.equal newest generation)
       then (
         let request =
           match operation with
           | Hover -> Document.Assistance.trigger_at_pointer owner
           | Diagnostics | Completion | Signature | Definition ->
             Document.Assistance.trigger owner
         in
         E.map request ~f:(function
           | Ok () -> ()
           | Error error ->
             printf
               "GPUIO_ASSISTANCE_TRIGGER_REFUSED %s\n%!"
               (Sexp.to_string_mach (Document.Error.sexp_of_t error))))
       else E.Ignore)
;;

let smoke clock origin target show_target =
  let anchor, information =
    Answers.hover (Gpuio.Editor_assistance.Range.byte_start Answers.offset)
    |> Option.value_exn
  in
  let hover =
    run
      (Document.Information.present
         origin
         ~if_current:(next clock origin)
         ~anchor
         information)
  in
  run (Document.Information.Offer.dismiss hover);
  let request = next clock origin in
  let card =
    run
      (Document.Information.present
         origin
         ~if_current:request
         ~anchor:Caret
         (Answers.signature Answers.argument))
  in
  run (Document.Information.Offer.dismiss card);
  List.iter [ Answers.plain_completions; Answers.completions ] ~f:(fun batch ->
    let request = next clock origin in
    let completion = run (Document.Completion.present origin ~if_current:request batch) in
    run (Document.Completion.Offer.dismiss completion));
  print_endline "GPUIO_ASSISTANCE_PLAIN_AND_DESCRIBED_COMPLETIONS_OK";
  assert (Result.is_ok (navigate clock origin target show_target (next clock origin)));
  assert (String.equal (Fixture.text (read origin)) Answers.source);
  print_endline "GPUIO_ASSISTANCE_PUBLIC_SMOKE_OK"
;;

let run ~quick () =
  let passed = ref false in
  let failure = ref None in
  App.run (fun env app ->
    let clock = Eio.Stdenv.mono_clock env in
    let origin = B.Expert.Var.create None in
    let target = B.Expert.Var.create None in
    let sequence = ref 0L in
    let current = ref None in
    let reach var = B.Expert.Var.set var in
    let component window graph =
      let open B.Let_syntax in
      B.Edge.lifecycle
        ~on_activate:
          (B.return
             (E.of_thunk (fun () ->
                Scope.start
                  (App.Window.scope window)
                  ~f:(fun () ->
                    let from = open_origin app in
                    let to_ =
                      run
                        (Fixture.open_document
                           app
                           "assistance-helper"
                           Answers.destination)
                    in
                    reach origin (Some from);
                    let from = preflight app clock from (reach origin) in
                    if quick
                    then smoke clock from to_ (reach target)
                    else
                      Exn.protect
                        ~f:(fun () -> serve clock from to_ (reach target) current)
                        ~finally:(fun () -> print_endline "GPUIO_ASSISTANCE_SCOPE_JOINED"))
                  ~on_result:(fun result ->
                    E.of_thunk (fun () ->
                      match result with
                      | Error error ->
                        eprintf
                          "GPUIO_ASSISTANCE_FAILED %s\n%!"
                          (Error.to_string_hum error);
                        failure := Some error;
                        App.shutdown app
                      | Ok () ->
                        if quick
                        then (
                          passed := true;
                          App.shutdown app)))
                |> Or_error.ok_exn
                |> ignore)))
        graph;
      let lower =
        match%sub B.Expert.Var.value target with
        | None -> B.return (View.text "The definition opens in a second editor")
        | Some owner ->
          Editor_navigation_test.editor
            window
            owner
            ~name:"Assistance definition"
            ~auto_focus:false
            ~height:138.
            graph
      in
      let upper =
        match%sub B.Expert.Var.value origin with
        | None -> B.return (View.text "Opening source")
        | Some owner ->
          let editor =
            Editor_navigation_test.editor
              window
              owner
              ~name:"Assistance source"
              ~auto_focus:true
              ~height:155.
              graph
          in
          let%arr editor = editor
          and owner = owner in
          let binding = binding owner sequence current in
          let commands =
            Gpuio.Command.Registry.create
              [ binding "d" "Diagnostics" Diagnostics
              ; binding "j" "Completion" Completion
              ; binding "h" "Hover" Hover
              ; binding "s" "Signature" Signature
              ; binding "g" "Go to definition" Definition
              ]
            |> Or_error.ok_exn
          in
          View.command_scope ~commands [ editor ]
      in
      let%arr upper = upper
      and lower = lower in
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
        [ View.text "Command/Control–Shift: D diagnostics · J complete · H hover"
        ; View.text "S signature · G definition"
        ; upper
        ; lower
        ]
    in
    App.open_window
      app
      ~focus:true
      ~title:"GPUIO retained assistance"
      ~width:550.
      ~height:425.
      component
    |> Or_error.ok_exn
    |> ignore);
  Option.iter !failure ~f:Error.raise;
  if quick then assert !passed
;;
