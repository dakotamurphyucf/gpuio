open Core
module Wire = Gpuio_protocol.Editor_document_wire

module Limits = struct
  let max_source_bytes = Text_input.max_text_bytes
  let max_open_documents = 32
  let max_edits_per_batch = Wire.max_edits
  let max_highlight_spans_per_layer = Wire.max_highlight_spans
end

let validate_identity value =
  if
    String.is_empty value
    || String.length value > Wire.max_identity_bytes
    || String.contains value '\000'
    || not (Stdlib.String.is_valid_utf_8 value)
  then Or_error.error_string "identity must contain 1–256 UTF-8 bytes without NUL"
  else Ok value
;;

module Id = struct
  type t = string [@@deriving compare, equal, sexp_of]

  let of_string = validate_identity
end

module Incarnation = struct
  type t = int64 [@@deriving compare, equal, sexp_of]
end

module Handle = struct
  type t =
    { id : Id.t
    ; incarnation : Incarnation.t
    }
  [@@deriving equal, sexp_of]

  let id t = t.id
  let incarnation t = t.incarnation
end

module Mount_error = Wire.Mount_error

module Guard = struct
  type t =
    { document : Handle.t
    ; revision : Text_input.Revision.t
    ; checkpoint : int64
    }
  [@@deriving equal, sexp_of]

  let document t = t.document
  let revision t = t.revision
end

module Attachment = struct
  type t =
    { document : Handle.t
    ; placement : Wire.Attachment.t
    }
  [@@deriving equal, sexp_of]

  let document t = t.document
end

module Contents = struct
  type t = string [@@deriving equal]

  let of_string value =
    let%map.Or_error () = Text_input.validate_text ~mode:Source_code value in
    value
  ;;

  let text t = t
end

module Edit = struct
  type t = Wire.Edit.t

  let create ~byte_start ~byte_end ~replacement =
    if byte_start < 0 || byte_end < byte_start || byte_end > Limits.max_source_bytes
    then Or_error.error_string "invalid half-open source byte range"
    else
      Ok
        { Wire.Edit.start = Int64.of_int byte_start
        ; end_ = Int64.of_int byte_end
        ; replacement = Contents.text replacement
        }
  ;;
end

module Edit_batch = struct
  type t = Edit.t list

  let create edits =
    if List.length edits > Limits.max_edits_per_batch
    then Or_error.error_string "source edit count exceeds the batch limit"
    else (
      let edits =
        List.sort edits ~compare:(fun (a : Edit.t) (b : Edit.t) ->
          Int64.compare a.start b.start)
      in
      if Wire.Edit.valid_batch edits
      then Ok edits
      else
        Or_error.error_string
          "source edits must be nonempty, disjoint and within the byte limit")
  ;;
end

module Navigation = Wire.Navigation

module Highlight = struct
  module Layer = Wire.Highlight.Layer

  module Span = struct
    type t = Wire.Highlight.Span.t

    let create ~byte_start ~byte_end ~foreground =
      let module Rgba = Color_value.Rgba in
      let color =
        (Rgba.red foreground lsl 16)
        lor (Rgba.green foreground lsl 8)
        lor Rgba.blue foreground
      in
      let span =
        { Wire.Highlight.Span.start = Int64.of_int byte_start
        ; end_ = Int64.of_int byte_end
        ; foreground = Int64.of_int color
        }
      in
      if Rgba.alpha foreground <> 255
      then Or_error.error_string "source highlight foreground must be opaque"
      else if Wire.Highlight.Span.valid span
      then Ok span
      else Or_error.error_string "invalid half-open source highlight range"
    ;;
  end

  module Spans = struct
    type t = Span.t list

    let empty = []

    let create spans =
      if List.length spans > Limits.max_highlight_spans_per_layer
      then Or_error.error_string "source highlight count exceeds the layer limit"
      else (
        let spans =
          List.sort spans ~compare:(fun (a : Span.t) (b : Span.t) ->
            Int64.compare a.start b.start)
        in
        if Wire.Highlight.valid spans
        then Ok spans
        else Or_error.error_string "source highlight ranges must be disjoint")
    ;;
  end
end

module Backing = struct
  module Version = struct
    type t = string [@@deriving equal, sexp_of]

    let of_string = validate_identity
    let to_string t = t
  end

  type t =
    | Unbacked
    | Version of Version.t
  [@@deriving equal, sexp_of]
end

module Status = Wire.Status

module Snapshot = struct
  type t =
    { guard : Guard.t
    ; contents : Contents.t
    ; selection : Text_input.Selection.t
    ; composition : Text_input.Selection.t option
    ; status : Status.t
    ; backing : Backing.t
    ; attachment : Attachment.t option
    }
  [@@deriving equal]

  let guard t = t.guard
  let contents t = t.contents
  let selection t = t.selection
  let composition t = t.composition
  let backing t = t.backing
  let status t = t.status
  let attachment t = t.attachment
end

module Save = struct
  type t =
    { guard : Guard.t
    ; sequence : int64
    ; contents : Contents.t
    ; backing : Backing.t
    }
  [@@deriving equal]

  let guard t = t.guard
  let contents t = t.contents
  let backing t = t.backing

  module Outcome = struct
    type t =
      | Persisted of Backing.Version.t
      | Conflict
      | Failed
    [@@deriving equal, sexp_of]
  end

  module Acknowledgement = Wire.Save.Acknowledgement
end

module Reload_policy = Wire.Reload_policy
module Close_policy = Wire.Close_policy
module Error = Wire.Error

module Expert = struct
  let mount_error_of_wire reason = reason

  module Wire = Wire

  let id_to_wire (id : Id.t) = id

  let handle_of_wire ({ id; incarnation } : Wire.Handle.t) =
    if Int64.(incarnation <= 0L)
    then Or_error.error_string "document incarnation must be positive"
    else (
      let%map.Or_error id = Id.of_string id in
      { Handle.id; incarnation })
  ;;

  let handle_to_wire ({ id; incarnation } : Handle.t) = { Wire.Handle.id; incarnation }

  let guard_of_wire ({ document; revision; checkpoint } : Wire.Guard.t) =
    if Int64.(checkpoint < 0L)
    then Or_error.error_string "document checkpoint must be nonnegative"
    else
      let open Or_error.Let_syntax in
      let%map document = handle_of_wire document
      and revision = Text_input.Revision.of_int64 revision in
      { Guard.document; revision; checkpoint }
  ;;

  let guard_to_wire ({ document; revision; checkpoint } : Guard.t) =
    { Wire.Guard.document = handle_to_wire document
    ; revision = Text_input.Revision.to_int64 revision
    ; checkpoint
    }
  ;;

  let target_of_snapshot snapshot =
    let%map.Option attachment = Snapshot.attachment snapshot in
    { Wire.Target.document = handle_to_wire attachment.document
    ; attachment = attachment.placement
    ; revision = Text_input.Revision.to_int64 (Guard.revision (Snapshot.guard snapshot))
    }
  ;;

  let edit_to_wire (edit : Edit.t) = edit
  let edits_to_wire (edits : Edit_batch.t) = edits

  let selection_to_wire selection =
    { Gpuio_protocol.Editor_wire.Selection.anchor =
        Int64.of_int (Text_input.Selection.anchor selection)
    ; head = Int64.of_int (Text_input.Selection.head selection)
    }
  ;;

  let navigation_to_wire t = t
  let highlight_layer_to_wire t = t
  let highlight_spans_to_wire (spans : Highlight.Spans.t) = spans

  let backing_of_wire : Wire.Backing.t -> Backing.t Or_error.t = function
    | Unbacked -> Ok Unbacked
    | Version value ->
      let%map.Or_error value = Backing.Version.of_string value in
      Backing.Version value
  ;;

  let backing_to_wire : Backing.t -> Wire.Backing.t = function
    | Unbacked -> Unbacked
    | Version value -> Version (Backing.Version.to_string value)
  ;;

  let selection_of_wire ({ anchor; head } : Gpuio_protocol.Editor_wire.Selection.t) ~text =
    let open Or_error.Let_syntax in
    let%bind selection =
      match Int64.to_int anchor, Int64.to_int head with
      | Some anchor, Some head -> Text_input.Selection.create ~anchor ~head
      | _ -> Or_error.error_string "source selection exceeds the supported range"
    in
    let%map () = Text_input.Selection.validate selection ~text in
    selection
  ;;

  let snapshot_of_wire
        ({ guard; text; selection; composition; status; backing; attachment } :
          Wire.Snapshot.t)
    =
    let open Or_error.Let_syntax in
    let%bind guard = guard_of_wire guard
    and contents = Contents.of_string text
    and backing = backing_of_wire backing in
    let%bind selection = selection_of_wire selection ~text
    and composition =
      match composition with
      | None -> Ok None
      | Some range -> Or_error.map (selection_of_wire range ~text) ~f:Option.some
    in
    let attached = Option.is_some attachment in
    let%map () =
      match status, composition, backing with
      | Composing, Some _, _ when attached -> Ok ()
      | Dirty, None, _ | Clean, None, Version _ -> Ok ()
      | _ -> Or_error.error_string "inconsistent document snapshot status"
    in
    let attachment =
      Option.map attachment ~f:(fun placement ->
        { Attachment.document = Guard.document guard; placement })
    in
    { Snapshot.guard; contents; selection; composition; status; backing; attachment }
  ;;

  let save_of_wire ({ guard; sequence; text; backing } : Wire.Save.t) =
    if Int64.(sequence <= 0L)
    then Or_error.error_string "document save sequence must be positive"
    else
      let open Or_error.Let_syntax in
      let%map guard = guard_of_wire guard
      and contents = Contents.of_string text
      and backing = backing_of_wire backing in
      { Save.guard; sequence; contents; backing }
  ;;

  let save_sequence (save : Save.t) = save.sequence

  let outcome_to_wire : Save.Outcome.t -> Wire.Save.Outcome.t = function
    | Persisted backing -> Persisted (Backing.Version.to_string backing)
    | Conflict -> Conflict
    | Failed -> Failed
  ;;

  let acknowledgement_of_wire t = t
  let reload_policy_to_wire t = t
  let close_policy_to_wire t = t
  let error_of_wire t = t
  let attachment_to_wire (t : Attachment.t) = t.placement
end
