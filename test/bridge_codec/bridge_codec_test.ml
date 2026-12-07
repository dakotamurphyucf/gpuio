(* These epoch-1 byte fixtures test the retained encoding, not live negotiation. *)
open Core
open Gpuio_protocol

let window = Window_id.create ~slot:0L ~generation:1L |> Or_error.ok_exn
let root = Node_id.create ~slot:0L ~generation:1L |> Or_error.ok_exn
let child = Node_id.create ~slot:1L ~generation:2L |> Or_error.ok_exn
let handler = Handler_id.create ~slot:2L ~generation:3L |> Or_error.ok_exn

let request =
  Wire.Message.Apply
    { window
    ; base = 127L
    ; revision = 128L
    ; operations =
        [ Create (root, Container, "", None)
        ; Create (child, Button, "λ 🦀", Some handler)
        ; Set_style
            ( root
            , [ Width (Percent 100.)
              ; Padding 12.
              ; Background (Rgba 0x112233ffL)
              ; Hover_background (Token 1L)
              ; Opacity 0.75
              ] )
        ; Splice (root, 0L, 0L, [ child ])
        ; Set_root (Some root)
        ]
    }
;;

let events : Wire.Event.t list =
  [ Welcome (1L, 7L)
  ; Opened (1L, window)
  ; Accepted (window, 128L)
  ; Rendered (window, 128L)
  ; Press (window, child, handler, 128L)
  ; Rejected (window, 129L, Invalid_tree)
  ; Frame_requested (9L, window, 128L)
  ; Failed (10L, Busy)
  ; Overloaded window
  ; Closed (11L, window)
  ; Stopped
  ]
;;

let load_hex path =
  let hex = Eio.Path.load path |> String.strip in
  String.init
    (String.length hex / 2)
    ~f:(fun i ->
      Char.of_int_exn (Int.of_string ("0x" ^ String.sub hex ~pos:(i * 2) ~len:2)))
;;

let%expect_test "independently constructed OCaml and Rust fixtures agree" =
  Eio_main.run (fun env ->
    let cwd = Eio.Stdenv.cwd env in
    let request_bytes = load_hex Eio.Path.(cwd / "bridge-v1-request.hex") in
    let event_bytes = load_hex Eio.Path.(cwd / "bridge-v1-events.hex") in
    let encoded = Wire.Message.encode request |> Or_error.ok_exn in
    Expect_test_helpers_core.require_equal [%here] (module String) request_bytes encoded;
    let pos_ref = ref 0 in
    let decoded = Wire.Message.bin_read_t (Bigstring.of_string request_bytes) ~pos_ref in
    Expect_test_helpers_core.require [%here] (Wire.Message.equal request decoded);
    Expect_test_helpers_core.require [%here] (!pos_ref = String.length request_bytes);
    let decoded_events = Wire.Event.decode event_bytes |> Or_error.ok_exn in
    if not (List.equal Wire.Event.equal decoded_events events)
    then print_s [%sexp (decoded_events : Wire.Event.t list)];
    Expect_test_helpers_core.require
      [%here]
      (List.equal Wire.Event.equal decoded_events events);
    let encoded_events =
      Bin_prot.Utils.bin_dump [%bin_writer: Wire.Event.t list] events
      |> Bigstring.to_string
    in
    Expect_test_helpers_core.require_equal
      [%here]
      (module String)
      event_bytes
      encoded_events;
    for length = 0 to String.length event_bytes - 1 do
      Expect_test_helpers_core.require
        [%here]
        (Or_error.is_error (Wire.Event.decode (String.prefix event_bytes length)))
    done;
    print_s [%sexp ("BRIDGE_CODEC_PASS" : string)]);
  [%expect {| BRIDGE_CODEC_PASS |}]
;;

let%expect_test "invalid generations, unbounded envelopes and trailing bytes fail" =
  print_s [%sexp (Or_error.is_error (Node_id.create ~slot:0L ~generation:0L) : bool)];
  List.iter [ "\001\001\001\000\000"; "\254\001\001"; "\001\009\000" ] ~f:(fun bytes ->
    print_s [%sexp (Or_error.is_error (Wire.Event.decode bytes) : bool)]);
  [%expect
    {| 
    true
    true
    true
    true |}]
;;

let%expect_test "source editor retains its tag across the current exact bridge handshake" =
  let source =
    let handler = Handler_id.create ~slot:0L ~generation:1L |> Or_error.ok_exn in
    Wire.Message.Apply
      { window
      ; base = 0L
      ; revision = 1L
      ; operations = [ Create (root, Source_editor, "x", Some handler) ]
      }
  in
  Eio_main.run (fun env ->
    let cwd = Eio.Stdenv.cwd env in
    let fixture = load_hex Eio.Path.(cwd / "bridge-source-editor.hex") in
    let encoded = Wire.Message.encode source |> Or_error.ok_exn in
    Expect_test_helpers_core.require_equal [%here] (module String) fixture encoded);
  let focused_kind =
    Bin_prot.Utils.bin_dump [%bin_writer: Wire.Window.Input_kind.t] Source_editor
    |> Bigstring.to_string
  in
  Expect_test_helpers_core.require_equal [%here] (module String) "\007" focused_kind;
  let welcome ~protocol_version =
    Wire.validate_welcome ~protocol_version ~available_capabilities:Wire.capabilities
  in
  let current = Wire.version in
  print_s [%sexp (Result.is_ok (welcome ~protocol_version:Int64.(current - 1L)) : bool)];
  print_s [%sexp (Result.is_ok (welcome ~protocol_version:current) : bool)];
  print_s [%sexp (Result.is_ok (welcome ~protocol_version:Int64.(current + 1L)) : bool)];
  [%expect
    {|
    false
    true
    false |}]
;;

let%expect_test
    "guarded selection, guarded replacement and ordinary replacement have distinct wire \
     tags"
  =
  Eio_main.run (fun env ->
    let cwd = Eio.Stdenv.cwd env in
    let compare_bytes file encoded =
      Expect_test_helpers_core.require_equal
        [%here]
        (module String)
        (load_hex Eio.Path.(cwd / file))
        encoded
    in
    let destination : Wire.Editor.Selection_policy.t =
      Select { anchor = 4L; head = 4L }
    in
    let observed : Wire.Editor.Observed_selection.t =
      { revision = 3L; selection = { anchor = 2L; head = 0L }; require_focus = true }
    in
    let commands : (string * Wire.Editor.Command.t) list =
      [ ( "editor-replace-observed.hex"
        , Replace_at_selection ("Task", destination, Record, observed) )
      ; ( "editor-select-observed.hex"
        , Select_at_selection ({ anchor = 4L; head = 2L }, observed) )
      ; "editor-replace-legacy.hex", Replace ("Task", destination, Record, Some 3L)
      ]
    in
    List.iter commands ~f:(fun (file, command) ->
      Wire.Message.encode (Editor_command (7L, window, child, command))
      |> Or_error.ok_exn
      |> compare_bytes file);
    let invalid =
      [ 0L, snd (List.hd_exn commands)
      ; 0L, Select_at_selection ({ anchor = 4L; head = 2L }, observed)
      ; 7L, Select_at_selection ({ anchor = 4L; head = 262_145L }, observed)
      ; ( 7L
        , Select_at_selection
            ({ anchor = 4L; head = 2L }, { observed with revision = -1L }) )
      ; ( 7L
        , Select_at_selection
            ( { anchor = 4L; head = 2L }
            , { observed with selection = { anchor = -1L; head = 0L } } ) )
      ]
    in
    List.iter invalid ~f:(fun (correlation, command) ->
      Expect_test_helpers_core.require
        [%here]
        (Or_error.is_error
           (Wire.Message.encode (Editor_command (correlation, window, child, command)))));
    let result : Wire.Event.t =
      Editor_result (7L, window, child, Failed Stale_selection)
    in
    let result_bytes = load_hex Eio.Path.(cwd / "editor-replace-stale-selection.hex") in
    let decoded = Wire.Event.decode result_bytes |> Or_error.ok_exn in
    Expect_test_helpers_core.require
      [%here]
      (List.equal Wire.Event.equal [ result ] decoded);
    Bin_prot.Utils.bin_dump [%bin_writer: Wire.Event.t list] [ result ]
    |> Bigstring.to_string
    |> compare_bytes "editor-replace-stale-selection.hex");
  [%expect {| |}]
;;
