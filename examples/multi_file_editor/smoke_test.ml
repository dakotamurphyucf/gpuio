open Core
open Multi_file_editor_support
module App = Gpuio_eio.App
module Document = Gpuio_eio.Editor_document
module Value = Gpuio.Editor_document
module Input = Gpuio.Text_input
module Scope = Gpuio_eio.Scope

let filenames = [ "notes.txt"; "intro.txt"; "main.txt" ]

let fixtures =
  let ordinary ~bytes ~lines ~ending line =
    let width = bytes / lines in
    let padding = width - String.length line - String.length ending in
    String.concat
      (List.init lines ~f:(fun index ->
         let extra = if index < bytes % lines then 1 else 0 in
         line ^ String.make (padding + extra) ' ' ^ ending))
  in
  [ ordinary ~bytes:1536 ~lines:30 ~ending:"\r\n" "title = \"café á 界\""
  ; ordinary ~bytes:7600 ~lines:109 ~ending:"\n" "example usage 42"
  ; ordinary ~bytes:12178 ~lines:326 ~ending:"\n" "let path = \"hello\" 123"
  ]
;;

let boundary =
  let four_tokens = "let item = \"example\" 123\n" in
  let two_tokens = "x 1" ^ String.make 21 ' ' ^ "\n" in
  String.init Value.Limits.max_source_bytes ~f:(fun index ->
    let width = String.length four_tokens in
    let page = index / width / Source.lines_per_page in
    let line = if page = 64 then two_tokens else four_tokens in
    line.[index % width])
;;

let dense =
  String.concat
    (List.init (Value.Limits.max_highlight_spans_per_layer + 1) ~f:(fun _ -> "x "))
;;

let expect result = Or_error.ok_exn result

let document effect_result =
  Workspace.await_effect effect_result
  |> Result.map_error ~f:(fun error -> Error.create_s (Value.Error.sexp_of_t error))
  |> expect
;;

let snapshot = Document.Snapshot.value
let selection current = Value.Snapshot.selection (snapshot current)
let text current = Value.Contents.text (Value.Snapshot.contents (snapshot current))
let cursor offset = Input.Selection.create ~anchor:offset ~head:offset |> expect

let edit owner current =
  let replacement = Value.Contents.of_string "change " |> expect in
  let edit = Value.Edit.create ~byte_start:0 ~byte_end:0 ~replacement |> expect in
  let edits = Value.Edit_batch.create [ edit ] |> expect in
  Document.apply_edits owner ~if_current:current ~edits ~selection:(cursor 7)
;;

let wait clock f =
  let rec poll remaining =
    match f () with
    | Some value -> value
    | None ->
      if remaining = 0 then failwith "Timed out waiting for rendered sample state";
      Eio.Time.Mono.sleep clock 0.025;
      poll (remaining - 1)
  in
  poll 100
;;

let require condition message = if not condition then failwith message

let run directory ~clock ~report ~closed_checkpoint app workspace =
  let path name = Eio.Path.(directory / name) in
  List.iter2_exn filenames fixtures ~f:(fun name contents ->
    Eio.Path.save ~create:(`Exclusive 0o755) (path name) contents);
  let link = path "alias.txt" in
  Eio.Path.symlink ~link_to:(List.hd_exn filenames) link;
  let alias = Files.create directory [ "alias.txt" ] |> expect in
  require (Result.is_error (Files.load alias "alias.txt")) "A symlink was opened";
  let tracked = path (List.hd_exn filenames) in
  let original_mode = (Eio.Path.stat ~follow:false tracked).perm in
  let store slot contents =
    Eio.Path.save
      ~create:(`Or_truncate 0o600)
      (path (List.nth_exn filenames slot))
      contents
  in
  let act action =
    Workspace.perform workspace action
    |> Or_error.tag_s ~tag:(Workspace.sexp_of_action action)
    |> expect
  in
  let owner slot = Workspace.owner workspace slot |> Option.value_exn in
  let read slot = document (Document.Changes.resnapshot (owner slot)) in
  let highlighted matches =
    wait clock (fun () -> Option.filter (Workspace.coverage workspace) ~f:matches)
    |> ignore
  in
  let ordinary () =
    highlighted (function
      | Whole count -> count > 0
      | _ -> false)
  in
  let page count = highlighted (Source.Coverage.equal (Page count)) in
  List.iteri fixtures ~f:(fun slot contents ->
    act (Open slot);
    ordinary ();
    require (String.equal (text (read slot)) contents) "Fixture bytes changed on open");
  act (Select 0);
  ordinary ();
  report "GPUIO_MULTI_FILE_EDITOR_ORDINARY";
  let before = read 0 in
  let edited = document (edit (owner 0) before) in
  report "GPUIO_MULTI_FILE_EDITOR_EDIT";
  let changed = text edited in
  require (String.is_prefix changed ~prefix:"change ") "Atomic edit did not apply";
  let stale =
    Workspace.await_effect
      (Document.set_highlights
         (owner 0)
         ~if_current:before
         ~layer:Lexical
         ~spans:Value.Highlight.Spans.empty)
  in
  require
    ([%equal: (unit, Value.Error.t) Result.t] stale (Error Stale_revision))
    "A stale layer was accepted";
  highlighted (Source.Coverage.equal (Whole 61));
  let wait_status =
    Eio.Time.Timeout.run_exn (Eio.Time.Timeout.seconds clock 2.) (fun () ->
      Document.Changes.await (owner 0) ~after:(Document.Changes.cursor edited))
  in
  (match wait_status with
   | Error Busy -> ()
   | _ -> failwith "Expected exactly one active source change consumer");
  report "GPUIO_MULTI_FILE_EDITOR_WAIT";
  let close_window = Workspace.await_effect (Workspace.request_window_close workspace) in
  require
    (Gpuio.Window.Close_decision.equal close_window Keep_open)
    "Dirty window close was accepted";
  require (Result.is_error (Workspace.perform workspace Close)) "Dirty close was accepted";
  act (Select 1);
  ordinary ();
  act (Select 0);
  ordinary ();
  act Undo;
  require (String.equal (text before) (text (read 0))) "Retained undo was lost";
  act Redo;
  require (String.equal changed (text (read 0))) "Retained redo was lost";
  act Save;
  require (String.equal changed (Eio.Path.load tracked)) "Save did not write exact bytes";
  require
    (Int.equal original_mode (Eio.Path.stat ~follow:false tracked).perm)
    "Save changed Unix permissions";
  require
    (String.equal (Eio.Path.read_link link) (List.hd_exn filenames))
    "Save changed a sibling symlink";
  let clean_reload = "saved from another process\n" in
  store 0 clean_reload;
  act Reload;
  require
    (String.equal (text (read 0)) clean_reload)
    "Reload did not see the new backing bytes";
  let retained = owner 0 in
  let draft = document (edit retained (read 0)) |> text in
  let foreign = "foreign saved version\n" in
  store 0 foreign;
  let rejected action message =
    require (Result.is_error (Workspace.perform workspace action)) message
  in
  let review_discard () =
    act Review_discard;
    Workspace.discard_confirmation workspace |> Option.value_exn
  in
  rejected Save "Stale save overwrote the backing file";
  rejected Reload "Ordinary reload discarded the dirty draft";
  rejected Close "Ordinary close discarded the dirty draft";
  let canceled = review_discard () in
  act (Keep_draft canceled);
  require (String.equal draft (text (read 0))) "Cancel discarded the draft";
  let first = review_discard () in
  rejected
    (Confirm_discard (canceled, Current_file))
    "A canceled confirmation authorized another draft";
  let late = document (edit retained (read 0)) |> text in
  rejected
    (Confirm_discard (first, Current_file))
    "Stale confirmation discarded a later edit";
  let retained_after_rejection = read 0 in
  require
    (Option.is_some (Value.Snapshot.attachment (snapshot retained_after_rejection)))
    "Stale discard detached the source view";
  require (String.equal late (text retained_after_rejection)) "Rejected discard lost text";
  require (String.equal foreign (Eio.Path.load tracked)) "Conflict changed disk";
  let confirmed = review_discard () in
  act (Confirm_discard (confirmed, Current_file));
  let reloaded = read 0 in
  require
    (Value.Status.equal (Value.Snapshot.status (snapshot reloaded)) Clean
     && String.equal foreign (text reloaded)
     && String.equal foreign (Eio.Path.load tracked))
    "Confirmed reload did not preserve the external file";
  act Close;
  act (Open 0);
  ordinary ();
  rejected
    (Confirm_discard (confirmed, Current_file))
    "A consumed confirmation authorized a reopened document";
  require (String.equal foreign (text (read 0))) "Reopen lost the external file";
  require
    (not (Value.Handle.equal (Document.handle retained) (Document.handle (owner 0))))
    "Reopen reused the discarded document's incarnation";
  report "GPUIO_MULTI_FILE_EDITOR_CONFLICT_RECOVERY_OK";
  act (Select 2);
  act Close;
  store 2 boundary;
  let last_handle = ref None in
  for cycle = 1 to 16 do
    act (Open 2);
    page 160;
    let old_owner = owner 2 in
    let handle = Document.handle old_owner in
    require
      (not (Option.equal Value.Handle.equal !last_handle (Some handle)))
      "Reopen reused the closed handle";
    last_handle := Some handle;
    let old = read 2 in
    require (String.equal (text old) boundary) "Large source changed across reopen";
    if cycle = 1
    then (
      for _ = 1 to 64 do
        act (Page 1)
      done;
      page 80;
      let selected = Input.Selection.head (selection (read 2)) in
      let expected = Source.page_start boundary ~page:64 |> Option.value_exn in
      require
        (selected = expected && selected > 4096)
        "Distant page did not select the expected byte";
      report
        (sprintf
           "GPUIO_MULTI_FILE_EDITOR_PAGE bytes=%d byte=%d first_spans=160 \
            distant_spans=80"
           (String.length boundary)
           selected));
    act Close;
    ordinary ();
    require
      (Option.is_none (Workspace.owner workspace 2))
      "Closed tab still retained an owner";
    (match Workspace.await_effect (Document.read old_owner) with
     | Error Stale_document -> ()
     | _ -> failwith "Native document survived close");
    require
      ((Scope.stats (App.scope app)).tasks = 2)
      "Closed checkpoint leaked a scope task";
    report (sprintf "GPUIO_MULTI_FILE_EDITOR_CLOSED cycle=%d" cycle);
    closed_checkpoint cycle
  done;
  store 2 (boundary ^ "x");
  require
    (Result.is_error (Workspace.perform workspace (Open 2)))
    "Oversized file was opened";
  require
    (Option.is_none (Workspace.owner workspace 2))
    "Oversized file retained a document";
  store 2 dense;
  act (Open 2);
  highlighted (Source.Coverage.equal Plain);
  let current = read 2 in
  require (String.equal dense (text current)) "Dense line changed across load";
  let updated = document (edit (owner 2) current) in
  require
    (String.is_prefix (text updated) ~prefix:"change ")
    "Plain fallback disabled editing";
  act Undo;
  act Close;
  act (Select 1);
  ordinary ();
  let other = owner 1 in
  let checkpoint = document (edit other (read 1)) |> text in
  act Save;
  let later = document (edit other (read 1)) |> text in
  let missing = path (List.nth_exn filenames 1) in
  let invalid = "invalid\000external\n" in
  store 1 invalid;
  let blocked = review_discard () in
  rejected (Confirm_discard (blocked, Current_file)) "Invalid source was loaded";
  require (String.equal later (text (read 1))) "Failed reload lost the draft";
  require (String.equal invalid (Eio.Path.load missing)) "Invalid backing bytes changed";
  Eio.Path.unlink missing;
  let blocked = review_discard () in
  rejected (Confirm_discard (blocked, Current_file)) "Missing source was loaded";
  require (String.equal later (text (read 1))) "Missing file reload lost the draft";
  let confirmed = review_discard () in
  act (Confirm_discard (confirmed, Last_checkpoint));
  let recovered = read 1 in
  require
    (Value.Status.equal (Value.Snapshot.status (snapshot recovered)) Clean
     && String.equal checkpoint (text recovered))
    "The last acknowledged checkpoint was not restored";
  act Close;
  require (not (Eio.Path.is_file missing)) "Checkpoint recovery recreated a deleted file";
  report "GPUIO_MULTI_FILE_EDITOR_MISSING_SOURCE_RECOVERY_OK";
  act Close;
  let close_window = Workspace.await_effect (Workspace.request_window_close workspace) in
  require
    (Gpuio.Window.Close_decision.equal close_window Allow)
    "Empty workspace rejected window close";
  Workspace.stop_highlighting workspace;
  require ((Scope.stats (App.scope app)).tasks = 1) "Source tasks remained at shutdown";
  report "GPUIO_MULTI_FILE_EDITOR_SELF_TEST_OK"
;;
