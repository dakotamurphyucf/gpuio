open Core
module B = Bonsai.Cont
module E = Bonsai.Effect
module App = Gpuio_eio.App
module Input = Gpuio.Text_input
module Controller = Gpuio_eio.Text_input
module View = Gpuio_bonsai.View

let component ~self_test ~completed ~mode window graph =
  let open B.Let_syntax in
  let source = Input.Mode.equal mode Source_code in
  let label = if source then "Source code" else "Message" in
  let prompt =
    if source then "Tab indents. Control+Tab moves focus." else "Press Enter to submit"
  in
  let initial_text =
    if source && not self_test then "let greeting =\n  \"Hello\"\n" else ""
  in
  let editor_style =
    let open Gpuio.Style.Property in
    Gpuio.Style.create_exn
      ([ Width (Gpuio.Length.px_exn 400.)
       ; Padding (Gpuio.Length.px_exn 8.)
       ; Border_width 1.
       ; Border_color (Gpuio.Color.rgb_exn 0x888888)
       ]
       @ if source then [ Height (Gpuio.Length.px_exn 160.) ] else [])
  in
  let submission, set_submission = B.state prompt graph in
  let shown, set_shown = B.state true graph in
  let mount_text, set_mount_text = B.state initial_text ~equal:String.equal graph in
  let sleep = B.Clock.sleep graph in
  let started = ref false in
  let submissions = ref [] in
  let config =
    Input.Config.create
      ~mode
      ~label
      ~placeholder:(if source then "Type source code" else "Type a message")
      ~auto_focus:(not self_test)
      ()
    |> Or_error.ok_exn
  in
  let on_submit =
    let%arr set_submission = set_submission in
    fun value ->
      E.Many
        [ E.of_thunk (fun () ->
            submissions := Input.Submission.text value :: !submissions)
        ; set_submission ("Submitted: " ^ Input.Submission.text value)
        ]
  in
  let editor = Controller.create window ~config:(B.return config) ~on_submit graph in
  let peek_editor = B.peek editor graph in
  let observed = B.map editor ~f:Controller.snapshot in
  B.Edge.on_change
    observed
    ~equal:(Option.equal Input.Snapshot.equal)
    ~callback:
      (let%arr editor = editor
       and sleep = sleep
       and set_shown = set_shown
       and set_mount_text = set_mount_text
       and peek_editor = peek_editor in
       fun observation ->
         let open E.Let_syntax in
         let%bind begin_test =
           E.of_thunk (fun () ->
             if self_test && Option.is_some observation && not !started
             then (
               started := true;
               true)
             else false)
         in
         if not begin_test
         then E.Ignore
         else (
           let expect result =
             E.of_thunk (fun () ->
               Result.ok_or_failwith
                 (Result.map_error result ~f:(fun error ->
                    Sexp.to_string (Input.Command_error.sexp_of_t error))))
           in
           let%bind initial =
             Controller.replace editor ~selection:End ~undo:Reset "é界" >>= expect
           in
           let selection = Input.Selection.create ~anchor:5 ~head:2 |> Or_error.ok_exn in
           let%bind selected = Controller.select editor selection >>= expect in
           let%bind () =
             E.of_thunk (fun () ->
               assert (Input.Selection.equal (Input.Snapshot.selection selected) selection))
           in
           let%bind _ =
             Controller.replace editor ~selection:Start ~undo:Record "changed" >>= expect
           in
           let%bind restored = Controller.command editor Undo >>= expect in
           let%bind () =
             E.of_thunk (fun () ->
               assert (String.equal (Input.Snapshot.text restored) "é界");
               assert (Input.Selection.equal (Input.Snapshot.selection restored) selection))
           in
           let%bind redone = Controller.command editor Redo >>= expect in
           let%bind () =
             E.of_thunk (fun () ->
               let start = Input.Selection.create ~anchor:0 ~head:0 |> Or_error.ok_exn in
               assert (Input.Selection.equal (Input.Snapshot.selection redone) start))
           in
           let%bind submitted = Controller.submit editor in
           let%bind () =
             E.of_thunk (fun () ->
               assert (Result.is_ok submitted);
               assert (List.equal String.equal !submissions [ "changed" ]))
           in
           let%bind stale =
             Controller.replace
               editor
               ~if_revision:(Input.Snapshot.revision initial)
               ~selection:Start
               ~undo:Record
               ""
           in
           let%bind () =
             E.of_thunk (fun () ->
               assert (
                 Result.equal
                   Input.Snapshot.equal
                   Input.Command_error.equal
                   stale
                   (Error Stale_revision)))
           in
           let%bind cleared =
             Controller.replace editor ~selection:Start ~undo:Record "" >>= expect
           in
           let%bind () =
             E.of_thunk (fun () -> assert (String.is_empty (Input.Snapshot.text cleared)))
           in
           let%bind () = set_mount_text "recovered é界" in
           let%bind () = sleep (Time_ns.Span.of_sec 0.1) in
           let%bind unchanged = Controller.read_snapshot editor >>= expect in
           let%bind () =
             E.of_thunk (fun () ->
               assert (String.is_empty (Input.Snapshot.text unchanged)))
           in
           let%bind reset =
             Controller.replace_if_unchanged
               editor
               unchanged
               ~selection:End
               ~undo:Record
               "explicit reset"
             >>= expect
           in
           let%bind stale_reset =
             Controller.replace_if_unchanged
               editor
               unchanged
               ~selection:End
               ~undo:Record
               "obsolete reset"
           in
           let%bind () =
             E.of_thunk (fun () ->
               assert (String.equal (Input.Snapshot.text reset) "explicit reset");
               assert (
                 Result.equal
                   Input.Snapshot.equal
                   Input.Command_error.equal
                   stale_reset
                   (Error Stale_revision)))
           in
           let%bind () = set_shown false in
           let%bind () = sleep (Time_ns.Span.of_sec 0.1) in
           let%bind stale = Controller.focus editor in
           let%bind () =
             E.of_thunk (fun () ->
               assert (
                 Result.equal
                   Input.Snapshot.equal
                   Input.Command_error.equal
                   stale
                   (Error Stale_editor)))
           in
           let%bind () = set_shown true in
           let rec await_remount attempts =
             let%bind () = sleep (Time_ns.Span.of_sec 0.05) in
             let%bind current = peek_editor in
             match current with
             | Bonsai.Computation_status.Active current ->
               (match Controller.snapshot current with
                | Some snapshot
                  when not
                         (Gpuio_protocol.Node_id.equal
                            (Input.Expert.node snapshot)
                            (Input.Expert.node reset)) -> E.return (current, snapshot)
                | _ when attempts > 0 -> await_remount (attempts - 1)
                | _ ->
                  E.of_thunk (fun () -> failwith "editor remount observation timed out"))
             | Inactive ->
               E.of_thunk (fun () -> failwith "editor controller became inactive")
           in
           let%bind current, recovered = await_remount 40 in
           let%bind stale_reset =
             Controller.replace_if_unchanged
               current
               reset
               ~selection:End
               ~undo:Record
               "wrong lease"
           in
           let%bind () =
             E.of_thunk (fun () ->
               assert (String.equal (Input.Snapshot.text recovered) "recovered é界");
               assert (
                 Result.equal
                   Input.Snapshot.equal
                   Input.Command_error.equal
                   stale_reset
                   (Error Stale_editor)))
           in
           let%bind final_reset =
             Controller.replace_if_unchanged
               current
               recovered
               ~selection:End
               ~undo:Record
               "fresh reset"
             >>= expect
           in
           let%bind () =
             E.of_thunk (fun () ->
               assert (String.equal (Input.Snapshot.text final_reset) "fresh reset"))
           in
           E.of_thunk (fun () ->
             incr completed;
             App.Window.close window)))
    graph;
  let%arr editor = editor
  and submission = submission
  and mount_text = mount_text
  and shown = shown in
  View.column
    ~style:
      (Gpuio.Style.create_exn
         [ Padding (Gpuio.Length.px_exn 16.); Gap (Gpuio.Length.px_exn 12.) ])
    ([ View.text submission ]
     @ (if shown
        then [ Controller.view ~initial_text:mount_text ~style:editor_style editor ]
        else [])
     @ [ View.button ~on_click:(E.of_thunk (fun () -> App.Window.close window)) "Close" ]
    )
;;

let run_inputs () =
  let self_test = Array.exists (Sys.get_argv ()) ~f:(String.equal "--self-test") in
  let completed = ref 0 in
  App.run (fun _ app ->
    List.iter [ Input.Mode.Single_line; Multiline; Source_code ] ~f:(fun mode ->
      App.open_window
        app
        ~focus:(not self_test)
        ~title:"GPUIO native text input"
        ~width:460.
        ~height:320.
        (component ~self_test ~completed ~mode)
      |> Or_error.ok_exn
      |> fun (_ : App.Window.t) -> ()));
  if self_test
  then (
    assert (!completed = 3);
    print_endline
      "GPUIO_EDITOR_PUBLIC_OK: single-line, multiline and source windows, UTF-8 \
       selection, revision guard, undo/redo, stale unmount, mount seed recovery, \
       explicit reset lease/revision guards, close")
;;

let () =
  if Array.exists (Sys.get_argv ()) ~f:(String.equal "--retained-document-self-test")
  then Retained_document_test.run ()
  else if Array.exists (Sys.get_argv ()) ~f:(String.equal "--retained-diagnostics")
  then Editor_diagnostics_test.run ()
  else if Array.exists (Sys.get_argv ()) ~f:(String.equal "--retained-completion")
  then Editor_completion_test.run ~with_strip:false ()
  else if Array.exists (Sys.get_argv ()) ~f:(String.equal "--retained-completion-strip")
  then Editor_completion_test.run ~with_strip:true ()
  else if Array.exists (Sys.get_argv ()) ~f:(String.equal "--retained-information")
  then Editor_information_test.run ()
  else if Array.exists (Sys.get_argv ()) ~f:(String.equal "--retained-navigation")
  then Editor_navigation_test.run ()
  else if Array.exists (Sys.get_argv ()) ~f:(String.equal "--retained-assistance-smoke")
  then Editor_assistance_test.run ~quick:true ()
  else if Array.exists (Sys.get_argv ()) ~f:(String.equal "--retained-assistance")
  then Editor_assistance_test.run ~quick:false ()
  else run_inputs ()
;;
