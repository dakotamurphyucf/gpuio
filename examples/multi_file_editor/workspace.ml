open Core
module B = Bonsai.Cont
module E = Bonsai.Effect
module App = Gpuio_eio.App
module Scope = Gpuio_eio.Scope
module Document = Gpuio_eio.Editor_document
module Value = Gpuio.Editor_document
module Input = Gpuio.Text_input
module View = Gpuio_bonsai.View
module Var = B.Expert.Var
module Discard_confirmation = Unique_id.Int63 ()

type discard_target =
  | Current_file
  | Last_checkpoint
[@@deriving sexp_of]

type action =
  | Open of int
  | Select of int
  | Close
  | Save
  | Reload
  | Review_discard
  | Keep_draft of Discard_confirmation.t
  | Confirm_discard of Discard_confirmation.t * discard_target
  | Undo
  | Redo
  | Page of int
[@@deriving sexp_of]

type tab =
  { owner : Document.t
  ; mutable checkpoint : Value.Contents.t * Value.Backing.Version.t
  }

type state =
  { tabs : tab Int.Map.t
  ; active : int option
  ; page : int
  }

type highlighting =
  | Pending
  | Composing
  | Applied of Source.Coverage.t

type discard_prompt =
  { confirmation : Discard_confirmation.t
  ; if_unchanged : Document.Guard.t
  }

type 'a t =
  { app : App.t
  ; scope : Scope.t
  ; pause : unit -> unit
  ; files : 'a Files.t
  ; state : state Var.t
  ; notice : string Var.t
  ; highlighting : highlighting Var.t
  ; discard_prompt : discard_prompt option Var.t
  ; mutable watch : Scope.Task.t option
  ; mutable operation : Scope.Task.t option
  ; mutable peek_views : Document.View.t Int.Map.t Bonsai.Computation_status.t E.t
  }

let await_effect request =
  let result, resolve = Eio.Promise.create () in
  E.Expert.handle (E.map request ~f:(Eio.Promise.resolve resolve));
  Eio.Promise.await result
;;

let create app clock files =
  { app
  ; scope = Scope.child (App.scope app) ~name:"source-workspace" |> Or_error.ok_exn
  ; pause = (fun () -> Eio.Time.Mono.sleep clock 0.025)
  ; files
  ; state = Var.create { tabs = Int.Map.empty; active = None; page = 0 }
  ; notice = Var.create "Open a source file"
  ; highlighting = Var.create Pending
  ; discard_prompt = Var.create None
  ; watch = None
  ; operation = None
  ; peek_views = E.return Bonsai.Computation_status.Inactive
  }
;;

let owner t slot =
  Map.find (Var.get t.state).tabs slot |> Option.map ~f:(fun tab -> tab.owner)
;;

let discard_confirmation t =
  Option.map (Var.get t.discard_prompt) ~f:(fun prompt -> prompt.confirmation)
;;

let coverage t =
  match Var.get t.highlighting with
  | Applied coverage -> Some coverage
  | Pending | Composing -> None
;;

let snapshot = Document.Snapshot.value
let attachment current = Value.Snapshot.attachment (snapshot current)
let text current = Value.Snapshot.contents (snapshot current) |> Value.Contents.text
let guard = Document.Snapshot.guard

let checked print result =
  Result.map_error result ~f:(fun value -> Error.create_s (print value))
;;

let document request = checked Value.Error.sexp_of_t (await_effect request)

let stop_highlighting t =
  Option.iter t.watch ~f:(fun task ->
    Scope.Task.cancel task;
    while not (Scope.Task.is_finished task) do
      t.pause ()
    done);
  t.watch <- None;
  Var.set t.highlighting Pending
;;

let await_attachment t owner ~mounted =
  let rec wait remaining =
    let%bind.Or_error current = document (Document.Changes.resnapshot owner) in
    if Bool.equal (Option.is_some (attachment current)) mounted
    then Ok current
    else if remaining = 0
    then Or_error.error_string "The source view did not settle"
    else (
      t.pause ();
      wait (remaining - 1))
  in
  wait 100
;;

let highlight t owner ~page =
  let rec update current =
    let continue () =
      let after = Document.Changes.cursor current in
      let%bind.Or_error _ =
        Document.Changes.await owner ~after |> checked Value.Error.sexp_of_t
      in
      refresh ()
    in
    if Option.is_some (Value.Snapshot.composition (snapshot current))
    then (
      Var.set t.highlighting Composing;
      continue ())
    else (
      let coverage, spans = Source.highlights (text current) ~page in
      match
        await_effect
          (Document.set_highlights owner ~if_current:current ~layer:Lexical ~spans)
      with
      | Ok () ->
        Var.set t.highlighting (Applied coverage);
        continue ()
      | Error (Stale_revision | Composing) -> refresh ()
      | Error error -> checked Value.Error.sexp_of_t (Error error))
  and refresh () =
    let%bind.Or_error current = document (Document.Changes.resnapshot owner) in
    update current
  in
  let%bind.Or_error current = await_attachment t owner ~mounted:true in
  update current
;;

let restart_highlighting t =
  stop_highlighting t;
  let state = Var.get t.state in
  let active = Option.bind state.active ~f:(fun slot -> Map.find state.tabs slot) in
  Option.iter active ~f:(fun tab ->
    let report = function
      | Ok (Ok ()) -> E.Ignore
      | Ok (Error error) | Error error ->
        E.of_thunk (fun () -> Var.set t.notice (Error.to_string_hum error))
    in
    t.watch
    <- Some
         (Scope.start
            t.scope
            ~f:(fun () -> highlight t tab.owner ~page:state.page)
            ~on_result:report
          |> Or_error.ok_exn))
;;

let set_tabs t state =
  Var.set t.state state;
  restart_highlighting t
;;

let name t slot =
  List.nth (Files.names t.files) slot
  |> Or_error.of_option ~error:(Error.of_string "Unknown file")
;;

let resolve_active t =
  let state = Var.get t.state in
  let%bind.Or_error slot =
    Or_error.of_option state.active ~error:(Error.of_string "Open a file first")
  in
  let tab = Map.find_exn state.tabs slot in
  let%map.Or_error name = name t slot in
  state, slot, name, tab
;;

let open_tab t slot =
  let state = Var.get t.state in
  let%bind.Or_error filename = name t slot in
  let%map.Or_error tab =
    match Map.find state.tabs slot with
    | Some tab -> Ok tab
    | None ->
      let%bind.Or_error id = Value.Id.of_string filename in
      let%bind.Or_error ((contents, backing) as checkpoint) =
        Files.load t.files filename
      in
      let%map.Or_error owner =
        document (Document.open_document t.app ~id ~contents ~backing:(Version backing))
      in
      { owner; checkpoint }
  in
  set_tabs
    t
    { tabs = Map.set state.tabs ~key:slot ~data:tab; active = Some slot; page = 0 }
;;

let select_tab t slot =
  let state = Var.get t.state in
  if not (Map.mem state.tabs slot)
  then Or_error.error_string "That file is closed"
  else (
    set_tabs t { state with active = Some slot; page = 0 };
    Ok ())
;;

let close_tab t state slot owner =
  let%bind.Or_error current = document (Document.read owner) in
  if not (Value.Status.equal (Value.Snapshot.status (snapshot current)) Clean)
  then Or_error.error_string "Save your changes before closing"
  else (
    let tabs = Map.remove state.tabs slot in
    set_tabs t { tabs; active = Option.map (Map.min_elt tabs) ~f:fst; page = 0 };
    let closed =
      let%bind.Or_error _ = await_attachment t owner ~mounted:false in
      document (Document.close owner ~if_unchanged:(guard current) ~policy:Require_clean)
    in
    match closed with
    | Ok Closed -> Ok ()
    | Ok (Recovered _) -> assert false
    | Error error ->
      (* An edit could land while the old view was being detached. *)
      set_tabs t state;
      Error error)
;;

let save t name tab =
  let%bind.Or_error capture = document (Document.prepare_save tab.owner) in
  let contents = Document.Save.contents capture in
  let outcome =
    Files.save t.files name ~expected:(Document.Save.backing capture) contents
  in
  let%bind.Or_error result =
    document (Document.acknowledge_save tab.owner capture outcome)
  in
  match result, outcome with
  | (Saved_current | Saved_earlier), Persisted backing ->
    tab.checkpoint <- contents, backing;
    Ok ()
  | Conflict_recorded, _ ->
    Or_error.error_string
      "The file changed on disk. Keep your draft or choose Discard draft."
  | Failure_recorded, _ -> Or_error.error_string "The file could not be saved"
  | (Saved_current | Saved_earlier), _ ->
    Or_error.error_string "The save acknowledgement did not match the file result"
;;

let reload tab ~if_unchanged ~policy ((contents, backing) as checkpoint) =
  let result =
    await_effect (Document.reload tab.owner ~if_unchanged ~policy ~contents ~backing)
  in
  let%map.Or_error _ =
    match policy, result with
    | Value.Reload_policy.Discard_local, Error (Stale_guard | Composing) ->
      Or_error.error_string
        "The draft changed or is composing. Review it again before discarding."
    | _ -> checked Value.Error.sexp_of_t result
  in
  tab.checkpoint <- checkpoint
;;

let review_discard t owner =
  let%bind.Or_error current = document (Document.read owner) in
  match Value.Snapshot.status (snapshot current) with
  | Clean -> Or_error.error_string "The draft is clean. Choose Reload to read the file."
  | Composing -> Or_error.error_string "Finish composing before discarding the draft."
  | Dirty ->
    Var.set
      t.discard_prompt
      (Some
         { confirmation = Discard_confirmation.create (); if_unchanged = guard current });
    Ok ()
;;

let take_discard_prompt t confirmation =
  match Var.get t.discard_prompt with
  | Some prompt when Discard_confirmation.equal prompt.confirmation confirmation ->
    Var.set t.discard_prompt None;
    Some prompt
  | _ -> None
;;

let history t slot owner action =
  let%bind.Or_error current = await_attachment t owner ~mounted:true in
  let views =
    match await_effect t.peek_views with
    | Active views -> views
    | Inactive -> Int.Map.empty
  in
  let%bind.Or_error view =
    Map.find views slot
    |> Or_error.of_option ~error:(Error.of_string "No mounted source view")
  in
  await_effect (Document.View.command view ~if_attached:current action)
  |> checked Input.Command_error.sexp_of_t
;;

let move_page t state owner delta =
  let page = state.page + delta in
  let%bind.Or_error current = await_attachment t owner ~mounted:true in
  let%bind.Or_error offset =
    Source.page_start (text current) ~page
    |> Or_error.of_option ~error:(Error.of_string "No source page in that direction")
  in
  let%bind.Or_error selection = Input.Selection.create ~anchor:offset ~head:offset in
  let%map.Or_error _ =
    document (Document.navigate owner ~if_current:current Reveal ~selection)
  in
  set_tabs t { state with page }
;;

let perform t action =
  (match action with
   | Keep_draft _ | Confirm_discard _ -> ()
   | _ -> Var.set t.discard_prompt None);
  match action with
  | Open slot -> open_tab t slot
  | Select slot -> select_tab t slot
  | action ->
    let%bind.Or_error state, slot, name, tab = resolve_active t in
    (match action with
     | Close -> close_tab t state slot tab.owner
     | Save -> save t name tab
     | Reload ->
       let%bind.Or_error current = document (Document.read tab.owner) in
       let%bind.Or_error checkpoint = Files.load t.files name in
       reload tab ~if_unchanged:(guard current) ~policy:If_clean checkpoint
     | Review_discard -> review_discard t tab.owner
     | Keep_draft confirmation ->
       ignore (take_discard_prompt t confirmation : discard_prompt option);
       Ok ()
     | Confirm_discard (confirmation, target) ->
       let%bind.Or_error prompt =
         take_discard_prompt t confirmation
         |> Or_error.of_option
              ~error:(Error.of_string "Review the draft again before discarding.")
       in
       let%bind.Or_error checkpoint =
         match target with
         | Current_file -> Files.load t.files name
         | Last_checkpoint -> Ok tab.checkpoint
       in
       reload tab ~if_unchanged:prompt.if_unchanged ~policy:Discard_local checkpoint
     | Undo -> history t slot tab.owner Undo
     | Redo -> history t slot tab.owner Redo
     | Page delta -> move_page t state tab.owner delta
     | Open _ | Select _ -> assert false)
;;

let trigger t action =
  E.of_thunk (fun () ->
    if Option.is_none t.operation
    then (
      let on_result result =
        E.of_thunk (fun () ->
          t.operation <- None;
          let message =
            match Or_error.join result with
            | Ok () -> ""
            | Error error -> Error.to_string_hum error
          in
          Var.set t.notice message)
      in
      t.operation
      <- Some
           (Scope.start t.scope ~f:(fun () -> perform t action) ~on_result
            |> Or_error.ok_exn)))
;;

let request_window_close t =
  E.of_thunk (fun () ->
    if Map.is_empty (Var.get t.state).tabs && Option.is_none t.operation
    then Gpuio.Window.Close_decision.Allow
    else (
      Var.set t.notice "Close the source tabs before closing the window";
      Keep_open))
;;

let component t window graph =
  let open B.Let_syntax in
  let state = Var.value t.state in
  let tabs = B.map state ~f:(fun state -> state.tabs) in
  let config =
    Input.Config.create ~mode:Source_code ~label:"Source" ~searchable:true ()
    |> Or_error.ok_exn
  in
  let views =
    B.assoc
      (module Int)
      tabs
      ~f:(fun _ tab graph ->
        let document = B.map tab ~f:(fun tab -> tab.owner) in
        Document.View.create window ~document ~config:(B.return config) graph
        |> B.map ~f:Or_error.ok_exn)
      graph
  in
  let peek = B.peek views graph in
  B.Edge.lifecycle
    ~on_activate:
      (let%arr peek = peek in
       E.of_thunk (fun () -> t.peek_views <- peek))
    graph;
  let%arr state = state
  and views = views
  and notice = Var.value t.notice
  and highlighting = Var.value t.highlighting
  and discard_prompt = Var.value t.discard_prompt in
  let button label action = View.button label ~on_click:(trigger t action) in
  let names = Files.names t.files in
  let file_buttons =
    List.mapi names ~f:(fun slot name ->
      if Map.mem state.tabs slot
      then button name (Select slot)
      else button ("Open " ^ name) (Open slot))
  in
  let open_buttons =
    match state.active with
    | None -> []
    | Some _ ->
      [ View.row
          [ button "Save" Save
          ; button "Reload" Reload
          ; button "Discard draft" Review_discard
          ; button "Close tab" Close
          ]
      ; View.row
          [ button "Undo" Undo
          ; button "Redo" Redo
          ; button "Previous page" (Page (-1))
          ; button "Next page" (Page 1)
          ]
      ]
  in
  let discard_buttons =
    Option.to_list
      (Option.map discard_prompt ~f:(fun { confirmation; if_unchanged = _ } ->
         View.row
           [ View.text "Discard unsaved changes?"
           ; button "Keep draft" (Keep_draft confirmation)
           ; button "Discard and reload" (Confirm_discard (confirmation, Current_file))
           ; button
               "Discard to last checkpoint"
               (Confirm_discard (confirmation, Last_checkpoint))
           ]))
  in
  let panels =
    Map.to_alist views
    |> List.map ~f:(fun (slot, view) ->
      let label = List.nth_exn names slot in
      let style = Gpuio.Style.create_exn [ Height (Gpuio.Length.px_exn 340.) ] in
      View.tab_panel
        ~key:(Gpuio.Key.of_int slot)
        ~label
        ~active:(Option.equal Int.equal state.active (Some slot))
        [ Document.View.view ~style view ])
  in
  let coverage =
    match highlighting with
    | Pending -> []
    | Composing -> [ View.text "Composing text" ]
    | Applied (Whole count) -> [ View.text (sprintf "%d spans · whole file" count) ]
    | Applied (Page count) ->
      [ View.text (sprintf "%d spans · page %d" count (state.page + 1)) ]
    | Applied Plain -> [ View.text "This page exceeds the highlight budget" ]
  in
  View.column
    ([ View.row file_buttons ]
     @ open_buttons
     @ discard_buttons
     @ (if String.is_empty notice then [] else [ View.text notice ])
     @ coverage
     @ panels)
;;
