open Core
module Value = Gpuio.Editor_document
module Wire = Value.Expert.Wire
module Input = Gpuio.Text_input
module Bonsai = Bonsai.Cont
module Effect = Bonsai.Effect
module Error = Value.Error

type t =
  { app : App.t
  ; handle : Value.Handle.t
  }

type document = t

let handle t = t.handle

let same_document t expected =
  phys_equal t.app expected.app && Value.Handle.equal t.handle expected.handle
;;

let request app message ~decode =
  Effect.map (App.Expert.editor_document app message) ~f:(function
    | Wire.Response.Failed error -> Error (Value.Expert.error_of_wire error)
    | response -> decode response)
;;

let open_document app ~id ~contents ~backing =
  request
    app
    (Open
       ( Value.Expert.id_to_wire id
       , Value.Contents.text contents
       , Value.Expert.backing_to_wire backing ))
    ~decode:(function
      | Opened handle ->
        (match Value.Expert.handle_of_wire handle with
         | Ok handle when Value.Id.equal (Value.Handle.id handle) id -> Ok { app; handle }
         | Ok _ | Error _ -> Error Error.Native_failure)
      | _ -> Error Native_failure)
;;

module Guard = struct
  type t =
    { owner : document
    ; value : Value.Guard.t
    }
end

module Snapshot = struct
  type t =
    { owner : document
    ; value : Value.Snapshot.t
    }

  let value t = t.value
  let guard t = { Guard.owner = t.owner; value = Value.Snapshot.guard t.value }
end

let snapshot_of_wire t wire =
  match Value.Expert.snapshot_of_wire wire with
  | Ok value
    when Value.Handle.equal t.handle (Value.Guard.document (Value.Snapshot.guard value))
    -> Ok { Snapshot.owner = t; value }
  | Error _ | Ok _ -> Error Error.Native_failure
;;

let decode_snapshot t = function
  | Wire.Response.Snapshot wire -> snapshot_of_wire t wire
  | _ -> Error Error.Native_failure
;;

let read t =
  request t.app (Read (Value.Expert.handle_to_wire t.handle)) ~decode:(decode_snapshot t)
;;

module Changes = struct
  module Cursor = struct
    type t =
      { owner : document
      ; revision : Input.Revision.t
      }

    let revision t = t.revision
  end

  type t =
    | Advanced of Cursor.t
    | Resnapshot_required

  let resnapshot = read

  let cursor (snapshot : Snapshot.t) =
    { Cursor.owner = snapshot.owner
    ; revision = Value.Snapshot.guard snapshot.value |> Value.Guard.revision
    }
  ;;

  let await document ~(after : Cursor.t) =
    if not (same_document document after.owner)
    then Error Error.Stale_document
    else (
      let known_revision = Input.Revision.to_int64 after.revision in
      match
        App.Expert.await_editor_document_change
          document.app
          (Value.Expert.handle_to_wire document.handle)
          ~after:known_revision
      with
      | Failed error -> Error (Value.Expert.error_of_wire error)
      | Resnapshot_required -> Ok Resnapshot_required
      | Revision_advanced revision when Int64.(revision > known_revision) ->
        (match Input.Revision.of_int64 revision with
         | Ok revision -> Ok (Advanced { Cursor.owner = document; revision })
         | Error _ -> Error Native_failure)
      | _ -> Error Native_failure)
  ;;
end

let request_placement t ~(if_current : Snapshot.t) ~message ~decode =
  if not (same_document t if_current.owner)
  then Effect.return (Error Error.Stale_document)
  else (
    match Value.Expert.target_of_snapshot if_current.value with
    | None -> Effect.return (Error Error.Stale_view)
    | Some target -> request t.app (message target) ~decode)
;;

let apply_edits t ~if_current ~edits ~selection =
  request_placement
    t
    ~if_current
    ~message:(fun target ->
      Edit
        ( target
        , Value.Expert.edits_to_wire edits
        , Value.Expert.selection_to_wire selection ))
    ~decode:(decode_snapshot t)
;;

let navigate t ~if_current navigation ~selection =
  request_placement
    t
    ~if_current
    ~message:(fun target ->
      Navigate
        ( target
        , Value.Expert.navigation_to_wire navigation
        , Value.Expert.selection_to_wire selection ))
    ~decode:(decode_snapshot t)
;;

let set_highlights t ~if_current ~layer ~spans =
  request_placement
    t
    ~if_current
    ~message:(fun target ->
      Set_highlights
        ( target
        , Value.Expert.highlight_layer_to_wire layer
        , Value.Expert.highlight_spans_to_wire spans ))
    ~decode:(function
      | Highlights_set -> Ok ()
      | _ -> Error Error.Native_failure)
;;

module Save = struct
  type t =
    { owner : document
    ; value : Value.Save.t
    }

  let contents t = Value.Save.contents t.value
  let backing t = Value.Save.backing t.value
  let guard t = { Guard.owner = t.owner; value = Value.Save.guard t.value }
end

let prepare_save t =
  request
    t.app
    (Prepare_save (Value.Expert.handle_to_wire t.handle))
    ~decode:(function
      | Save_prepared wire ->
        (match Value.Expert.save_of_wire wire with
         | Ok value
           when Value.Handle.equal
                  t.handle
                  (Value.Guard.document (Value.Save.guard value)) ->
           Ok { Save.owner = t; value }
         | Ok _ | Error _ -> Error Error.Native_failure)
      | _ -> Error Native_failure)
;;

let acknowledge_save t (save : Save.t) outcome =
  if not (same_document t save.owner)
  then Effect.return (Error Error.Stale_save)
  else
    request
      t.app
      (Acknowledge_save
         ( Value.Expert.handle_to_wire t.handle
         , Value.Expert.save_sequence save.value
         , Value.Expert.outcome_to_wire outcome ))
      ~decode:(function
        | Save_acknowledged acknowledgement ->
          Ok (Value.Expert.acknowledgement_of_wire acknowledgement)
        | _ -> Error Error.Native_failure)
;;

let reload t ~(if_unchanged : Guard.t) ~policy ~contents ~backing =
  if not (same_document t if_unchanged.owner)
  then Effect.return (Error Error.Stale_guard)
  else
    request
      t.app
      (Reload
         ( Value.Expert.guard_to_wire if_unchanged.value
         , Value.Expert.reload_policy_to_wire policy
         , Value.Contents.text contents
         , Value.Backing.Version.to_string backing ))
      ~decode:(decode_snapshot t)
;;

module Close_result = struct
  type t =
    | Closed
    | Recovered of Value.Snapshot.t
end

let close t ~(if_unchanged : Guard.t) ~policy =
  if not (same_document t if_unchanged.owner)
  then Effect.return (Error Error.Stale_guard)
  else
    request
      t.app
      (Close
         ( Value.Expert.guard_to_wire if_unchanged.value
         , Value.Expert.close_policy_to_wire policy ))
      ~decode:(function
        | Closed -> Ok Close_result.Closed
        | Recovered wire ->
          Result.map (snapshot_of_wire t wire) ~f:(fun snapshot ->
            Close_result.Recovered (Snapshot.value snapshot))
        | _ -> Error Error.Native_failure)
;;

module View = struct
  type t =
    { window : App.Window.t
    ; document : document
    ; controller : Gpuio.Key.t
    ; config : Input.Config.t
    }

  let create window ~document ~config graph =
    let controller = Bonsai.path_id graph in
    let open Bonsai.Let_syntax in
    let%arr controller = controller
    and config = config
    and document = document in
    if not (App.Expert.owns_window document.app window)
    then Or_error.error_string "source document belongs to another application"
    else if Input.Mode.equal (Input.Config.mode config) Source_code
    then (
      let%map.Or_error controller = Gpuio.Key.of_string controller in
      { window; document; controller; config })
    else Or_error.error_string "retained documents require source editor configuration"
  ;;

  let view ?style t =
    Gpuio.View.Expert.retained_source_editor
      ?style
      ~controller:t.controller
      ~config:t.config
      ~document:t.document.handle
      ()
    |> Or_error.ok_exn
  ;;

  let attachment t (snapshot : Snapshot.t) =
    if same_document t.document snapshot.owner
    then Value.Snapshot.attachment snapshot.value
    else None
  ;;

  module Action = struct
    type t =
      | Focus
      | Select of Input.Selection.t
      | Undo
      | Redo

    let to_input : t -> Input.Command.t = function
      | Focus -> Focus
      | Select selection -> Select selection
      | Undo -> Undo
      | Redo -> Redo
    ;;
  end

  let command t ~if_attached action =
    match attachment t if_attached with
    | Some attachment ->
      App.Window.Expert.retained_editor_command
        t.window
        ~controller:t.controller
        attachment
        (Action.to_input action)
    | None -> Effect.return (Error Input.Command_error.Stale_editor)
  ;;

  let search t ~if_attached command =
    match attachment t if_attached with
    | Some attachment ->
      App.Window.Expert.retained_editor_search
        t.window
        ~controller:t.controller
        attachment
        command
    | None -> Effect.return (Error Input.Command_error.Stale_editor)
  ;;
end
