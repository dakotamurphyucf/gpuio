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

let open_document ?initial_lexical app ~id ~contents ~backing =
  let native_id = Value.Expert.id_to_wire id in
  let text = Value.Contents.text contents in
  let backing = Value.Expert.backing_to_wire backing in
  let request_value : Wire.Request.t =
    match initial_lexical with
    | None -> Open (native_id, text, backing)
    | Some spans ->
      Open_with_lexical
        (native_id, text, backing, Value.Expert.highlight_spans_to_wire spans)
  in
  request app request_value ~decode:(function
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

module Assistance = struct
  module Value = Gpuio.Editor_assistance
  module Expert = Value.Expert

  module Request = struct
    type t =
      { owner : document
      ; id : Value.Request_id.t
      ; view_generation : Value.View_generation.t
      ; caller_generation : Value.Caller_generation.t option
      ; context : Value.Context.t
      ; trigger : Value.Trigger.t
      }

    let document t = handle t.owner
    let id t = t.id
    let view_generation t = t.view_generation
    let caller_generation t = t.caller_generation
    let context t = t.context
    let trigger t = t.trigger

    let of_wire
          owner
          ({ request_id; view_generation; caller_generation; context; trigger } :
            Expert.Wire.Observation.t)
      =
      let open Or_error.Let_syntax in
      let%map id = Expert.request_id_of_wire request_id
      and view_generation = Expert.view_generation_of_wire view_generation
      and caller_generation =
        match caller_generation with
        | None -> Ok None
        | Some generation ->
          Or_error.map (Expert.caller_of_wire generation) ~f:Option.some
      and context = Expert.context_of_wire context in
      { owner
      ; id
      ; view_generation
      ; caller_generation
      ; context
      ; trigger = Expert.trigger_of_wire trigger
      }
    ;;
  end

  module Mode = struct
    type t =
      | Disabled
      | Enabled of Value.Caller_generation.t option
  end

  let command t action =
    request
      t.app
      (Assistance (Gpuio.Editor_document.Expert.handle_to_wire t.handle, action))
      ~decode:(function
        | Assistance Ack -> Ok ()
        | _ -> Error Native_failure)
  ;;

  let configure document (mode : Mode.t) =
    let mode : Expert.Wire.Mode.t =
      match mode with
      | Disabled -> Disabled
      | Enabled caller -> Enabled (Option.map caller ~f:Expert.caller_to_wire)
    in
    command document (Configure mode)
  ;;

  let trigger document = command document Trigger
  let trigger_at_pointer document = command document Trigger_at_pointer

  let await document =
    let wire_handle = Gpuio.Editor_document.Expert.handle_to_wire document.handle in
    match App.Expert.await_editor_assistance document.app wire_handle with
    | Failed error -> Error (Gpuio.Editor_document.Expert.error_of_wire error)
    | Assistance (Observed observation) ->
      Result.map_error (Request.of_wire document observation) ~f:(fun _ ->
        Error.Native_failure)
    | _ -> Error Native_failure
  ;;

  let with_request document (request : Request.t) ~f =
    if same_document document request.owner
    then
      f
        (Expert.view_generation_to_wire request.view_generation)
        (Expert.request_id_to_wire request.id)
    else Effect.return (Error Error.Stale_document)
  ;;

  let cancel document request =
    with_request document request ~f:(fun generation id ->
      command document (Cancel (generation, id)))
  ;;

  let resolve document request reply =
    with_request document request ~f:(fun generation id ->
      command document (Resolve (generation, id, Expert.reply_to_wire reply)))
  ;;
end

module Anchor = struct
  module Value = Gpuio.Editor_anchor
  module Anchor_wire = Wire.Anchor

  module Scope = struct
    type t =
      { owner : document
      ; proof : Anchor_wire.Scope.t
      }

    let of_snapshot (snapshot : Snapshot.t) =
      Option.map
        (Gpuio.Editor_document.Expert.target_of_snapshot snapshot.value)
        ~f:(fun target ->
          { owner = snapshot.owner
          ; proof = Placement (target.attachment, target.revision)
          })
    ;;

    let of_assistance (request : Assistance.Request.t) =
      let generation =
        Gpuio.Editor_assistance.Expert.view_generation_to_wire request.view_generation
      in
      let revision = Gpuio.Editor_assistance.Context.revision request.context in
      { owner = request.owner
      ; proof = Assistance (generation, Input.Revision.to_int64 revision)
      }
    ;;
  end

  module Observation = struct
    type t =
      { owner : document
      ; query : Anchor_wire.Query.t
      ; raw : Anchor_wire.Observation.t
      ; value : Value.t
      }

    let value t = t.value
  end

  let decode document query = function
    | Wire.Response.Anchor (Observed raw) ->
      (match Value.Expert.of_wire ~query raw with
       | Ok value -> Ok { Observation.owner = document; query; raw; value }
       | Error _ -> Error Error.Native_failure)
    | Failed error -> Error (Gpuio.Editor_document.Expert.error_of_wire error)
    | _ -> Error Native_failure
  ;;

  let read_target document ~(scope : Scope.t) target =
    if not (same_document document scope.owner)
    then Effect.return (Error Error.Stale_document)
    else (
      let query : Anchor_wire.Query.t = { scope = scope.proof; target } in
      request
        document.app
        (Anchor (Gpuio.Editor_document.Expert.handle_to_wire document.handle, Read query))
        ~decode:(decode document query))
  ;;

  let read document ~scope target =
    read_target document ~scope (Value.Expert.target_to_wire target)
  ;;

  let await_change document ~(after : Observation.t) =
    if not (same_document document after.owner)
    then Error Error.Stale_document
    else
      App.Expert.await_editor_anchor
        document.app
        (Gpuio.Editor_document.Expert.handle_to_wire document.handle)
        ~query:after.query
        ~after:after.raw
      |> decode document after.query
  ;;
end

module Diagnostics = struct
  module Value = Gpuio.Editor_diagnostic

  module Detail = struct
    type t =
      { scope : Anchor.Scope.t
      ; target : Wire.Anchor.Target.t
      ; entry : Value.Entry.t
      }

    let entry t = t.entry
    let read_anchor t = Anchor.read_target t.scope.owner ~scope:t.scope t.target
  end

  let replace document ~if_current batch =
    Assistance.with_request document if_current ~f:(fun generation request_id ->
      let entries = Value.Expert.batch_to_wire batch in
      let open Effect.Let_syntax in
      let%map result =
        Assistance.command
          document
          (Publish_diagnostics (generation, request_id, entries))
      in
      Result.map result ~f:(fun () ->
        let scope = Anchor.Scope.of_assistance if_current in
        List.map2_exn (Value.Batch.entries batch) entries ~f:(fun entry wire ->
          entry, wire)
        |> List.mapi ~f:(fun index (entry, wire) ->
          { Detail.scope; target = Diagnostic (request_id, index, wire.range); entry })))
  ;;
end

module Completion = struct
  module Value = Gpuio.Editor_completion

  module Offer = struct
    type t =
      { owner : document
      ; generation : int64
      ; id : int64
      }

    let dismiss t = Assistance.command t.owner (Dismiss_completion (t.generation, t.id))
  end

  module Placement = struct
    type t =
      | Caret
      | Caret_or_editor_strip
  end

  module Appearance = struct
    type t =
      { style : Wire.Assistance.Completion_appearance.t
      ; heading_icon : Gpuio.Asset.Handle.t option
      }

    let create
          ~choice
          ~label
          ~inset
          ~max_height
          ?(heading_style = Gpuio.Style.empty)
          ?(detail_style = Gpuio.Style.empty)
          ?heading_icon
          ~theme
          ()
      =
      let module Style = Gpuio.Style.Expert in
      let open Or_error.Let_syntax in
      let text_style style =
        let%bind () =
          Style.validate_scope
            style
            ~states:[ Base ]
            ~properties:[ Foreground; Font_size; Font_family; Font_weight ]
        in
        Style.to_wire style ~theme
      in
      let%bind heading_style = text_style heading_style in
      let%bind detail_style = text_style detail_style in
      let%bind choice = Gpuio.Choice.Expert.appearance_to_wire choice ~theme in
      let style : Wire.Assistance.Completion_appearance.t =
        { choice
        ; label
        ; inset
        ; max_height
        ; heading_style
        ; detail_style
        ; heading_icon = None
        }
      in
      if not (Wire.Assistance.Completion_appearance.valid style)
      then Or_error.error_string "invalid editor completion appearance"
      else if
        Option.exists heading_icon ~f:(fun icon ->
          not (Gpuio.Asset.Format.equal (Gpuio.Asset.Handle.format icon) Svg))
      then Or_error.error_string "editor completion decorations require an SVG asset"
      else Ok { style; heading_icon }
    ;;

    let to_wire t ~app =
      let heading_icon =
        Option.filter t.heading_icon ~f:(App.Expert.owns_asset app)
        |> Option.map ~f:Gpuio.Asset.Expert.native_id
      in
      { t.style with heading_icon }
    ;;
  end

  let present_with_placement document ~(placement : Placement.t) ~if_current batch =
    Assistance.with_request document if_current ~f:(fun generation id ->
      let open Effect.Let_syntax in
      let described = Value.Expert.to_described_wire batch in
      let request : Wire.Assistance.Request.t =
        match placement, described with
        | Caret, Some candidates ->
          Present_described_completion (generation, id, candidates)
        | Caret, None -> Present_completion (generation, id, Value.Expert.to_wire batch)
        | Caret_or_editor_strip, described ->
          let candidates =
            Option.value_or_thunk described ~default:(fun () ->
              List.map (Value.Expert.to_wire batch) ~f:(fun candidate ->
                ({ candidate; detail = None } : Value.Expert.Wire.Described.t)))
          in
          Present_completion_with_editor_strip (generation, id, candidates)
      in
      let%map result = Assistance.command document request in
      Result.map result ~f:(fun () -> { Offer.owner = document; generation; id }))
  ;;

  let present_with_appearance
        document
        ~(placement : Placement.t)
        ~appearance
        ~if_current
        batch
    =
    Assistance.with_request document if_current ~f:(fun generation id ->
      let open Effect.Let_syntax in
      let placement : Wire.Assistance.Completion_appearance.Placement.t =
        match placement with
        | Caret -> Caret
        | Caret_or_editor_strip -> Caret_or_editor_strip
      in
      let candidates =
        Option.value_or_thunk (Value.Expert.to_described_wire batch) ~default:(fun () ->
          List.map (Value.Expert.to_wire batch) ~f:(fun candidate ->
            ({ candidate; detail = None } : Value.Expert.Wire.Described.t)))
      in
      let appearance = Appearance.to_wire appearance ~app:document.app in
      let%map result =
        Assistance.command
          document
          (Present_styled_completion (generation, id, placement, appearance, candidates))
      in
      Result.map result ~f:(fun () -> { Offer.owner = document; generation; id }))
  ;;

  let present document ~if_current batch =
    present_with_placement document ~placement:Caret ~if_current batch
  ;;
end

module Information = struct
  module Value = Gpuio.Editor_information

  module Offer = struct
    type t =
      { owner : document
      ; generation : int64
      ; id : int64
      }

    let dismiss t = Assistance.command t.owner (Dismiss_information (t.generation, t.id))
  end

  let present document ~if_current ~anchor information =
    let range =
      match anchor with
      | Gpuio.Editor_anchor.Target.Caret -> None
      | Range range ->
        Some
          { Wire.Assistance.Range.start =
              Int64.of_int (Gpuio.Editor_assistance.Range.byte_start range)
          ; end_ = Int64.of_int (Gpuio.Editor_assistance.Range.byte_end range)
          }
    in
    Assistance.with_request document if_current ~f:(fun generation id ->
      let open Effect.Let_syntax in
      let%map result =
        Assistance.command
          document
          (Present_information (generation, id, range, Value.Expert.to_wire information))
      in
      Result.map result ~f:(fun () -> { Offer.owner = document; generation; id }))
  ;;
end

let placement t ~(if_current : Snapshot.t) =
  if not (same_document t if_current.owner)
  then Error Error.Stale_document
  else (
    match Value.Expert.target_of_snapshot if_current.value with
    | None -> Error Error.Stale_view
    | Some target -> Ok target)
;;

let request_placement t ~if_current ~message ~decode =
  match placement t ~if_current with
  | Error error -> Effect.return (Error error)
  | Ok target -> request t.app (message target) ~decode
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

let navigate_at t target navigation ~selection =
  request
    t.app
    (Navigate
       ( target
       , Value.Expert.navigation_to_wire navigation
       , Value.Expert.selection_to_wire selection ))
    ~decode:(decode_snapshot t)
;;

let navigate t ~if_current navigation ~selection =
  match placement t ~if_current with
  | Error error -> Effect.return (Error error)
  | Ok target -> navigate_at t target navigation ~selection
;;

module Navigation_intent = struct
  module Navigation = Gpuio.Editor_navigation

  type t =
    { app : App.t
    ; choice : Navigation.Choice.t
    }

  let choice t = t.choice

  let receipt =
    Gpuio.Editor_assistance.Reply.create ~text:"" ~ranges:[] |> Or_error.ok_exn
  ;;

  let admit document ~if_current choice =
    if not (same_document document if_current.Assistance.Request.owner)
    then Effect.return (Error Error.Stale_document)
    else if
      not
        (Gpuio.Editor_assistance.Context.focused (Assistance.Request.context if_current))
    then Effect.return (Error Error.View_hidden)
    else
      let open Effect.Let_syntax in
      let%map settled = Assistance.resolve document if_current receipt in
      Result.map settled ~f:(fun () -> { app = document.app; choice })
  ;;

  type intent = t

  module Destination = struct
    type t =
      { document : document
      ; target : Wire.Target.t
      ; range : Gpuio.Editor_assistance.Range.t
      }

    type resolution =
      | Missing
      | Resolved of
          { source : Navigation.Source_id.t
          ; document : document
          ; if_current : Snapshot.t
          }

    type unavailable =
      | Missing_target
      | Wrong_source
      | Stale_document
      | Stale_view
    [@@deriving equal, sexp_of]

    let bind (intent : intent) = function
      | Missing -> Error Missing_target
      | Resolved { source; document; if_current } ->
        let location = Navigation.Choice.location intent.choice in
        if not (Navigation.Source_id.equal source (Navigation.Location.source location))
        then Error Wrong_source
        else if
          not
            (phys_equal intent.app document.app && same_document document if_current.owner)
        then Error Stale_document
        else (
          match Value.Expert.target_of_snapshot if_current.value with
          | None -> Error Stale_view
          | Some target ->
            Ok { document; target; range = Navigation.Location.range location })
    ;;

    let navigate t navigation =
      let module Range = Gpuio.Editor_assistance.Range in
      let selection =
        Input.Selection.create
          ~anchor:(Range.byte_start t.range)
          ~head:(Range.byte_end t.range)
        |> Or_error.ok_exn
      in
      navigate_at t.document t.target navigation ~selection
    ;;
  end
end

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
