open Core

let max_text_bytes = 262_144
let history_budget_bytes = 2 * 1024 * 1024

module Mode = struct
  type t =
    | Single_line
    | Multiline
    | Source_code
  [@@deriving equal, sexp_of]
end

module Password_display = struct
  type t =
    | Hidden
    | Revealed
  [@@deriving equal, sexp_of]
end

module Privacy = struct
  type t =
    | Plain
    | Password of Password_display.t
  [@@deriving equal, sexp_of]
end

let valid_utf8 text =
  Stdlib.String.is_valid_utf_8 text && not (String.contains text '\000')
;;

let validate_text ~mode text =
  if String.length text > max_text_bytes
  then Or_error.error_string "input text exceeds 256 KiB"
  else if not (valid_utf8 text)
  then Or_error.error_string "input text must be UTF-8 without NUL"
  else (
    match mode with
    | Mode.Single_line
      when String.exists text ~f:(fun char ->
             Char.equal char '\n' || Char.equal char '\r') ->
      Or_error.error_string "single-line input cannot contain newlines"
    | Single_line | Multiline | Source_code -> Ok ())
;;

module Content_hint = Input_content_hint
module Search = Editor_search

module Config = struct
  type t =
    { mode : Mode.t
    ; privacy : Privacy.t
    ; content_hint : Content_hint.t option
    ; format : Input_format.t option
    ; edit_filter : Input_validation.t option
    ; layout : Text_area_layout.t option
    ; clear_on_escape : bool
    ; searchable : bool
    ; label : string
    ; placeholder : string
    ; read_only : bool
    ; disabled : bool
    ; submit_on_enter : bool
    ; auto_focus : bool
    ; min_rows : int
    ; max_rows : int
    }
  [@@deriving equal, sexp_of]

  let create
        ?(privacy = Privacy.Plain)
        ?content_hint
        ?format
        ?edit_filter
        ?layout
        ?(clear_on_escape = false)
        ?(searchable = false)
        ?(placeholder = "")
        ?(read_only = false)
        ?(disabled = false)
        ?submit_on_enter
        ?(auto_focus = false)
        ?(min_rows = 1)
        ?max_rows
        ~mode
        ~label
        ()
    =
    let single_line = Mode.equal mode Single_line in
    let source_code = Mode.equal mode Source_code in
    let submit_on_enter = Option.value submit_on_enter ~default:(not source_code) in
    let max_rows =
      Option.value
        max_rows
        ~default:
          (match mode with
           | Mode.Single_line | Source_code -> 1
           | Multiline -> 8)
    in
    if String.is_empty label || String.length label > 1024 || not (valid_utf8 label)
    then Or_error.error_string "input label must contain 1..1024 UTF-8 bytes without NUL"
    else if String.length placeholder > 4096 || not (valid_utf8 placeholder)
    then
      Or_error.error_string
        "input placeholder must contain at most 4096 UTF-8 bytes without NUL"
    else if single_line && searchable
    then Or_error.error_string "search requires multiline or source code mode"
    else if (not (Mode.equal mode Multiline)) && Option.is_some layout
    then Or_error.error_string "text-area layout requires multiline mode"
    else if (not single_line) && Option.is_some edit_filter
    then Or_error.error_string "input edit filtering requires single-line mode"
    else if (not single_line) && Option.is_some format
    then Or_error.error_string "input formatting requires single-line mode"
    else if (not single_line) && not (Privacy.equal privacy Plain)
    then Or_error.error_string "password input must be single-line"
    else if
      source_code && (clear_on_escape || submit_on_enter || Option.is_some content_hint)
    then
      Or_error.error_string "source editors do not support field actions or content hints"
    else if
      Option.exists content_hint ~f:Content_hint.Expert.is_password
      && Privacy.equal privacy Plain
    then Or_error.error_string "password content hint requires explicit password privacy"
    else if min_rows < 1 || max_rows < min_rows || max_rows > 256
    then Or_error.error_string "input rows must satisfy 1 <= min_rows <= max_rows <= 256"
    else if single_line && (min_rows <> 1 || max_rows <> 1)
    then Or_error.error_string "single-line input requires one row"
    else if source_code && (min_rows <> 1 || max_rows <> 1)
    then Or_error.error_string "source editor size comes from its viewport"
    else
      Ok
        { mode
        ; privacy
        ; content_hint
        ; format
        ; edit_filter
        ; layout
        ; clear_on_escape
        ; searchable
        ; label
        ; placeholder
        ; read_only
        ; disabled
        ; submit_on_enter
        ; auto_focus
        ; min_rows
        ; max_rows
        }
  ;;

  let mode t = t.mode
  let privacy t = t.privacy
  let content_hint t = t.content_hint
  let format t = t.format
  let edit_filter t = t.edit_filter
  let layout t = t.layout
  let clear_on_escape t = t.clear_on_escape
  let searchable t = t.searchable
end

module Revision = struct
  type t = int64 [@@deriving compare, equal, sexp_of]

  let of_int64 value =
    if Int64.(value < 0L)
    then Or_error.error_string "negative editor revision"
    else Ok value
  ;;

  let to_int64 t = t
end

module Selection = struct
  type t =
    { anchor : int
    ; head : int
    }
  [@@deriving equal, sexp_of]

  let create ~anchor ~head =
    if anchor < 0 || head < 0 || anchor > max_text_bytes || head > max_text_bytes
    then Or_error.error_string "selection offsets must be UTF-8 byte offsets in 0..262144"
    else Ok { anchor; head }
  ;;

  let anchor t = t.anchor
  let head t = t.head

  let validate t ~text =
    let boundary offset =
      offset <= String.length text
      && (offset = String.length text || Char.to_int text.[offset] land 0xc0 <> 0x80)
    in
    if Stdlib.String.is_valid_utf_8 text && boundary t.anchor && boundary t.head
    then Ok ()
    else Or_error.error_string "selection is outside text or splits a UTF-8 character"
  ;;
end

module Selection_policy = struct
  type t =
    | Start
    | End
    | Preserve
    | Select of Selection.t
  [@@deriving equal, sexp_of]
end

module Undo_policy = struct
  type t =
    | Record
    | Reset
  [@@deriving equal, sexp_of]
end

module Snapshot = struct
  type t =
    { window : Gpuio_protocol.Window_id.t
    ; node : Gpuio_protocol.Node_id.t
    ; revision : Revision.t
    ; text : string
    ; selection : Selection.t
    ; composition : Selection.t option
    ; focused : bool
    }
  [@@deriving equal, sexp_of]

  let text t = t.text
  let revision t = t.revision
  let selection t = t.selection
  let composition t = t.composition
  let focused t = t.focused
end

module Submission = struct
  type t = Snapshot.t [@@deriving equal, sexp_of]

  let text = Snapshot.text
  let revision = Snapshot.revision
end

module Command = struct
  type t =
    | Replace of
        { text : string
        ; selection : Selection_policy.t
        ; undo : Undo_policy.t
        ; if_revision : Revision.t option
        }
    | Select of Selection.t
    | Focus
    | Undo
    | Redo
    | Submit
    | Read_snapshot
  [@@deriving equal, sexp_of]
end

module Focus_requirement = struct
  type t =
    | Allow_unfocused
    | Require_focused
  [@@deriving equal, sexp_of]
end

module Command_error = struct
  type t =
    | Not_mounted
    | Closed
    | Stale_editor
    | Stale_revision
    | Composing
    | Invalid_selection
    | Limit_exceeded
    | Busy
    | Native_failure
    | Invalid_text
    | Focus_blocked
    | Search_unavailable
    | Stale_search
    | Not_editable
    | Stale_selection
  [@@deriving equal, sexp_of]
end

module Event = struct
  type t =
    | Changed of Snapshot.t
    | Submitted of Submission.t
    | Search_changed of Search.Snapshot.t
  [@@deriving equal, sexp_of]
end

module Expert = struct
  type config = Config.t =
    { mode : Mode.t
    ; privacy : Privacy.t
    ; content_hint : Content_hint.t option
    ; format : Input_format.t option
    ; edit_filter : Input_validation.t option
    ; layout : Text_area_layout.t option
    ; clear_on_escape : bool
    ; searchable : bool
    ; label : string
    ; placeholder : string
    ; read_only : bool
    ; disabled : bool
    ; submit_on_enter : bool
    ; auto_focus : bool
    ; min_rows : int
    ; max_rows : int
    }

  let config t = t

  let snapshot ~window ~node ~revision ~text ~selection ~composition ~focused =
    let open Or_error.Let_syntax in
    let%bind () = validate_text ~mode:Multiline text in
    let%bind () = Selection.validate selection ~text in
    let%map () =
      match composition with
      | None -> Ok ()
      | Some range ->
        if Selection.anchor range > Selection.head range
        then Or_error.error_string "composition range must be ordered"
        else Selection.validate range ~text
    in
    { Snapshot.window; node; revision; text; selection; composition; focused }
  ;;

  let submission snapshot =
    if Option.is_some (Snapshot.composition snapshot)
    then Or_error.error_string "cannot submit during composition"
    else Ok snapshot
  ;;

  let submission_snapshot t = t
  let window (t : Snapshot.t) = t.window
  let node (t : Snapshot.t) = t.node

  let config_to_wire (t : Config.t) : Gpuio_protocol.Wire.Editor.Config.t =
    { label = t.label
    ; placeholder = t.placeholder
    ; read_only = t.read_only
    ; disabled = t.disabled
    ; submit_on_enter = t.submit_on_enter
    ; auto_focus = t.auto_focus
    ; min_rows = Int64.of_int t.min_rows
    ; max_rows = Int64.of_int t.max_rows
    }
  ;;

  let privacy_to_wire : Privacy.t -> Gpuio_protocol.Wire.Editor.Privacy.t = function
    | Plain -> Plain
    | Password Hidden -> Password_hidden
    | Password Revealed -> Password_revealed
  ;;

  let selection_to_wire (t : Selection.t) : Gpuio_protocol.Wire.Editor.Selection.t =
    { anchor = Int64.of_int t.anchor; head = Int64.of_int t.head }
  ;;

  let selection_of_wire (t : Gpuio_protocol.Wire.Editor.Selection.t) =
    if Int64.(t.anchor < 0L || t.head < 0L || t.anchor > 262_144L || t.head > 262_144L)
    then Or_error.error_string "invalid native selection offset"
    else
      Selection.create ~anchor:(Int64.to_int_exn t.anchor) ~head:(Int64.to_int_exn t.head)
  ;;

  let snapshot_of_wire ~window ~node (t : Gpuio_protocol.Wire.Editor.Snapshot.t) =
    let open Or_error.Let_syntax in
    let%bind revision = Revision.of_int64 t.revision in
    let%bind selection = selection_of_wire t.selection in
    let%bind composition =
      match t.composition with
      | None -> Ok None
      | Some range -> selection_of_wire range |> Or_error.map ~f:Option.some
    in
    snapshot
      ~window
      ~node
      ~revision
      ~text:t.text
      ~selection
      ~composition
      ~focused:t.focused
  ;;

  let selection_policy_to_wire
    : Selection_policy.t -> Gpuio_protocol.Wire.Editor.Selection_policy.t
    = function
    | Start -> Start
    | End -> End
    | Preserve -> Preserve
    | Select range -> Select (selection_to_wire range)
  ;;

  let undo_policy_to_wire : Undo_policy.t -> Gpuio_protocol.Wire.Editor.Undo_policy.t =
    function
    | Record -> Record
    | Reset -> Reset
  ;;

  let command_to_wire : Command.t -> Gpuio_protocol.Wire.Editor.Command.t = function
    | Replace { text; selection; undo; if_revision } ->
      Replace
        ( text
        , selection_policy_to_wire selection
        , undo_policy_to_wire undo
        , Option.map if_revision ~f:Revision.to_int64 )
    | Select range -> Select (selection_to_wire range)
    | Focus -> Focus
    | Undo -> Undo
    | Redo -> Redo
    | Submit -> Submit
    | Read_snapshot -> Read_snapshot
  ;;

  let observed_selection expected ~focus : Gpuio_protocol.Wire.Editor.Observed_selection.t
    =
    let require_focus =
      match (focus : Focus_requirement.t) with
      | Allow_unfocused -> false
      | Require_focused -> true
    in
    { revision = Revision.to_int64 (Snapshot.revision expected)
    ; selection = selection_to_wire (Snapshot.selection expected)
    ; require_focus
    }
  ;;

  let replace_at_selection_to_wire expected ~focus ~selection ~undo text
    : Gpuio_protocol.Wire.Editor.Command.t
    =
    Replace_at_selection
      ( text
      , selection_policy_to_wire selection
      , undo_policy_to_wire undo
      , observed_selection expected ~focus )
  ;;

  let select_at_selection_to_wire expected ~focus ~selection
    : Gpuio_protocol.Wire.Editor.Command.t
    =
    Select_at_selection (selection_to_wire selection, observed_selection expected ~focus)
  ;;

  let error_of_wire : Gpuio_protocol.Wire.Editor.Error.t -> Command_error.t = function
    | Not_mounted -> Not_mounted
    | Closed -> Closed
    | Stale_editor -> Stale_editor
    | Stale_revision -> Stale_revision
    | Composing -> Composing
    | Invalid_selection -> Invalid_selection
    | Limit_exceeded -> Limit_exceeded
    | Busy -> Busy
    | Native_failure -> Native_failure
    | Invalid_text -> Invalid_text
    | Focus_blocked -> Focus_blocked
    | Search_unavailable -> Search_unavailable
    | Stale_search -> Stale_search
    | Not_editable -> Not_editable
    | Stale_selection -> Stale_selection
  ;;
end
