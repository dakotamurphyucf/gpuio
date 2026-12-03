open Core
module B = Bonsai.Cont
module E = Bonsai.Effect
module App = Gpuio_eio.App
module Document = Gpuio_eio.Editor_document
module Changes = Document.Changes
module Scope = Gpuio_eio.Scope
module Value = Gpuio.Editor_document
module Input = Gpuio.Text_input
module Search = Input.Search
module View = Gpuio_bonsai.View

type duplicate =
  | No_duplicate
  | Same_view
  | Separate_view
[@@deriving equal]

type editor_policy =
  | Enabled
  | Disabled_editor
  | Disabled_ancestor
  | Read_only
[@@deriving equal]

let contents text = Value.Contents.of_string text |> Or_error.ok_exn
let version value = Value.Backing.Version.of_string value |> Or_error.ok_exn

let checked error request =
  E.map request ~f:(function
    | Ok value -> value
    | Error value -> failwith (Sexp.to_string_hum (error value)))
;;

let document request = checked Value.Error.sexp_of_t request
let editor request = checked Input.Command_error.sexp_of_t request
let check f = E.of_thunk f
let snapshot = Document.Snapshot.value
let text value = Value.Snapshot.contents (snapshot value) |> Value.Contents.text
let status value = Value.Snapshot.status (snapshot value)
let attachment value = Value.Snapshot.attachment (snapshot value)
let guard = Document.Snapshot.guard

let open_document app name text =
  let id = Value.Id.of_string name |> Or_error.ok_exn in
  Document.open_document
    app
    ~id
    ~contents:(contents text)
    ~backing:(Version (version "v1"))
;;

let source_config policy =
  Input.Config.create
    ~mode:Source_code
    ~searchable:true
    ~auto_focus:false
    ~disabled:(equal_editor_policy policy Disabled_editor)
    ~read_only:(equal_editor_policy policy Read_only)
    ~label:"Source"
    ()
  |> Or_error.ok_exn
;;

let config = B.return (source_config Enabled)

let mount_probe owner window graph =
  let open B.Let_syntax in
  match%sub B.Expert.Var.value owner with
  | None -> B.return (View.text "Waiting for source")
  | Some owner ->
    let view = Document.View.create window ~document:owner ~config graph in
    let%arr view = view in
    Document.View.view (Or_error.ok_exn view)
;;

let selection ~anchor ~head = Input.Selection.create ~anchor ~head |> Or_error.ok_exn

let edit ~byte_start ~byte_end replacement =
  Value.Edit.create ~byte_start ~byte_end ~replacement:(contents replacement)
  |> Or_error.ok_exn
;;

let batch edits = Value.Edit_batch.create edits |> Or_error.ok_exn
let revision value = Value.Snapshot.guard (snapshot value) |> Value.Guard.revision

let expect_edit_error result error =
  assert (Result.equal (fun _ _ -> false) Value.Error.equal result (Error error))
;;

let exercise_edits owner initial ~undo_or_redo =
  let open E.Let_syntax in
  let before = selection ~anchor:6 ~head:4 in
  let%bind selected =
    document (Document.navigate owner ~if_current:initial Reveal ~selection:before)
  in
  let change =
    batch
      [ edit ~byte_start:9 ~byte_end:10 "5\r\n二"
      ; edit ~byte_start:4 ~byte_end:6 "🦀"
      ; edit ~byte_start:0 ~byte_end:3 "val"
      ]
  in
  let after = selection ~anchor:17 ~head:4 in
  let%bind bad_range =
    Document.apply_edits
      owner
      ~if_current:selected
      ~edits:
        (batch
           [ edit ~byte_start:0 ~byte_end:3 "val"; edit ~byte_start:4 ~byte_end:5 "x" ])
      ~selection:after
  in
  let%bind bad_selection =
    Document.apply_edits
      owner
      ~if_current:selected
      ~edits:change
      ~selection:(selection ~anchor:13 ~head:4)
  in
  let%bind after_rejections = document (Document.read owner) in
  let%bind () =
    check (fun () ->
      assert (Input.Revision.equal (revision initial) (revision selected));
      assert (Input.Selection.equal before (Value.Snapshot.selection (snapshot selected)));
      expect_edit_error bad_range Invalid_range;
      expect_edit_error bad_selection Invalid_selection;
      assert (Value.Snapshot.equal (snapshot selected) (snapshot after_rejections)))
  in
  let%bind edited =
    document
      (Document.apply_edits owner ~if_current:selected ~edits:change ~selection:after)
  in
  let%bind stale =
    Document.apply_edits owner ~if_current:selected ~edits:change ~selection:after
  in
  let%bind stale_nav =
    Document.navigate owner ~if_current:selected Select ~selection:before
  in
  let%bind () =
    check (fun () ->
      expect_edit_error stale Stale_revision;
      expect_edit_error stale_nav Stale_revision;
      assert (String.equal (text edited) "val 🦀 = 5\r\n二");
      assert (Value.Status.equal (status edited) Dirty);
      assert (Input.Selection.equal after (Value.Snapshot.selection (snapshot edited)));
      assert (
        Int64.equal
          (Input.Revision.to_int64 (revision edited))
          (Int64.succ (Input.Revision.to_int64 (revision initial)))))
  in
  let%bind () = undo_or_redo edited Document.View.Action.Undo in
  let%bind reverted = document (Document.read owner) in
  let%bind old_revision_same_bytes =
    Document.apply_edits owner ~if_current:initial ~edits:change ~selection:after
  in
  let%bind () =
    check (fun () ->
      assert (String.equal (text reverted) (text initial));
      expect_edit_error old_revision_same_bytes Stale_revision;
      assert (Input.Selection.equal before (Value.Snapshot.selection (snapshot reverted)));
      assert (Value.Status.equal (status reverted) Clean))
  in
  let%bind () = undo_or_redo reverted Document.View.Action.Redo in
  let%bind redone = document (Document.read owner) in
  let%bind () =
    check (fun () ->
      assert (String.equal (text redone) (text edited));
      assert (Input.Selection.equal after (Value.Snapshot.selection (snapshot redone))))
  in
  let no_op_selection = selection ~anchor:8 ~head:4 in
  let%bind unchanged =
    document
      (Document.apply_edits
         owner
         ~if_current:redone
         ~edits:(batch [ edit ~byte_start:0 ~byte_end:3 "val" ])
         ~selection:no_op_selection)
  in
  let%bind () =
    check (fun () ->
      assert (Input.Revision.equal (revision unchanged) (revision redone));
      assert (
        Input.Selection.equal
          no_op_selection
          (Value.Snapshot.selection (snapshot unchanged))))
  in
  let%bind () = undo_or_redo unchanged Document.View.Action.Undo in
  document (Document.read owner)
;;

let exercise_edit_policy owner initial ~set_policy ~settle =
  let open E.Let_syntax in
  let alternate = selection ~anchor:6 ~head:4 in
  let edits = batch [ edit ~byte_start:0 ~byte_end:3 "val" ] in
  let edit () =
    Document.apply_edits owner ~if_current:initial ~edits ~selection:alternate
  in
  let navigate action =
    Document.navigate owner ~if_current:initial action ~selection:alternate
  in
  let test_disabled policy =
    let%bind () = set_policy policy in
    let%bind () = settle () in
    let%bind edited = edit () in
    let%bind selected = navigate Select in
    let%bind revealed = navigate Reveal in
    let%bind after = document (Document.read owner) in
    check (fun () ->
      expect_edit_error edited Not_editable;
      expect_edit_error selected Not_editable;
      expect_edit_error revealed Not_editable;
      assert (Value.Snapshot.equal (snapshot after) (snapshot initial)))
  in
  let%bind () = test_disabled Disabled_editor in
  let%bind () = test_disabled Disabled_ancestor in
  let%bind () = set_policy Read_only in
  let%bind () = settle () in
  let%bind edited = edit () in
  let%bind revealed = document (navigate Reveal) in
  let%bind () =
    check (fun () ->
      expect_edit_error edited Not_editable;
      assert (String.equal (text revealed) (text initial));
      assert (Input.Revision.equal (revision revealed) (revision initial));
      assert (
        Input.Selection.equal (Value.Snapshot.selection (snapshot revealed)) alternate))
  in
  let%bind () = set_policy Enabled in
  settle ()
;;

let await_effect request =
  let promise, resolver = Eio.Promise.create () in
  E.Expert.handle (E.map request ~f:(Eio.Promise.resolve resolver));
  Eio.Promise.await promise
;;

let change_task app f =
  E.Expert.of_fun ~f:(fun ~callback ->
    Scope.start (App.scope app) ~f ~on_result:(fun result ->
      E.of_thunk (fun () -> callback (Or_error.ok_exn result)))
    |> Or_error.ok_exn
    |> ignore)
;;

let await_advanced owner after =
  match Changes.await owner ~after with
  | Ok (Advanced through) -> Changes.Cursor.revision through
  | Ok Resnapshot_required -> failwith "unexpected revision journal overflow"
  | Error error -> failwith (Sexp.to_string_hum (Value.Error.sexp_of_t error))
;;

let edit_at_end owner current =
  let finish = String.length (text current) in
  await_effect
    (document
       (Document.apply_edits
          owner
          ~if_current:current
          ~edits:(batch [ edit ~byte_start:finish ~byte_end:finish "x" ])
          ~selection:(selection ~anchor:0 ~head:0)))
;;

let parked_wait ~sw await =
  let started, mark_started = Eio.Promise.create () in
  let outcome, finish = Eio.Promise.create () in
  Eio.Fiber.fork ~sw (fun () ->
    Eio.Promise.resolve mark_started ();
    Eio.Promise.resolve finish (await ()));
  Eio.Promise.await started;
  outcome
;;

let exercise_anchors app ~clock owner initial =
  let module Anchor = Document.Anchor in
  change_task app (fun () ->
    Eio.Time.Timeout.run_exn (Eio.Time.Timeout.seconds clock 8.) (fun () ->
      let scope = Anchor.Scope.of_snapshot initial |> Option.value_exn in
      let read target = await_effect (document (Anchor.read owner ~scope target)) in
      let bounds label observation =
        match Anchor.Observation.value observation with
        | Visible { geometry; _ } -> geometry
        | Unavailable reason ->
          failwithf
            "%s anchor unavailable: %s"
            label
            (Sexp.to_string_hum (Anchor.Value.Unavailable.sexp_of_t reason))
            ()
      in
      let result = function
        | Ok observation -> observation
        | Error error -> failwith (Sexp.to_string_hum (Document.Error.sexp_of_t error))
      in
      let rec until_visible observation =
        match Anchor.Observation.value observation with
        | Visible _ -> observation
        | Unavailable (Unpainted | Unfocused) ->
          Anchor.await_change owner ~after:observation |> result |> until_visible
        | Unavailable _ -> observation
      in
      let caret = read Caret |> until_visible in
      let range =
        Gpuio.Editor_assistance.Range.create ~byte_start:0 ~byte_end:3 |> Or_error.ok_exn
      in
      let caret_bounds = bounds "initial caret" caret in
      let range_bounds = read (Range range) |> bounds "initial range" in
      assert (Float.equal (Gpuio.Editor_geometry.width caret_bounds) 0.);
      assert (Float.(Gpuio.Editor_geometry.width range_bounds > 0.));
      assert (
        Float.equal
          (Gpuio.Editor_geometry.height caret_bounds)
          (Gpuio.Editor_geometry.height range_bounds));
      let select selection =
        await_effect
          (document (Document.navigate owner ~if_current:initial Select ~selection))
      in
      Eio.Switch.run (fun sw ->
        let context, parked = Eio.Promise.create () in
        let cancelled, acknowledge = Eio.Promise.create () in
        Eio.Fiber.fork ~sw (fun () ->
          Eio.Cancel.sub (fun context ->
            Eio.Promise.resolve parked context;
            match Anchor.await_change owner ~after:caret with
            | exception Eio.Cancel.Cancelled _ -> Eio.Promise.resolve acknowledge ()
            | _ -> failwith "anchor waiter was not cancelled"));
        let context = Eio.Promise.await context in
        expect_edit_error (Anchor.await_change owner ~after:caret) Busy;
        Eio.Cancel.cancel context Exit;
        Eio.Promise.await cancelled;
        let actual = parked_wait ~sw (fun () -> Anchor.await_change owner ~after:caret) in
        expect_edit_error (Anchor.await_change owner ~after:caret) Busy;
        let changed = select (selection ~anchor:0 ~head:3) in
        let next = Eio.Promise.await actual |> result |> bounds "moved caret" in
        assert (
          Float.(Gpuio.Editor_geometry.x next > Gpuio.Editor_geometry.x caret_bounds));
        assert (
          Input.Revision.equal (Gpuio.Editor_geometry.revision next) (revision initial));
        assert (String.equal (text changed) (text initial)));
      ignore (select (Value.Snapshot.selection (snapshot initial)) : Document.Snapshot.t);
      print_endline "GPUIO_EDITOR_ANCHORS_OK"))
;;

let exercise_assistance app ~clock owner =
  let module Assistance = Document.Assistance in
  let module Value = Assistance.Value in
  change_task app (fun () ->
    Eio.Time.Timeout.run_exn (Eio.Time.Timeout.seconds clock 8.) (fun () ->
      let configure mode = await_effect (document (Assistance.configure owner mode)) in
      let trigger () = await_effect (document (Assistance.trigger owner)) in
      let pending () =
        Result.ok_or_failwith
          (Result.map_error (Assistance.await owner) ~f:(fun error ->
             Sexp.to_string_hum (Document.Error.sexp_of_t error)))
      in
      let caller = Value.Caller_generation.of_int64 17L |> Or_error.ok_exn in
      configure (Enabled (Some caller));
      let original = pending () in
      let request_revision request =
        Assistance.Request.context request |> Value.Context.revision
      in
      assert (
        Option.equal
          Value.Caller_generation.equal
          (Assistance.Request.caller_generation original)
          (Some caller));
      assert (
        Gpuio.Editor_document.Handle.equal
          (Assistance.Request.document original)
          (Document.handle owner));
      let module Anchor = Document.Anchor in
      let scope = Anchor.Scope.of_assistance original in
      let anchored = await_effect (document (Anchor.read owner ~scope Caret)) in
      let before = await_effect (document (Document.read owner)) in
      let scope = Anchor.Scope.of_snapshot before |> Option.value_exn in
      let from_snapshot = await_effect (document (Anchor.read owner ~scope Caret)) in
      assert (
        Anchor.Value.equal
          (Anchor.Observation.value anchored)
          (Anchor.Observation.value from_snapshot));
      assert (Input.Revision.equal (revision before) (request_revision original));
      let reply =
        let range = Value.Range.create ~byte_start:4 ~byte_end:6 |> Or_error.ok_exn in
        Value.Reply.create ~text:"checked" ~ranges:[ range ] |> Or_error.ok_exn
      in
      await_effect (document (Assistance.cancel owner original));
      Eio.Switch.run (fun sw ->
        let context, start = Eio.Promise.create () in
        let cancelled, mark_cancelled = Eio.Promise.create () in
        Eio.Fiber.fork ~sw (fun () ->
          Eio.Cancel.sub (fun context ->
            Eio.Promise.resolve start context;
            match Assistance.await owner with
            | exception Eio.Cancel.Cancelled _ -> Eio.Promise.resolve mark_cancelled ()
            | _ -> failwith "assistance waiter was not cancelled"));
        let context = Eio.Promise.await context in
        expect_edit_error (Assistance.await owner) Busy;
        Eio.Cancel.cancel context Exit;
        Eio.Promise.await cancelled;
        let started, mark_started = Eio.Promise.create () in
        let result, deliver = Eio.Promise.create () in
        Eio.Fiber.fork ~sw (fun () ->
          Eio.Promise.resolve mark_started ();
          Eio.Promise.resolve deliver (pending ()));
        Eio.Promise.await started;
        expect_edit_error (Assistance.await owner) Busy;
        trigger ();
        let replacement = Eio.Promise.await result in
        assert (Value.Trigger.equal Explicit (Assistance.Request.trigger replacement));
        assert (
          Input.Revision.equal (request_revision original) (request_revision replacement));
        assert (
          Value.Request_id.compare
            (Assistance.Request.id original)
            (Assistance.Request.id replacement)
          < 0);
        expect_edit_error
          (await_effect (Assistance.resolve owner original reply))
          Stale_request;
        await_effect (document (Assistance.resolve owner replacement reply)));
      configure Disabled;
      expect_edit_error (Assistance.await owner) Assistance_disabled;
      let after = await_effect (document (Document.read owner)) in
      assert (Gpuio.Editor_document.Snapshot.equal (snapshot before) (snapshot after));
      print_endline "GPUIO_EDITOR_ASSISTANCE_OK"))
;;

let exercise_changes app owner detached =
  change_task app (fun () ->
    let initial = await_effect (document (Changes.resnapshot owner)) in
    let after = Changes.cursor initial in
    let module Highlight = Value.Highlight in
    let foreground = Gpuio.Color_value.Rgba.of_hex "#8844ee" |> Or_error.ok_exn in
    let spans_until byte_end =
      let span =
        Highlight.Span.create ~byte_start:0 ~byte_end ~foreground |> Or_error.ok_exn
      in
      Highlight.Spans.create [ span ] |> Or_error.ok_exn
    in
    let set owner ~if_current ~spans =
      await_effect (Document.set_highlights owner ~if_current ~layer:Lexical ~spans)
    in
    let layer = spans_until 3 in
    let empty = Highlight.Spans.empty in
    expect_edit_error (set detached ~if_current:initial ~spans:layer) Stale_document;
    expect_edit_error (Changes.await detached ~after) Stale_document;
    let second =
      Eio.Switch.run (fun sw ->
        let context, start = Eio.Promise.create () in
        let cancelled, finish = Eio.Promise.create () in
        Eio.Fiber.fork ~sw (fun () ->
          Eio.Cancel.sub (fun context ->
            Eio.Promise.resolve start context;
            match Changes.await owner ~after with
            | exception Eio.Cancel.Cancelled _ -> Eio.Promise.resolve finish ()
            | _ -> failwith "revision wait should have been cancelled"));
        let context = Eio.Promise.await context in
        expect_edit_error (Changes.await owner ~after) Busy;
        Eio.Cancel.cancel context Exit;
        Eio.Promise.await cancelled;
        let progressed = parked_wait ~sw (fun () -> Changes.await owner ~after) in
        assert (Result.is_ok (set owner ~if_current:initial ~spans:layer));
        let invalid = spans_until (String.length (text initial) + 1) in
        expect_edit_error (set owner ~if_current:initial ~spans:invalid) Invalid_range;
        assert (Result.is_ok (set owner ~if_current:initial ~spans:empty));
        let after_highlights = await_effect (document (Changes.resnapshot owner)) in
        assert (Value.Snapshot.equal (snapshot initial) (snapshot after_highlights));
        assert (Option.is_none (Eio.Promise.peek progressed));
        let selected =
          await_effect
            (document
               (Document.navigate
                  owner
                  ~if_current:initial
                  Select
                  ~selection:(selection ~anchor:0 ~head:0)))
        in
        assert (Option.is_none (Eio.Promise.peek progressed));
        let first = edit_at_end owner selected in
        expect_edit_error (set owner ~if_current:initial ~spans:empty) Stale_revision;
        assert (Result.is_ok (set owner ~if_current:first ~spans:layer));
        (match Eio.Promise.await progressed with
         | Ok (Advanced through) ->
           assert (Input.Revision.equal (Changes.Cursor.revision through) (revision first))
         | _ -> failwith "replacement wait did not receive the first edit");
        let second = edit_at_end owner first in
        assert (Input.Revision.equal (await_advanced owner after) (revision first));
        assert (
          Input.Revision.equal
            (await_advanced owner (Changes.cursor first))
            (revision second));
        second)
    in
    let final =
      List.fold (List.init 33 ~f:Fn.id) ~init:second ~f:(fun current _ ->
        edit_at_end owner current)
    in
    (match Changes.await owner ~after with
     | Ok Resnapshot_required -> ()
     | _ -> failwith "an expired cursor must require a fresh snapshot");
    let recovered = await_effect (document (Changes.resnapshot owner)) in
    assert (String.equal (text recovered) (text final));
    assert (Input.Revision.equal (revision recovered) (revision final));
    let next = edit_at_end owner recovered in
    assert (
      Input.Revision.equal
        (await_advanced owner (Changes.cursor recovered))
        (revision next));
    Eio.Switch.run (fun sw ->
      let last = await_effect (document (Changes.resnapshot detached)) in
      let outcome =
        parked_wait ~sw (fun () -> Changes.await detached ~after:(Changes.cursor last))
      in
      ignore
        (await_effect
           (document (Document.close detached ~if_unchanged:(guard last) ~policy:Discard))
         : Document.Close_result.t);
      expect_edit_error (Eio.Promise.await outcome) Closed);
    print_endline "GPUIO_EDITOR_CHANGES_PUBLIC_OK";
    print_endline "GPUIO_SOURCE_HIGHLIGHT_PUBLIC_OK")
;;

let exercise
      first
      second
      first_view
      second_view
      ~sleep
      ~clock
      ~window
      ~mount_errors
      ~set_duplicate
      ~set_tabs
      ~set_policy
      ~complete
      ~app
  =
  let open E.Let_syntax in
  let tick () = sleep (Time_ns.Span.of_ms 20.) in
  let rec await_attachment owner ~mounted attempts =
    let%bind value = document (Document.read owner) in
    if Bool.equal mounted (Option.is_some (attachment value))
    then E.return value
    else if attempts = 0
    then check (fun () -> failwith "retained document placement did not settle")
    else (
      let%bind () = tick () in
      await_attachment owner ~mounted (attempts - 1))
  in
  let await owner ~mounted = await_attachment owner ~mounted 80 in
  let rec await_mount_error errors expected attempts =
    match !errors with
    | [ (handle, reason) ] ->
      check (fun () ->
        assert (Value.Handle.equal handle (Document.handle first));
        assert (Value.Mount_error.equal reason expected))
    | [] when attempts > 0 ->
      let%bind () = tick () in
      await_mount_error errors expected (attempts - 1)
    | _ -> check (fun () -> failwith "expected one typed editor placement rejection")
  in
  let observe_errors window errors =
    App.Window.on_editor_document_mount_error window (fun handle reason ->
      check (fun () -> errors := (handle, reason) :: !errors))
  in
  let with_view peek f =
    let%bind view = peek in
    match view with
    | Bonsai.Computation_status.Active value -> f (Or_error.ok_exn value)
    | Inactive -> failwith "retained source view computation became inactive"
  in
  let search view value request =
    with_view view (fun view ->
      editor (Document.View.search view ~if_attached:value request))
  in
  let replace view value query replacement =
    let%bind _ = search view value (Open { replace = true }) in
    let query = Search.Query.create query |> Or_error.ok_exn in
    let%bind observed = search view value (Set_query { query; case = Sensitive }) in
    let observed =
      match observed with
      | Observed observed -> observed
      | Replaced _ -> failwith "setting a query unexpectedly replaced the source"
    in
    let%bind result =
      search
        view
        value
        (Replace_all { if_stamp = Search.Snapshot.stamp observed; replacement })
    in
    check (fun () ->
      match result with
      | Replaced { count = 1; _ } -> ()
      | _ -> failwith "source replacement did not match exactly once")
  in
  let run_command view value action =
    with_view view (fun view -> Document.View.command view ~if_attached:value action)
  in
  let command view value action = editor (run_command view value action) in
  let settle () = sleep (Time_ns.Span.of_ms 40.) in
  let%bind initial = await first ~mounted:true in
  let%bind other = await second ~mounted:true in
  let%bind () = settle () in
  let%bind () =
    check (fun () ->
      assert (String.equal (text initial) "let α = 1");
      assert (String.equal (text other) "let β = 3");
      assert (Value.Status.equal (status initial) Clean))
  in
  let%bind _ = command first_view initial Focus in
  let%bind () = settle () in
  let%bind () = exercise_anchors app ~clock first initial in
  let%bind () = exercise_assistance app ~clock first in
  let%bind () = exercise_edit_policy first initial ~set_policy ~settle in
  let%bind initial = exercise_edits first initial ~undo_or_redo:(command first_view) in
  let%bind save = document (Document.prepare_save first) in
  let%bind () = replace first_view initial "1" "2" in
  let%bind dirty = document (Document.read first) in
  let%bind () = check (fun () -> observe_errors window mount_errors) in
  let%bind () = set_duplicate Separate_view in
  let%bind () = await_mount_error mount_errors Already_mounted 80 in
  let%bind () = settle () in
  let%bind after_same_window_rejection = document (Document.read first) in
  let%bind _ = search first_view after_same_window_rejection Read in
  let%bind () =
    check (fun () ->
      assert (List.length !mount_errors = 1);
      assert (Value.Snapshot.equal (snapshot after_same_window_rejection) (snapshot dirty)))
  in
  let%bind () = set_duplicate No_duplicate in
  let%bind () = settle () in
  let%bind () = check (fun () -> mount_errors := []) in
  let%bind () = set_duplicate Same_view in
  let%bind () = await_mount_error mount_errors Already_mounted 80 in
  let%bind after_repeated_view = document (Document.read first) in
  let%bind () =
    check (fun () ->
      assert (Value.Snapshot.equal (snapshot after_repeated_view) (snapshot dirty)))
  in
  let%bind () = set_duplicate No_duplicate in
  let probe_owner = B.Expert.Var.create (Some first) in
  let probe_errors = ref [] in
  let%bind probe =
    check (fun () ->
      let probe =
        App.open_window
          app
          ~focus:false
          ~title:"GPUIO placement test"
          ~width:300.
          ~height:180.
          (mount_probe probe_owner)
        |> Or_error.ok_exn
      in
      observe_errors probe probe_errors;
      probe)
  in
  let%bind () = await_mount_error probe_errors Already_mounted 80 in
  let%bind after_cross_window_rejection = document (Document.read first) in
  let%bind _ = search first_view after_cross_window_rejection Read in
  let%bind () =
    check (fun () ->
      assert (
        Value.Snapshot.equal (snapshot after_cross_window_rejection) (snapshot dirty));
      B.Expert.Var.set probe_owner None)
  in
  let%bind () = set_tabs (true, false) in
  let%bind () = settle () in
  let%bind hidden = document (Document.read first) in
  let%bind current_other = document (Document.read second) in
  let%bind hidden_search =
    with_view first_view (fun view ->
      Document.View.search view ~if_attached:hidden (Open { replace = true }))
  in
  let%bind hidden_reveal =
    Document.navigate
      first
      ~if_current:hidden
      Reveal
      ~selection:(selection ~anchor:0 ~head:0)
  in
  let%bind () =
    check (fun () ->
      expect_edit_error hidden_reveal View_hidden;
      assert (String.equal (text dirty) "let α = 2");
      assert (Value.Status.equal (status dirty) Dirty);
      assert (Value.Snapshot.equal (snapshot hidden) (snapshot dirty));
      assert (Value.Snapshot.equal (snapshot current_other) (snapshot other));
      assert (
        Result.equal
          Search.Response.equal
          Input.Command_error.equal
          hidden_search
          (Error Focus_blocked)))
  in
  let%bind cross = run_command second_view hidden Undo in
  let%bind () = check (fun () -> assert (Result.is_error cross)) in
  let hidden_selection = selection ~anchor:6 ~head:4 in
  let%bind selected =
    document
      (Document.navigate first ~if_current:hidden Select ~selection:hidden_selection)
  in
  let%bind hidden_edit =
    document
      (Document.apply_edits
         first
         ~if_current:selected
         ~edits:(batch [ edit ~byte_start:9 ~byte_end:10 "9" ])
         ~selection:hidden_selection)
  in
  let%bind () =
    check (fun () ->
      assert (Input.Revision.equal (revision selected) (revision hidden));
      assert (
        Input.Selection.equal
          (Value.Snapshot.selection (snapshot selected))
          hidden_selection);
      assert (String.equal (text hidden_edit) "let α = 9"))
  in
  let%bind () = command first_view hidden_edit Undo in
  let%bind () = set_tabs (true, true) in
  let%bind () = settle () in
  let%bind () = command first_view hidden Undo in
  let%bind undone = document (Document.read first) in
  let%bind () =
    check (fun () ->
      assert (String.equal (text undone) (text initial));
      assert (Value.Status.equal (status undone) Clean))
  in
  let%bind ack =
    document (Document.acknowledge_save first save (Persisted (version "v2")))
  in
  let%bind fenced = document (Document.read first) in
  let%bind () =
    check (fun () ->
      assert (Value.Save.Acknowledgement.equal ack Saved_earlier);
      assert (Value.Status.equal (status fenced) Dirty))
  in
  let%bind incompatible = Document.acknowledge_save second save Failed in
  let%bind () =
    check (fun () ->
      assert (
        Result.equal (fun _ _ -> false) Value.Error.equal incompatible (Error Stale_save)))
  in
  let%bind attempted = document (Document.prepare_save first) in
  let%bind conflict = document (Document.acknowledge_save first attempted Conflict) in
  let%bind after_conflict = document (Document.read first) in
  let%bind guarded =
    Document.reload
      first
      ~if_unchanged:(guard undone)
      ~policy:Discard_local
      ~contents:(contents "stale")
      ~backing:(version "disk")
  in
  let%bind () =
    check (fun () ->
      assert (Value.Save.Acknowledgement.equal conflict Conflict_recorded);
      assert (Value.Snapshot.equal (snapshot after_conflict) (snapshot fenced));
      assert (
        Result.equal (fun _ _ -> false) Value.Error.equal guarded (Error Stale_guard)))
  in
  let%bind () = command first_view fenced Redo in
  let directed = Input.Selection.create ~anchor:6 ~head:4 |> Or_error.ok_exn in
  let%bind () = command first_view fenced (Select directed) in
  let%bind current = document (Document.read first) in
  let%bind () = set_tabs (false, false) in
  let%bind detached = await first ~mounted:false in
  let%bind () =
    check (fun () ->
      assert (String.equal (text detached) "let α = 2");
      assert (Value.Status.equal (status detached) Dirty);
      assert (
        Input.Selection.equal (Value.Snapshot.selection (snapshot detached)) directed))
  in
  let%bind () = set_tabs (true, true) in
  let%bind remounted = await first ~mounted:true in
  let%bind () = settle () in
  let%bind stale = run_command first_view current Undo in
  let module Anchor = Document.Anchor in
  let old_anchor = Anchor.Scope.of_snapshot current |> Option.value_exn in
  let%bind stale_anchor = Anchor.read first ~scope:old_anchor Caret in
  let%bind stale_edit =
    Document.apply_edits
      first
      ~if_current:current
      ~edits:(batch [ edit ~byte_start:0 ~byte_end:3 "val" ])
      ~selection:directed
  in
  let%bind () =
    check (fun () ->
      expect_edit_error stale_edit Stale_view;
      expect_edit_error stale_anchor Stale_view;
      assert (String.equal (text remounted) (text detached));
      assert (
        Value.Guard.equal
          (Value.Snapshot.guard (snapshot remounted))
          (Value.Snapshot.guard (snapshot detached)));
      assert (
        not
          (Option.equal
             Value.Attachment.equal
             (attachment current)
             (attachment remounted)));
      assert (Result.equal Unit.equal Input.Command_error.equal stale (Error Stale_editor)))
  in
  let%bind () = command first_view remounted Undo in
  let%bind no_history = document (Document.read first) in
  let%bind () =
    check (fun () -> assert (String.equal (text no_history) (text remounted)))
  in
  let%bind loaded =
    document
      (Document.reload
         first
         ~if_unchanged:(guard no_history)
         ~policy:Discard_local
         ~contents:(contents "let α = 7")
         ~backing:(version "disk"))
  in
  let%bind () =
    check (fun () ->
      assert (String.equal (text loaded) "let α = 7");
      assert (Value.Status.equal (status loaded) Clean);
      assert (
        Option.equal Value.Attachment.equal (attachment loaded) (attachment remounted)))
  in
  let%bind () = replace first_view loaded "7" "8" in
  let%bind before_transfer = document (Document.read first) in
  let%bind probe_view, last, recovered =
    change_task app (fun () ->
      Eio.Time.Timeout.run_exn (Eio.Time.Timeout.seconds clock 8.) (fun () ->
        Eio.Switch.run (fun sw ->
          let after = Changes.cursor before_transfer in
          let progress = parked_wait ~sw (fun () -> Changes.await first ~after) in
          expect_edit_error (Changes.await first ~after) Busy;
          await_effect (set_tabs (false, false));
          let detached = await_effect (await first ~mounted:false) in
          B.Expert.Var.set probe_owner (Some first);
          let mounted = await_effect (await first ~mounted:true) in
          assert (String.equal (text mounted) (text detached));
          assert (Value.Status.equal (status mounted) Dirty);
          assert (Option.is_none (Eio.Promise.peek progress));
          let probe_view = edit_at_end first mounted in
          let through =
            match Eio.Promise.await progress with
            | Ok (Advanced through) -> through
            | _ -> failwith "Transferred wait did not receive the destination edit"
          in
          assert (
            Input.Revision.equal (Changes.Cursor.revision through) (revision probe_view));
          let after_edit =
            parked_wait ~sw (fun () -> Changes.await first ~after:through)
          in
          expect_edit_error (Changes.await first ~after:through) Busy;
          let scope = Anchor.Scope.of_snapshot probe_view |> Option.value_exn in
          let observation = await_effect (document (Anchor.read first ~scope Caret)) in
          let anchor_closed =
            parked_wait ~sw (fun () -> Anchor.await_change first ~after:observation)
          in
          expect_edit_error (Anchor.await_change first ~after:observation) Busy;
          let closed_by_request = ref false in
          App.Window.set_close_handler probe (fun reason ->
            check (fun () ->
              assert (Gpuio.Window.Close_reason.equal reason Window_close);
              closed_by_request := true;
              Gpuio.Window.Close_decision.Allow));
          App.Window.request_close probe;
          let last = await_effect (await first ~mounted:false) in
          expect_edit_error (Eio.Promise.await anchor_closed) Stale_view;
          assert !closed_by_request;
          assert (String.equal (text last) "let α = 8x");
          assert (
            Value.Guard.equal
              (Value.Snapshot.guard (snapshot last))
              (Value.Snapshot.guard (snapshot probe_view)));
          let recovered =
            await_effect
              (document (Document.close first ~if_unchanged:(guard last) ~policy:Recover))
          in
          expect_edit_error (Eio.Promise.await after_edit) Closed;
          print_endline "GPUIO_EDITOR_CHANGES_TRANSFER_OK";
          probe_view, last, recovered)))
  in
  let%bind invalid = Document.read first in
  let%bind closed_edit =
    Document.apply_edits
      first
      ~if_current:probe_view
      ~edits:(batch [ edit ~byte_start:0 ~byte_end:3 "val" ])
      ~selection:(selection ~anchor:0 ~head:0)
  in
  let%bind () =
    check (fun () ->
      assert (
        Result.equal (fun _ _ -> false) Value.Error.equal invalid (Error Stale_document));
      expect_edit_error closed_edit Stale_document;
      match recovered with
      | Closed -> failwith "dirty source was not recovered"
      | Recovered value -> assert (Value.Snapshot.equal value (snapshot last)))
  in
  let%bind reopened = document (open_document app "first" "reopened") in
  let%bind () =
    check (fun () ->
      assert (not (Value.Handle.equal (Document.handle first) (Document.handle reopened)));
      mount_errors := [])
  in
  let%bind () = set_duplicate Separate_view in
  let%bind () = await_mount_error mount_errors Stale_document 80 in
  let%bind still_open = document (Document.read reopened) in
  let%bind () = check (fun () -> assert (String.equal (text still_open) "reopened")) in
  let%bind () = exercise_changes app second reopened in
  check complete
;;

let loaded app window first second ~clock ~complete graph =
  let open B.Let_syntax in
  let policy, set_policy = B.state Enabled ~equal:equal_editor_policy graph in
  let first_config =
    let%arr policy = policy in
    source_config policy
  in
  let first_view =
    Document.View.create window ~document:first ~config:first_config graph
  in
  let second_view = Document.View.create window ~document:second ~config graph in
  let duplicate_view = Document.View.create window ~document:first ~config graph in
  let duplicate, set_duplicate = B.state No_duplicate ~equal:equal_duplicate graph in
  let mount_errors = ref [] in
  let peek_first = B.peek first_view graph in
  let peek_second = B.peek second_view graph in
  let tabs, set_tabs = B.state (true, true) ~equal:[%equal: bool * bool] graph in
  let sleep = B.Clock.sleep graph in
  B.Edge.lifecycle
    ~on_activate:
      (let%arr first = first
       and second = second
       and peek_first = peek_first
       and peek_second = peek_second
       and set_tabs = set_tabs
       and set_policy = set_policy
       and set_duplicate = set_duplicate
       and sleep = sleep in
       exercise
         first
         second
         peek_first
         peek_second
         ~sleep
         ~clock
         ~window
         ~mount_errors
         ~set_duplicate
         ~set_tabs
         ~set_policy
         ~complete
         ~app)
    graph;
  let panel ?style key active label editors =
    View.tab_panel
      ~key:(Gpuio.Key.of_string_exn key)
      ?style
      ~label
      ~active
      (List.map editors ~f:(fun editor -> Document.View.view (Or_error.ok_exn editor)))
  in
  let%arr first_view = first_view
  and second_view = second_view
  and duplicate_view = duplicate_view
  and duplicate = duplicate
  and policy = policy
  and shown, first_active = tabs in
  let first_editors =
    if equal_duplicate duplicate Same_view
    then [ first_view; first_view ]
    else [ first_view ]
  in
  let style =
    Gpuio.Style.create_exn [ Disabled (equal_editor_policy policy Disabled_ancestor) ]
  in
  View.column
    ((if shown then [ panel ~style "first" first_active "First" first_editors ] else [])
     @ [ panel "second" (not first_active) "Second" [ second_view ] ]
     @
     if equal_duplicate duplicate Separate_view
     then [ panel "duplicate" false "Duplicate" [ duplicate_view ] ]
     else [])
;;

let component app ~clock ~complete window graph =
  let open B.Let_syntax in
  let opened, set_opened = B.state_opt graph in
  B.Edge.lifecycle
    ~on_activate:
      (let%arr set_opened = set_opened in
       let open E.Let_syntax in
       let%bind first = document (open_document app "first" "let α = 1") in
       let%bind second = document (open_document app "second" "let β = 3") in
       let%bind duplicate = open_document app "first" "unexpected" in
       let%bind () =
         check (fun () ->
           assert (
             Result.equal
               (fun _ _ -> false)
               Value.Error.equal
               duplicate
               (Error Already_open)))
       in
       set_opened (Some (first, second)))
    graph;
  match%sub opened with
  | None -> B.return (View.text "Loading source")
  | Some (first, second) -> loaded app window first second ~clock ~complete graph
;;

let bulk_component selected others ~expose window graph =
  let open B.Let_syntax in
  let selected = B.Expert.Var.value selected in
  let owner = B.map selected ~f:fst in
  let first = Document.View.create window ~document:owner ~config graph in
  let peek = B.peek first graph in
  B.Edge.lifecycle
    ~on_activate:
      (let%arr peek = peek in
       check (fun () -> expose := Some peek))
    graph;
  let panel index active view =
    View.tab_panel
      ~key:(Gpuio.Key.of_int index)
      ~label:(Int.to_string index)
      ~active
      [ Document.View.view (Or_error.ok_exn view) ]
  in
  let inactive =
    List.mapi others ~f:(fun index owner ->
      let view = Document.View.create window ~document:(B.return owner) ~config graph in
      let%arr view = view in
      panel (index + 1) false view)
    |> B.all
  in
  let%arr first = first
  and _, show = selected
  and inactive = inactive in
  View.column (if show then panel 0 true first :: inactive else inactive)
;;

let exercise_bulk_mounts app ~clock ~cancelled ~closed =
  let source = "let fixture = 1\n" in
  let contents =
    source
    ^ String.init
        (Input.max_text_bytes - String.length source)
        ~f:(fun index -> if index % 64 = 63 then '\n' else ' ')
  in
  let name window editor = sprintf "bulk-%d-%d" window editor in
  (* Six editors reserve about 48 MiB per window. Eighteen initial snapshots
     would occupy over 4 MiB even before framing. *)
  let groups =
    List.init 3 ~f:(fun window ->
      List.init 6 ~f:(fun editor ->
        await_effect (document (open_document app (name window editor) contents))))
  in
  let windows =
    List.mapi groups ~f:(fun index owners ->
      let selected = B.Expert.Var.create (List.hd_exn owners, true) in
      let expose = ref None in
      let window =
        App.open_window
          app
          ~focus:false
          ~width:280.
          ~height:160.
          ~title:(sprintf "GPUIO retained source restore %d" index)
          (bulk_component selected (List.tl_exn owners) ~expose)
        |> Or_error.ok_exn
      in
      window, selected, expose)
  in
  let rec await_attachment owner ~mounted attempts =
    let current = await_effect (document (Changes.resnapshot owner)) in
    if Bool.equal mounted (Option.is_some (attachment current))
    then current
    else if attempts = 0
    then failwith "bulk restore attachment did not settle"
    else (
      Eio.Time.Mono.sleep clock 0.02;
      await_attachment owner ~mounted (attempts - 1))
  in
  let mounted owner = await_attachment owner ~mounted:true 250 in
  let peek expose =
    match await_effect (Option.value_exn !expose) with
    | Bonsai.Computation_status.Active view -> Or_error.ok_exn view
    | Inactive -> failwith "mounted bulk source controller is inactive"
  in
  let expect_stale result =
    assert (
      Result.equal
        (fun _ _ -> false)
        Input.Command_error.equal
        result
        (Error Stale_editor))
  in
  List.iter groups ~f:(fun owners ->
    List.iter owners ~f:(fun owner ->
      assert (String.equal (text (mounted owner)) contents)));
  let exercise window_views owners =
    let _, _, expose = window_views in
    let owner = List.hd_exn owners in
    let current = mounted owner in
    let view = peek expose in
    let selected = selection ~anchor:3 ~head:1 in
    await_effect
      (editor (Document.View.command view ~if_attached:current (Select selected)));
    assert (
      Input.Selection.equal (Value.Snapshot.selection (snapshot (mounted owner))) selected);
    ignore
      (await_effect
         (editor
            (Document.View.search view ~if_attached:current (Open { replace = false })))
       : Search.Response.t);
    let query = Search.Query.create "fixture" |> Or_error.ok_exn in
    (match
       await_effect
         (editor
            (Document.View.search
               view
               ~if_attached:current
               (Set_query { query; case = Sensitive })))
     with
     | Observed search -> assert (Search.Snapshot.match_count search = 1)
     | Replaced _ -> failwith "bulk restore search unexpectedly edited source");
    owner, view, current
  in
  let mounted_views = List.map2_exn windows groups ~f:exercise in
  let first, before, old = List.hd_exn mounted_views in
  let first_window, selected, expose = List.hd_exn windows in
  let delayed = Document.View.command before ~if_attached:old Undo in
  B.Expert.Var.set selected (first, false);
  let detached = await_attachment first ~mounted:false 250 in
  ignore
    (await_effect
       (document (Document.close first ~if_unchanged:(guard detached) ~policy:Discard))
     : Document.Close_result.t);
  let reopened = await_effect (document (open_document app (name 0 0) contents)) in
  B.Expert.Var.set selected (reopened, true);
  let fresh = mounted reopened in
  let node value =
    (Value.Expert.attachment_to_wire (Option.value_exn (attachment value))).node
  in
  assert (not (Value.Handle.equal (Document.handle first) (Document.handle reopened)));
  assert (not (Gpuio_protocol.Node_id.equal (node old) (node fresh)));
  expect_stale (await_effect delayed);
  expect_stale (await_effect (Document.View.search before ~if_attached:old Read));
  let replacement = peek expose in
  ignore
    (await_effect (editor (Document.View.search replacement ~if_attached:fresh Read))
     : Search.Response.t);
  let before_close = Document.View.command replacement ~if_attached:fresh Undo in
  App.Window.close first_window;
  assert (
    Result.equal
      (fun () () -> true)
      Input.Command_error.equal
      (await_effect before_close)
      (Error Closed));
  let window_scope =
    match windows with
    | _ :: (window, _, _) :: _ -> App.Window.scope window
    | _ -> assert false
  in
  let waiting scope f =
    Scope.start scope ~f ~on_result:(fun _ ->
      check (fun () -> failwith "shutdown delivered a scoped wait result"))
    |> Or_error.ok_exn
    |> ignore
  in
  let normal, protected =
    match List.tl_exn mounted_views with
    | [ (normal, _, _); (protected, _, _) ] -> normal, protected
    | _ -> assert false
  in
  let normal_cursor = Changes.cursor (mounted normal) in
  let protected_cursor = Changes.cursor (mounted protected) in
  let timeout = Eio.Time.Timeout.seconds clock 5. in
  let await owner after =
    Eio.Time.Timeout.run_exn timeout (fun () -> Changes.await owner ~after)
  in
  waiting window_scope (fun () ->
    match await normal normal_cursor with
    | exception Eio.Cancel.Cancelled _ -> cancelled := true
    | _ -> failwith "wait should be cancelled with its window scope");
  waiting (App.scope app) (fun () ->
    Eio.Cancel.protect (fun () ->
      expect_edit_error (await protected protected_cursor) Closed;
      closed := true));
  expect_edit_error (await normal normal_cursor) Busy;
  expect_edit_error (await protected protected_cursor) Busy;
  print_endline "GPUIO_RETAINED_EDITOR_BULK_MOUNT_OK"
;;

let run () =
  let completed = ref false in
  let cancelled = ref false in
  let closed = ref false in
  App.run (fun env app ->
    let clock = Eio.Stdenv.mono_clock env in
    let complete () =
      Scope.start
        (App.scope app)
        ~f:(fun () -> exercise_bulk_mounts app ~clock ~cancelled ~closed)
        ~on_result:(fun result ->
          check (fun () ->
            Or_error.ok_exn result;
            completed := true;
            App.shutdown app))
      |> Or_error.ok_exn
      |> ignore
    in
    App.open_window
      app
      ~focus:true
      ~width:460.
      ~height:300.
      ~title:"GPUIO retained source editor test"
      (component app ~clock ~complete)
    |> Or_error.ok_exn
    |> ignore);
  assert !completed;
  assert !cancelled;
  assert !closed;
  print_endline "GPUIO_EDITOR_CHANGES_SHUTDOWN_OK";
  print_endline "GPUIO_RETAINED_EDITOR_PUBLIC_OK"
;;
