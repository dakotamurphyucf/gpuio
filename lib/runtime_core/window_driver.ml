open Core
module B = Bonsai.Cont
module R = Gpuio.Reconciler
module Wire = Gpuio_protocol.Wire

type pending =
  { update : unit Bonsai.Effect.t R.update
  ; revision : int64
  ; lifecycles : Bonsai_driver.Lifecycle_snapshot.t
  ; mutable submitted : bool
  }

type rejected_placement =
  | Native_candidate of Wire.Message.t
  | Duplicate_view of Gpuio.Editor_document.Handle.t

type t =
  { guard : Domain_guard.t
  ; driver : unit Bonsai.Effect.t Gpuio.View.t option Bonsai_driver.t
  ; active : bool B.Expert.Var.t
  ; clock : Bonsai.Time_source.t
  ; reconciler : unit Bonsai.Effect.t R.t
  ; mutable theme : Gpuio.Theme.t
  ; mutable pending : pending option
  ; mutable rejected_editor_placement : rejected_placement option
  ; mutable closed : bool
  ; mutable cycles : int
  }

let create
      ?document_defaults
      ?asset_owner
      ?document_owner
      ?canvas_owner
      ?chart_owner
      window
      ~start
      ~theme
      component
  =
  let active = B.Expert.Var.create true in
  let computation graph =
    let open B.Let_syntax in
    match%sub B.Expert.Var.value active with
    | true ->
      let%arr view = component graph in
      Some view
    | false -> B.return None
  in
  let clock = Bonsai.Time_source.create ~start in
  { guard = Domain_guard.create ()
  ; driver = Bonsai_driver.create ~clock ~action_history:Release_after_flush computation
  ; active
  ; clock
  ; reconciler =
      R.create
        ?document_defaults
        ?asset_owner
        ?document_owner
        ?canvas_owner
        ?chart_owner
        window
  ; theme
  ; pending = None
  ; rejected_editor_placement = None
  ; closed = false
  ; cycles = 0
  }
;;

let check t = Domain_guard.check t.guard

type capture =
  | Unchanged
  | Awaiting_native
  | Rejected_editor_placement

let capture_update t update =
  match R.message update with
  | None ->
    R.accept t.reconciler update |> Or_error.ok_exn;
    t.rejected_editor_placement <- None;
    Unchanged
  | Some (Wire.Message.Apply tx as message) ->
    if
      Option.exists t.rejected_editor_placement ~f:(function
        | Native_candidate previous -> Wire.Message.equal previous message
        | Duplicate_view _ -> false)
    then Rejected_editor_placement
    else (
      t.rejected_editor_placement <- None;
      t.pending
      <- Some
           { update
           ; revision = tx.revision
           ; lifecycles = Bonsai_driver.Expert.snapshot_lifecycles t.driver
           ; submitted = false
           };
      Awaiting_native)
  | Some _ -> assert false
;;

let capture t ~on_duplicate_editor_document =
  match
    R.prepare_with_editor_admission
      t.reconciler
      ~theme:t.theme
      (Bonsai_driver.result t.driver)
  with
  | Ok update -> Ok (capture_update t update)
  | Error (Invalid_view error) -> Error error
  | Error (Duplicate_editor_document document) ->
    let already_reported =
      match t.rejected_editor_placement with
      | Some (Duplicate_view previous) ->
        Gpuio.Editor_document.Handle.equal previous document
      | Some (Native_candidate _) | None -> false
    in
    if not already_reported
    then (
      t.rejected_editor_placement <- Some (Duplicate_view document);
      on_duplicate_editor_document document);
    Ok Rejected_editor_placement
;;

let advance_clock t ~now =
  check t;
  if not t.closed
  then
    Bonsai.Time_source.advance_clock
      t.clock
      ~to_:(Time_ns.max now (Bonsai.Time_source.now t.clock))
;;

let cycle ?(on_duplicate_editor_document = ignore) t ~now =
  check t;
  if t.closed
  then Or_error.error_string "window driver closed"
  else (
    t.cycles <- t.cycles + 1;
    advance_clock t ~now;
    match t.pending with
    | Some _ -> Ok ()
    | None ->
      (* The lifecycle snapshot must describe the submitted native candidate.
         Buffer model actions while a commit is pending; accepting it must not
         activate/deactivate a newer graph that native code has never applied. *)
      Bonsai_driver.flush t.driver;
      let open Or_error.Let_syntax in
      let%bind result = capture t ~on_duplicate_editor_document in
      (match result with
       | Awaiting_native | Rejected_editor_placement -> Ok ()
       | Unchanged ->
         Bonsai_driver.trigger_lifecycles t.driver;
         (* Lifecycle effects may inject actions even when there was no native diff.
       Flush once more now; further lifecycle turns belong to the next wakeup. *)
         if t.closed
         then Ok ()
         else (
           Bonsai_driver.flush t.driver;
           let%map (_ : capture) = capture t ~on_duplicate_editor_document in
           ())))
;;

let next_message t =
  check t;
  Option.bind t.pending ~f:(fun pending ->
    if pending.submitted then None else R.message pending.update)
;;

let submitted t =
  check t;
  match t.pending with
  | Some pending -> pending.submitted <- true
  | None -> invalid_arg "no prepared transaction"
;;

let acknowledge t ~revision =
  check t;
  match t.pending with
  | Some pending when pending.submitted && Int64.equal revision pending.revision ->
    let open Or_error.Let_syntax in
    let%map () = R.accept t.reconciler pending.update in
    t.pending <- None;
    Bonsai_driver.Lifecycle_snapshot.trigger pending.lifecycles
  | Some _ | None -> Or_error.error_string "unexpected native acceptance"
;;

let retained_editor_node t ~controller ~document =
  check t;
  R.retained_editor_node t.reconciler ~controller ~document
;;

let schedule t action =
  check t;
  if not t.closed then Bonsai_driver.schedule_event t.driver action
;;

let retry_list_rows t ~revision notices =
  check t;
  match t.pending with
  | Some pending when pending.submitted && Int64.equal revision pending.revision ->
    let open Or_error.Let_syntax in
    let%map actions = R.retain_list_rows t.reconciler notices in
    t.pending <- None;
    List.iter actions ~f:(schedule t)
  | Some _ | None -> Or_error.error_string "unexpected native list retention response"
;;

let reject_editor_placement t ~revision ~document =
  check t;
  let matches_document = function
    | Wire.Op.Set_editor_document (_, owner) ->
      Wire.Editor_document.Handle.equal owner document
    | _ -> false
  in
  match t.pending with
  | Some pending when pending.submitted && Int64.equal revision pending.revision ->
    (match R.message pending.update with
     | Some (Wire.Message.Apply transaction as message)
       when List.exists transaction.operations ~f:matches_document ->
       t.pending <- None;
       t.rejected_editor_placement <- Some (Native_candidate message);
       Ok ()
     | Some _ | None -> Or_error.error_string "unexpected document in rejected placement")
  | Some _ | None -> Or_error.error_string "unexpected native editor placement rejection"
;;

let dispatch t event =
  check t;
  if not t.closed then Option.iter (R.dispatch t.reconciler event) ~f:(schedule t)
;;

let set_theme t theme =
  check t;
  t.theme <- theme
;;

let close t =
  check t;
  if not t.closed
  then (
    t.closed <- true;
    t.pending <- None;
    t.rejected_editor_placement <- None;
    Exn.protect
      ~f:(fun () ->
        B.Expert.Var.set t.active false;
        Bonsai_driver.flush t.driver;
        Bonsai_driver.trigger_lifecycles t.driver;
        Bonsai_driver.flush t.driver)
      ~finally:(fun () ->
        R.close t.reconciler;
        Bonsai_driver.Expert.invalidate_observers t.driver))
;;

let revision t =
  check t;
  R.revision t.reconciler
;;

let cycles t =
  check t;
  t.cycles
;;
