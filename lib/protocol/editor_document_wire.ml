open Core

let max_identity_bytes = 256
let max_source_bytes = 262_144
let max_edits = 128
let max_highlight_spans = 4096
let valid_offset offset = Int64.(offset >= 0L && offset <= of_int max_source_bytes)

let valid_selection ({ anchor; head } : Editor_wire.Selection.t) =
  valid_offset anchor && valid_offset head
;;

module Handle = struct
  type t =
    { id : string
    ; incarnation : int64
    }
  [@@deriving bin_io, equal, sexp_of]

  let valid t =
    Int64.(t.incarnation > 0L)
    && String.length t.id > 0
    && String.length t.id <= max_identity_bytes
    && Stdlib.String.is_valid_utf_8 t.id
    && not (String.contains t.id '\000')
  ;;
end

module Mount_error = struct
  type t =
    | Already_mounted
    | Stale_document
  [@@deriving bin_io, equal, sexp_of]
end

module Attachment = struct
  type t =
    { window : Window_id.t
    ; node : Node_id.t
    }
  [@@deriving bin_io, equal, sexp_of]
end

module Target = struct
  type t =
    { document : Handle.t
    ; attachment : Attachment.t
    ; revision : int64
    }
  [@@deriving bin_io, equal]

  let valid t = Handle.valid t.document && Int64.(t.revision >= 0L)
end

module Edit = struct
  type t =
    { start : int64
    ; end_ : int64
    ; replacement : string
    }
  [@@deriving bin_io, equal]

  let valid_batch edits =
    let rec loop previous_start previous_end remaining count = function
      | [] -> count > 0
      | edit :: rest ->
        count < max_edits
        && Int64.(
             edit.start >= previous_end
             && edit.start > previous_start
             && edit.end_ >= edit.start
             && valid_offset edit.end_)
        && String.length edit.replacement <= remaining
        && Stdlib.String.is_valid_utf_8 edit.replacement
        && (not (String.contains edit.replacement '\000'))
        && loop
             edit.start
             edit.end_
             (remaining - String.length edit.replacement)
             (count + 1)
             rest
    in
    loop (-1L) 0L max_source_bytes 0 edits
  ;;
end

module Navigation = struct
  type t =
    | Select
    | Reveal
  [@@deriving bin_io, equal, sexp_of]
end

module Highlight = struct
  module Layer = struct
    type t =
      | Lexical
      | Semantic
    [@@deriving bin_io, equal, sexp_of]
  end

  module Span = struct
    type t =
      { start : int64
      ; end_ : int64
      ; foreground : int64
      }
    [@@deriving bin_io, equal]

    let valid t =
      valid_offset t.start
      && valid_offset t.end_
      && Int64.(t.start < t.end_ && t.foreground >= 0L && t.foreground <= 0xff_ffffL)
    ;;
  end

  let valid spans =
    let rec loop previous_end count = function
      | [] -> true
      | (span : Span.t) :: rest ->
        count < max_highlight_spans
        && Span.valid span
        && Int64.(previous_end <= span.start)
        && loop span.end_ (count + 1) rest
    in
    loop 0L 0 spans
  ;;
end

module Guard = struct
  type t =
    { document : Handle.t
    ; revision : int64
    ; checkpoint : int64
    }
  [@@deriving bin_io, equal, sexp_of]
end

module Backing = struct
  type t =
    | Unbacked
    | Version of string
  [@@deriving bin_io, equal, sexp_of]
end

module Status = struct
  type t =
    | Clean
    | Dirty
    | Composing
  [@@deriving bin_io, equal, sexp_of]
end

module Snapshot = struct
  type t =
    { guard : Guard.t
    ; text : string
    ; selection : Editor_wire.Selection.t
    ; composition : Editor_wire.Selection.t option
    ; status : Status.t
    ; backing : Backing.t
    ; attachment : Attachment.t option
    }
  [@@deriving bin_io, equal]
end

module Save = struct
  type t =
    { guard : Guard.t
    ; sequence : int64
    ; text : string
    ; backing : Backing.t
    }
  [@@deriving bin_io, equal]

  module Outcome = struct
    type t =
      | Persisted of string
      | Conflict
      | Failed
    [@@deriving bin_io, equal, sexp_of]
  end

  module Acknowledgement = struct
    type t =
      | Saved_current
      | Saved_earlier
      | Conflict_recorded
      | Failure_recorded
    [@@deriving bin_io, equal, sexp_of]
  end
end

module Reload_policy = struct
  type t =
    | If_clean
    | Discard_local
  [@@deriving bin_io, equal, sexp_of]
end

module Close_policy = struct
  type t =
    | Require_clean
    | Discard
    | Recover
  [@@deriving bin_io, equal, sexp_of]
end

module Error = struct
  type t =
    | Closed
    | Stale_document
    | Stale_guard
    | Stale_view
    | Already_open
    | Invalid_text
    | Limit_exceeded
    | Busy
    | Revision_exhausted
    | Save_in_progress
    | Stale_save
    | Composing
    | Mounted
    | Dirty
    | Native_failure
    | Stale_revision
    | Invalid_range
    | Invalid_selection
    | Not_editable
    | View_hidden
    | Stale_request
    | Assistance_disabled
  [@@deriving bin_io, equal, sexp_of]
end

module Assistance = struct
  let max_reply_bytes = 65_536
  let max_reply_ranges = 128

  module Trigger = struct
    type t =
      | Initial
      | Source_changed
      | Selection_changed
      | Eligibility_changed
      | Explicit
      | At_pointer of int
      | Pointer_left
    [@@deriving bin_io, equal, sexp_of]
  end

  module Context = struct
    type t =
      { revision : int64
      ; selection : Editor_wire.Selection.t
      ; composition : Editor_wire.Selection.t option
      ; focused : bool
      ; available : bool
      }
    [@@deriving bin_io, equal]

    let valid t =
      Int64.(t.revision >= 0L)
      && valid_selection t.selection
      && Option.for_all t.composition ~f:(fun ({ anchor; head } as range) ->
        valid_selection range && Int64.(anchor <= head))
    ;;
  end

  module Observation = struct
    type t =
      { request_id : int64
      ; view_generation : int64
      ; caller_generation : int64 option
      ; context : Context.t
      ; trigger : Trigger.t
      }
    [@@deriving bin_io, equal]

    let valid_caller = Option.for_all ~f:(fun generation -> Int64.(generation >= 0L))

    let valid t =
      Int64.(t.request_id > 0L && t.view_generation > 0L)
      && valid_caller t.caller_generation
      && Context.valid t.context
      &&
      match t.trigger with
      | At_pointer offset -> valid_offset (Int64.of_int offset)
      | Initial
      | Source_changed
      | Selection_changed
      | Eligibility_changed
      | Explicit
      | Pointer_left -> true
    ;;
  end

  module Range = struct
    type t =
      { start : int64
      ; end_ : int64
      }
    [@@deriving bin_io, equal, sexp_of]

    let valid t = valid_offset t.start && valid_offset t.end_ && Int64.(t.start <= t.end_)
  end

  module Reply = struct
    type t =
      { text : string
      ; ranges : Range.t list
      }
    [@@deriving bin_io, equal]

    let valid_text text =
      String.length text <= max_reply_bytes
      && Stdlib.String.is_valid_utf_8 text
      && not (String.contains text '\000')
    ;;

    let valid t =
      let rec valid_ranges count = function
        | [] -> true
        | range :: rest ->
          count < max_reply_ranges && Range.valid range && valid_ranges (count + 1) rest
      in
      valid_text t.text && valid_ranges 0 t.ranges
    ;;
  end

  module Diagnostic = struct
    module Severity = struct
      type t =
        | Hint
        | Info
        | Warning
        | Error
      [@@deriving bin_io, equal, sexp_of]
    end

    type t =
      { severity : Severity.t
      ; range : Range.t
      ; message : string
      }
    [@@deriving bin_io, equal]

    let max_entries = 256
    let max_message_bytes = 1_024
    let max_batch_bytes = 32_768

    let valid_entry t =
      let bytes = String.length t.message in
      Range.valid t.range
      && bytes > 0
      && bytes <= max_message_bytes
      && (not (String.contains t.message '\000'))
      && Stdlib.String.is_valid_utf_8 t.message
    ;;

    let valid_batch entries =
      List.length entries <= max_entries
      && List.for_all entries ~f:valid_entry
      && List.sum (module Int) entries ~f:(fun entry -> String.length entry.message)
         <= max_batch_bytes
    ;;
  end

  module Completion = struct
    type t =
      { label : string
      ; edit : Edit.t
      ; selection : Editor_wire.Selection.t
      }
    [@@deriving bin_io, equal]

    let max_candidates = 32
    let max_label_bytes = 256
    let max_replacement_bytes = 16_384
    let max_payload_bytes = 65_536

    let valid_line text ~max_bytes =
      let length = String.length text in
      length > 0
      && length <= max_bytes
      && Stdlib.String.is_valid_utf_8 text
      && not (String.exists text ~f:(fun c -> Char.to_int c < 32))
    ;;

    let valid t =
      valid_line t.label ~max_bytes:max_label_bytes
      && String.length t.edit.replacement <= max_replacement_bytes
      && Edit.valid_batch [ t.edit ]
      && valid_selection t.selection
    ;;

    let payload_bytes t = String.length t.label + String.length t.edit.replacement

    let check_batch items ~valid ~bytes =
      let rec loop count remaining = function
        | [] -> count > 0
        | item :: rest ->
          let item_bytes = bytes item in
          count < max_candidates
          && item_bytes <= remaining
          && valid item
          && loop (count + 1) (remaining - item_bytes) rest
      in
      loop 0 max_payload_bytes items
    ;;

    let valid_batch candidates = check_batch candidates ~valid ~bytes:payload_bytes
    let valid_candidate = valid

    module Described = struct
      type candidate = t [@@deriving bin_io, equal]

      type t =
        { candidate : candidate
        ; detail : string option
        }
      [@@deriving bin_io, equal]

      let max_detail_bytes = 128

      let valid t =
        valid_candidate t.candidate
        && Option.for_all t.detail ~f:(valid_line ~max_bytes:max_detail_bytes)
      ;;

      let valid_batch candidates =
        check_batch candidates ~valid ~bytes:(fun t ->
          payload_bytes t.candidate
          + Option.value_map t.detail ~default:0 ~f:String.length)
      ;;
    end
  end

  module Completion_appearance = struct
    module Placement = struct
      type t =
        | Caret
        | Caret_or_editor_strip
      [@@deriving bin_io, equal]
    end

    type t =
      { choice : Choice_appearance_wire.t
      ; label : string
      ; inset : float
      ; max_height : float
      ; heading_style : Style_wire.Style.t list
      ; detail_style : Style_wire.Style.t list
      ; heading_icon : Resource_id.t option
      }
    [@@deriving bin_io, equal]

    let text_field ~max_font : Style_wire.Field.t -> bool = function
      | Foreground (Rgba value) -> Int64.(value >= 0L && value <= 0xffff_ffffL)
      | Font_size size -> Float.(size >= 8. && size <= max_font)
      | Font_family name -> Completion.valid_line name ~max_bytes:128
      | Font_weight weight -> Int64.(weight >= 100L && weight <= 900L)
      | _ -> false
    ;;

    let decoration_field : Style_wire.Field.t -> bool = function
      | Background _
      | Foreground _
      | Opacity _
      | Border_color _
      | Shadows _
      | Top_left_radius _
      | Top_right_radius _
      | Bottom_left_radius _
      | Bottom_right_radius _
      | Cursor _ -> true
      | _ -> false
    ;;

    let style_fields ~states ~valid styles =
      List.for_all styles ~f:(function
        | Style_wire.Style.Fields fields -> List.for_all fields ~f:valid
        | State (state, fields) ->
          List.mem states state ~equal:Int64.equal && List.for_all fields ~f:valid
        | _ -> false)
    ;;

    let valid t =
      let row_font = Float.min 18. (t.choice.row_height -. 4.) in
      let text_style ~max_font styles =
        List.length styles <= 8
        && style_fields ~states:[] ~valid:(text_field ~max_font) styles
      in
      Completion.valid_line t.label ~max_bytes:256
      && Float.(is_finite t.inset && t.inset >= 0. && t.inset <= 24.)
      && Float.(is_finite t.max_height && t.max_height <= 1024.)
      && Float.(t.choice.row_height >= 16. && t.choice.row_height <= 128.)
      && Float.(t.max_height >= 29. + (2. * t.inset) + t.choice.row_height)
      && style_fields ~states:[ 2L ] ~valid:decoration_field t.choice.popup_style
      && style_fields
           ~states:[ 1L; 2L; 3L; 6L; 7L ]
           ~valid:(fun field ->
             decoration_field field || text_field ~max_font:row_font field)
           t.choice.option_style
      && text_style ~max_font:12. t.heading_style
      && text_style ~max_font:row_font t.detail_style
    ;;
  end

  module Information = struct
    let max_hover_bytes = 4_096
    let max_styled_hover_bytes = 8_192
    let max_hover_spans = 256
    let max_label_bytes = 1_024
    let max_documentation_bytes = 4_096
    let max_parameters = 16
    let max_signatures = 8
    let max_payload_bytes = 32_768

    let valid_text ~max_bytes text =
      let bytes = String.length text in
      bytes > 0
      && bytes <= max_bytes
      && Stdlib.String.is_valid_utf_8 text
      && not (String.contains text '\000')
    ;;

    let valid_hover = valid_text ~max_bytes:max_hover_bytes

    let valid_styled_hover (content : Text_content_wire.t) =
      valid_text ~max_bytes:max_styled_hover_bytes content.text
      && List.length content.spans <= max_hover_spans
      && Text_content_wire.valid content
    ;;

    module Parameter = struct
      type t =
        { start : int
        ; end_ : int
        }
      [@@deriving bin_io, equal]

      let valid t = t.start >= 0 && t.start < t.end_ && t.end_ <= max_label_bytes
    end

    module Signature = struct
      type t =
        { label : string
        ; parameters : Parameter.t list
        ; documentation : string option
        }
      [@@deriving bin_io, equal]

      let bytes t =
        String.length t.label
        + Option.value_map t.documentation ~default:0 ~f:String.length
      ;;

      let valid t =
        let length = String.length t.label in
        let boundary offset =
          offset = length
          || (offset < length && Char.to_int t.label.[offset] land 0xc0 <> 0x80)
        in
        let rec parameters previous count = function
          | [] -> true
          | (parameter : Parameter.t) :: rest ->
            count < max_parameters
            && Parameter.valid parameter
            && previous <= parameter.start
            && boundary parameter.start
            && boundary parameter.end_
            && parameters parameter.end_ (count + 1) rest
        in
        valid_text ~max_bytes:max_label_bytes t.label
        && (not (String.exists t.label ~f:(fun c -> Char.to_int c < 32)))
        && Option.for_all
             t.documentation
             ~f:(valid_text ~max_bytes:max_documentation_bytes)
        && parameters 0 0 t.parameters
      ;;
    end

    module Signatures = struct
      type t =
        { signatures : Signature.t list
        ; active_signature : int
        ; active_parameter : int option
        }
      [@@deriving bin_io, equal]

      let valid t =
        let rec fits count remaining = function
          | [] -> true
          | signature :: rest ->
            let bytes = Signature.bytes signature in
            count < max_signatures
            && bytes <= remaining
            && Signature.valid signature
            && fits (count + 1) (remaining - bytes) rest
        in
        fits 0 max_payload_bytes t.signatures
        && t.active_signature >= 0
        &&
        match List.nth t.signatures t.active_signature with
        | None -> false
        | Some selection ->
          Option.for_all t.active_parameter ~f:(fun parameter ->
            parameter >= 0 && parameter < List.length selection.parameters)
      ;;
    end

    type t =
      | Hover of string
      | Signature_help of Signatures.t
      | Styled_hover of Text_content_wire.t
    [@@deriving bin_io, equal]

    let valid = function
      | Hover text -> valid_hover text
      | Signature_help values -> Signatures.valid values
      | Styled_hover content -> valid_styled_hover content
    ;;
  end

  module Mode = struct
    type t =
      | Disabled
      | Enabled of int64 option
    [@@deriving bin_io, equal]
  end

  module Request = struct
    type t =
      | Configure of Mode.t
      | Trigger
      | Await
      | Cancel_wait
      | Cancel of int64 * int64
      | Resolve of int64 * int64 * Reply.t
      | Publish_diagnostics of int64 * int64 * Diagnostic.t list
      | Present_completion of int64 * int64 * Completion.t list
      | Dismiss_completion of int64 * int64
      | Present_information of int64 * int64 * Range.t option * Information.t
      | Dismiss_information of int64 * int64
      | Trigger_at_pointer
      | Present_described_completion of int64 * int64 * Completion.Described.t list
      | Present_completion_with_editor_strip of
          int64 * int64 * Completion.Described.t list
      | Present_styled_completion of
          int64
          * int64
          * Completion_appearance.Placement.t
          * Completion_appearance.t
          * Completion.Described.t list
    [@@deriving bin_io, equal]

    let valid = function
      | Configure (Enabled generation) -> Observation.valid_caller generation
      | Cancel (view_generation, request_id)
      | Dismiss_completion (view_generation, request_id)
      | Dismiss_information (view_generation, request_id) ->
        Int64.(view_generation > 0L && request_id > 0L)
      | Resolve (view_generation, request_id, reply) ->
        Int64.(view_generation > 0L && request_id > 0L) && Reply.valid reply
      | Publish_diagnostics (view_generation, request_id, entries) ->
        Int64.(view_generation > 0L && request_id > 0L) && Diagnostic.valid_batch entries
      | Present_completion (view_generation, request_id, candidates) ->
        Int64.(view_generation > 0L && request_id > 0L)
        && Completion.valid_batch candidates
      | Present_described_completion (view_generation, request_id, candidates)
      | Present_completion_with_editor_strip (view_generation, request_id, candidates) ->
        Int64.(view_generation > 0L && request_id > 0L)
        && Completion.Described.valid_batch candidates
      | Present_styled_completion (view_generation, request_id, _, appearance, candidates)
        ->
        Int64.(view_generation > 0L && request_id > 0L)
        && Completion_appearance.valid appearance
        && Completion.Described.valid_batch candidates
      | Present_information (view_generation, request_id, range, content) ->
        Int64.(view_generation > 0L && request_id > 0L)
        && Option.for_all range ~f:Range.valid
        && Information.valid content
      | Configure Disabled | Trigger | Trigger_at_pointer | Await | Cancel_wait -> true
    ;;
  end

  module Response = struct
    type t =
      | Ack
      | Observed of Observation.t
      | Wait_cancelled
    [@@deriving bin_io, equal]

    let valid = function
      | Observed observation -> Observation.valid observation
      | Ack | Wait_cancelled -> true
    ;;
  end
end

module Anchor = struct
  module Scope = struct
    type t =
      | Placement of Attachment.t * int64
      | Assistance of int64 * int64
    [@@deriving bin_io, equal]

    let revision = function
      | Placement (_, revision) | Assistance (_, revision) -> revision
    ;;

    let valid = function
      | Placement (_, revision) -> Int64.(revision >= 0L)
      | Assistance (generation, revision) -> Int64.(generation > 0L && revision >= 0L)
    ;;
  end

  module Target = struct
    type t =
      | Caret
      | Range of Assistance.Range.t
      | Diagnostic of int64 * int * Assistance.Range.t
    [@@deriving bin_io, equal]

    let valid = function
      | Caret -> true
      | Range range -> Assistance.Range.valid range
      | Diagnostic (request_id, index, range) ->
        Int64.(request_id > 0L)
        && index >= 0
        && index < Assistance.Diagnostic.max_entries
        && Assistance.Range.valid range
    ;;
  end

  module Query = struct
    type t =
      { scope : Scope.t
      ; target : Target.t
      }
    [@@deriving bin_io, equal]

    let valid t = Scope.valid t.scope && Target.valid t.target
  end

  module Unavailable = struct
    type t =
      | Hidden
      | Disabled
      | Unfocused
      | Composing
      | Unpainted
      | Clipped
    [@@deriving bin_io, equal, sexp_of]
  end

  module Observation = struct
    type t =
      | Visible of Assistance.Range.t * Editor_geometry_wire.t
      | Unavailable of Unavailable.t
    [@@deriving bin_io, equal]

    let valid = function
      | Unavailable _ -> true
      | Visible (range, geometry) ->
        Assistance.Range.valid range
        && Editor_geometry_wire.is_valid geometry
        && ((not (Int64.equal range.start range.end_)) || Float.equal geometry.width 0.)
    ;;

    let valid_for (query : Query.t) observation =
      valid observation
      &&
      match observation with
      | Unavailable _ -> true
      | Visible (range, geometry) ->
        Int64.equal geometry.revision (Scope.revision query.scope)
        &&
          (match query.target with
          | Caret -> Int64.equal range.start range.end_
          | Range expected | Diagnostic (_, _, expected) ->
            Assistance.Range.equal expected range)
    ;;
  end

  module Request = struct
    type t =
      | Read of Query.t
      | Await_change of Query.t * Observation.t
      | Cancel_wait
    [@@deriving bin_io, equal]

    let valid = function
      | Read query -> Query.valid query
      | Await_change (query, after) ->
        Query.valid query && Observation.valid_for query after
      | Cancel_wait -> true
    ;;
  end

  module Response = struct
    type t =
      | Observed of Observation.t
      | Wait_cancelled
    [@@deriving bin_io, equal]

    let valid = function
      | Observed observation -> Observation.valid observation
      | Wait_cancelled -> true
    ;;
  end
end

module Request = struct
  type t =
    | Open of string * string * Backing.t
    | Read of Handle.t
    | Prepare_save of Handle.t
    | Acknowledge_save of Handle.t * int64 * Save.Outcome.t
    | Reload of Guard.t * Reload_policy.t * string * string
    | Close of Guard.t * Close_policy.t
    | Edit of Target.t * Edit.t list * Editor_wire.Selection.t
    | Navigate of Target.t * Navigation.t * Editor_wire.Selection.t
    | Await_changes of Handle.t * int64
    | Cancel_changes
    | Set_highlights of Target.t * Highlight.Layer.t * Highlight.Span.t list
    | Assistance of Handle.t * Assistance.Request.t
    | Anchor of Handle.t * Anchor.Request.t
    | Open_with_lexical of string * string * Backing.t * Highlight.Span.t list
  [@@deriving bin_io, equal]

  let sexp_of_t = function
    | Open _ -> Sexp.Atom "Open"
    | Read _ -> Atom "Read"
    | Prepare_save _ -> Atom "Prepare_save"
    | Acknowledge_save _ -> Atom "Acknowledge_save"
    | Reload _ -> Atom "Reload"
    | Close _ -> Atom "Close"
    | Edit _ -> Atom "Edit"
    | Navigate _ -> Atom "Navigate"
    | Await_changes _ -> Atom "Await_changes"
    | Cancel_changes -> Atom "Cancel_changes"
    | Set_highlights _ -> Atom "Set_highlights"
    | Assistance _ -> Atom "Assistance"
    | Anchor _ -> Atom "Anchor"
    | Open_with_lexical _ -> Atom "Open_with_lexical"
  ;;

  let valid = function
    | Edit (target, edits, selection) ->
      Target.valid target && Edit.valid_batch edits && valid_selection selection
    | Navigate (target, _, selection) -> Target.valid target && valid_selection selection
    | Await_changes (handle, after) -> Handle.valid handle && Int64.(after >= 0L)
    | Set_highlights (target, _, spans) -> Target.valid target && Highlight.valid spans
    | Assistance (handle, request) ->
      Handle.valid handle && Assistance.Request.valid request
    | Anchor (handle, request) -> Handle.valid handle && Anchor.Request.valid request
    | Open_with_lexical (_, _, _, spans) -> Highlight.valid spans
    | Open _
    | Read _
    | Prepare_save _
    | Acknowledge_save _
    | Reload _
    | Close _
    | Cancel_changes -> true
  ;;
end

module Response = struct
  type t =
    | Opened of Handle.t
    | Snapshot of Snapshot.t
    | Save_prepared of Save.t
    | Save_acknowledged of Save.Acknowledgement.t
    | Closed
    | Recovered of Snapshot.t
    | Failed of Error.t
    | Revision_advanced of int64
    | Resnapshot_required
    | Changes_cancelled
    | Highlights_set
    | Assistance of Assistance.Response.t
    | Anchor of Anchor.Response.t
  [@@deriving bin_io, equal]

  let sexp_of_t = function
    | Opened _ -> Sexp.Atom "Opened"
    | Snapshot _ -> Atom "Snapshot"
    | Save_prepared _ -> Atom "Save_prepared"
    | Save_acknowledged outcome -> Save.Acknowledgement.sexp_of_t outcome
    | Closed -> Atom "Closed"
    | Recovered _ -> Atom "Recovered"
    | Failed error -> Error.sexp_of_t error
    | Revision_advanced _ -> Atom "Revision_advanced"
    | Resnapshot_required -> Atom "Resnapshot_required"
    | Changes_cancelled -> Atom "Changes_cancelled"
    | Highlights_set -> Atom "Highlights_set"
    | Assistance _ -> Atom "Assistance"
    | Anchor _ -> Atom "Anchor"
  ;;
end
