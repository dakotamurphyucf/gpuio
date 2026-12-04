open Core
module Document = Gpuio.Editor_document
module Wire = Gpuio_protocol.Editor_document_wire

let ok = Or_error.ok_exn
let document : Wire.Handle.t = { id = "doc"; incarnation = 2L }
let guard : Wire.Guard.t = { document; revision = 7L; checkpoint = 3L }

let snapshot : Wire.Snapshot.t =
  { guard
  ; text = "aλ"
  ; selection = { anchor = 3L; head = 1L }
  ; composition = None
  ; status = Dirty
  ; backing = Version "v1"
  ; attachment = None
  }
;;

let%expect_test "validated bytes and typed document fences" =
  let print result = print_s [%sexp (Result.is_ok result : bool)] in
  print (Document.Id.of_string (String.make 256 'x'));
  print (Document.Id.of_string (String.make 257 'x'));
  print (Document.Id.of_string "bad\000id");
  print (Document.Backing.Version.of_string "\255");
  print (Document.Contents.of_string (String.make Gpuio.Text_input.max_text_bytes 'x'));
  print
    (Document.Contents.of_string (String.make (Gpuio.Text_input.max_text_bytes + 1) 'x'));
  let value = Document.Expert.snapshot_of_wire snapshot |> ok in
  let observed_guard = Document.Snapshot.guard value in
  assert (Wire.Guard.equal guard (Document.Expert.guard_to_wire observed_guard));
  assert (Document.Status.equal (Document.Snapshot.status value) Dirty);
  assert (String.equal (Document.Snapshot.contents value |> Document.Contents.text) "aλ");
  let selection = Document.Snapshot.selection value in
  print_s
    [%sexp
      (Gpuio.Text_input.Selection.anchor selection : int)
    , (Gpuio.Text_input.Selection.head selection : int)];
  print
    (Document.Expert.snapshot_of_wire
       { snapshot with selection = { anchor = 2L; head = 1L } });
  print
    (Document.Expert.snapshot_of_wire
       { snapshot with status = Clean; backing = Unbacked });
  print (Document.Expert.snapshot_of_wire { snapshot with status = Composing });
  print (Document.Expert.handle_of_wire { document with incarnation = 0L });
  print
    (Document.Expert.save_of_wire
       { guard; sequence = 0L; text = "aλ"; backing = Version "v1" });
  [%expect
    {|
    true
    false
    false
    false
    true
    false
    (3 1)
    false
    false
    false
    false
    false
    |}]
;;

let hex buffer =
  buffer
  |> Bigstring.to_string
  |> String.to_list
  |> List.map ~f:(fun character -> sprintf "%02x" (Char.to_int character))
  |> String.concat
;;

let%expect_test "document request and response values match paired fixtures" =
  let request value =
    Bin_prot.Utils.bin_dump [%bin_writer: Wire.Request.t] value |> hex
  in
  let response value =
    Bin_prot.Utils.bin_dump [%bin_writer: Wire.Response.t] value |> hex
  in
  let target : Wire.Target.t =
    { document
    ; attachment =
        { window = Gpuio_protocol.Window_id.create ~slot:0L ~generation:1L |> ok
        ; node = Gpuio_protocol.Node_id.create ~slot:1L ~generation:2L |> ok
        }
    ; revision = 7L
    }
  in
  let actual =
    [ request (Reload (guard, Discard_local, "λ", "v2"))
    ; request (Acknowledge_save (document, 9L, Persisted "v2"))
    ; request (Acknowledge_save (document, 9L, Conflict))
    ; request (Acknowledge_save (document, 9L, Failed))
    ; response (Save_acknowledged Saved_current)
    ; response (Save_acknowledged Saved_earlier)
    ; response (Save_acknowledged Conflict_recorded)
    ; response (Save_acknowledged Failure_recorded)
    ; response (Snapshot snapshot)
    ; request
        (Edit
           ( target
           , [ { start = 0L; end_ = 1L; replacement = "λ" }
             ; { start = 3L; end_ = 3L; replacement = "!" }
             ]
           , { anchor = 4L; head = 2L } ))
    ; request (Navigate (target, Reveal, { anchor = 3L; head = 1L }))
    ; response (Failed Stale_revision)
    ; response (Failed Invalid_range)
    ; response (Failed Invalid_selection)
    ; response (Failed Not_editable)
    ; response (Failed View_hidden)
    ; request (Await_changes (document, 7L))
    ; request Cancel_changes
    ; response (Revision_advanced 8L)
    ; response Resnapshot_required
    ; response Changes_cancelled
    ; request
        (Set_highlights
           (target, Semantic, [ { start = 2L; end_ = 4L; foreground = 0x11_22_33L } ]))
    ; request (Set_highlights (target, Lexical, []))
    ; response Highlights_set
    ]
  in
  Eio_main.run (fun env ->
    let expected =
      Eio.Path.load Eio.Path.(Eio.Stdenv.cwd env / "editor-document-values.hex")
    in
    assert (List.equal String.equal actual (String.split_lines expected)));
  [%expect {| |}]
;;

let%expect_test "document message and response framing agrees with the native bridge" =
  let module Bridge = Gpuio_protocol.Wire in
  let handle : Wire.Handle.t = { id = "f"; incarnation = 1L } in
  let node = Gpuio_protocol.Node_id.create ~slot:1L ~generation:2L |> ok in
  let request = Bridge.Message.Editor_document (3L, Read handle) in
  let response =
    Bridge.Event.Editor_document_response (3L, Save_acknowledged Saved_earlier)
  in
  let encode_op value = Bin_prot.Utils.bin_dump [%bin_writer: Bridge.Op.t] value |> hex in
  assert (String.equal (Bridge.Message.encode request |> ok) "\x18\x03\x01\x01f\x01");
  assert (String.equal (encode_op (Set_editor_document (node, handle))) "810102016601");
  assert (Result.is_error (Bridge.Message.encode (Editor_document (0L, Read handle))));
  assert (
    Result.is_error
      (Bridge.Message.encode (Editor_document (3L, Await_changes (handle, -1L)))));
  assert (
    String.equal
      (Bridge.Message.encode (Editor_document (3L, Cancel_changes)) |> ok)
      "\x18\x03\x09");
  assert (
    Result.is_ok
      (Bridge.Message.encode
         (Editor_document (3L, Await_changes (handle, Int64.max_value)))));
  assert (
    List.equal
      Bridge.Event.equal
      (Bridge.Event.decode "\x01\x52\x03\x03\x01" |> ok)
      [ response ]);
  assert (Result.is_error (Bridge.Event.decode "\x01\x52\x00\x03\x01"));
  let window = Gpuio_protocol.Window_id.create ~slot:0L ~generation:1L |> ok in
  let rejected =
    Bridge.Event.Editor_document_mount_rejected (window, 3L, handle, Already_mounted)
  in
  assert (
    List.equal
      Bridge.Event.equal
      (Bridge.Event.decode "\x01\x53\x00\x01\x03\x01f\x01\x00" |> ok)
      [ rejected ]);
  assert (Result.is_error (Bridge.Event.decode "\x01\x53\x00\x01\x00\x01f\x01\x00"));
  assert (Result.is_error (Bridge.Event.decode "\x01\x53\x00\x01\x03\x01f\x00\x00"));
  [%expect {| |}]
;;

let%expect_test "typed edit batches normalize just the bounded disjoint source ranges" =
  let contents text = Document.Contents.of_string text |> ok in
  let edit byte_start byte_end text =
    Document.Edit.create ~byte_start ~byte_end ~replacement:(contents text) |> ok
  in
  let first = edit 1 2 "a" in
  let second = edit 2 2 "β" in
  let actual = Document.Edit_batch.create [ second; first ] |> ok in
  let expected : Wire.Edit.t list =
    [ { start = 1L; end_ = 2L; replacement = "a" }
    ; { start = 2L; end_ = 2L; replacement = "β" }
    ]
  in
  assert (List.equal Wire.Edit.equal (Document.Expert.edits_to_wire actual) expected);
  let rejected edits = assert (Or_error.is_error (Document.Edit_batch.create edits)) in
  rejected [];
  rejected [ first; edit 1 1 "" ];
  rejected [ edit 0 2 "x"; first ];
  rejected [ edit 0 0 (String.make Document.Limits.max_source_bytes 'x'); second ];
  rejected (List.init (Document.Limits.max_edits_per_batch + 1) ~f:(fun i -> edit i i ""));
  [%expect {| |}]
;;

let%expect_test "highlight spans are opaque, bounded and disjoint" =
  let module Highlight = Document.Highlight in
  let foreground = Gpuio.Color_value.Rgba.of_hex "#112233" |> ok in
  let translucent = Gpuio.Color_value.Rgba.of_hex "#11223344" |> ok in
  let make byte_start byte_end =
    Highlight.Span.create ~byte_start ~byte_end ~foreground
  in
  let first = make 0 2 |> ok in
  let second = make 2 4 |> ok in
  let spans = Highlight.Spans.create [ second; first ] |> ok in
  let wire = Document.Expert.highlight_spans_to_wire spans in
  assert (
    List.equal
      Wire.Highlight.Span.equal
      wire
      [ { start = 0L; end_ = 2L; foreground = 0x11_22_33L }
      ; { start = 2L; end_ = 4L; foreground = 0x11_22_33L }
      ]);
  assert (List.is_empty (Document.Expert.highlight_spans_to_wire Highlight.Spans.empty));
  assert (Result.is_error (Highlight.Spans.create [ first; first ]));
  assert (Result.is_error (make 1 1));
  assert (Result.is_error (make (-1) 1));
  assert (Result.is_error (make 0 (Document.Limits.max_source_bytes + 1)));
  assert (
    Result.is_error
      (Highlight.Span.create ~byte_start:0 ~byte_end:1 ~foreground:translucent));
  let limit = Document.Limits.max_highlight_spans_per_layer in
  let batch count = List.init count ~f:(fun start -> make start (start + 1) |> ok) in
  assert (Result.is_ok (Highlight.Spans.create (batch limit)));
  assert (Result.is_error (Highlight.Spans.create (batch (limit + 1))));
  [%expect {| |}]
;;

let%expect_test "opening with initial lexical foreground matches the paired wire shape" =
  let module Bridge = Gpuio_protocol.Wire in
  let open_source spans =
    Bridge.Message.Editor_document
      (3L, Open_with_lexical ("doc", "aλ\r\n", Unbacked, spans))
  in
  let span : Wire.Highlight.Span.t = { start = 1L; end_ = 3L; foreground = 7L } in
  assert (
    String.equal
      (Bridge.Message.encode (open_source [ span ]) |> ok)
      "\x18\x03\x0d\x03doc\x05a\xce\xbb\r\n\x00\x01\x01\x03\x07");
  assert (Result.is_error (Bridge.Message.encode (open_source [ span; span ])));
  [%expect {| |}]
;;

let%expect_test "assistance reply shape and exact engine payload" =
  let module Assistance = Gpuio.Editor_assistance in
  let module Value = Wire.Assistance in
  let module Bridge = Gpuio_protocol.Wire in
  let range = Assistance.Range.create ~byte_start:3 ~byte_end:5 |> ok in
  assert (Result.is_error (Assistance.Range.create ~byte_start:3 ~byte_end:2));
  assert (Result.is_error (Assistance.Range.create ~byte_start:(-1) ~byte_end:0));
  assert (Result.is_error (Assistance.Caller_generation.of_int64 (-1L)));
  let max = Assistance.Reply.max_text_bytes in
  let ranges = List.init Assistance.Reply.max_ranges ~f:(fun _ -> range) in
  assert (Result.is_ok (Assistance.Reply.create ~text:(String.make max 'x') ~ranges));
  assert (
    Result.is_error (Assistance.Reply.create ~text:(String.make (max + 1) 'x') ~ranges));
  assert (Result.is_error (Assistance.Reply.create ~text:"a\000b" ~ranges:[]));
  assert (Result.is_error (Assistance.Reply.create ~text:"\255" ~ranges:[]));
  assert (Result.is_error (Assistance.Reply.create ~text:"a" ~ranges:(range :: ranges)));
  let reply = Assistance.Reply.create ~text:"λ" ~ranges:[ range ] |> ok in
  let command =
    Bridge.Message.Editor_document
      (3L, Assistance (document, Resolve (2L, 9L, Assistance.Expert.reply_to_wire reply)))
  in
  assert (
    String.equal
      (Bridge.Message.encode command |> ok)
      "\x18\x03\x0b\x03doc\x02\x05\x02\x09\x02\xce\xbb\x01\x03\x05");
  assert (
    Result.is_error
      (Bridge.Message.encode
         (Editor_document (3L, Assistance (document, Cancel (0L, 9L))))));
  let encoded_native =
    "\x01\x52\x03\x0b\x01\x09\x02\x01\x06\x07\x03\x01\x00\x01\x01\x02"
  in
  (match Bridge.Event.decode encoded_native |> ok with
   | [ Editor_document_response (3L, Assistance (Observed observation)) ] ->
     assert (Int64.equal observation.request_id 9L);
     assert (Int64.equal observation.view_generation 2L);
     assert (Option.equal Int64.equal observation.caller_generation (Some 6L));
     assert (Value.Trigger.equal observation.trigger Selection_changed);
     let context = Assistance.Expert.context_of_wire observation.context |> ok in
     assert (Int.equal (Assistance.Context.caret_byte context) 1);
     assert (Assistance.Context.focused context && Assistance.Context.available context)
   | _ -> assert false);
  let malformed =
    String.mapi encoded_native ~f:(fun i char -> if i = 6 then '\000' else char)
  in
  assert (Result.is_error (Bridge.Event.decode malformed));
  [%expect {| |}]
;;

let%expect_test "visible and unavailable anchor frames match the native bridge" =
  let module Anchor = Wire.Anchor in
  let module Value = Gpuio.Editor_anchor in
  let module Bridge = Gpuio_protocol.Wire in
  let caret : Anchor.Query.t = { scope = Assistance (2L, 7L); target = Caret } in
  let range : Anchor.Query.t = { caret with target = Range { start = 3L; end_ = 5L } } in
  let command action = Bridge.Message.Editor_document (3L, Anchor (document, action)) in
  assert (
    String.equal
      (Bridge.Message.encode (command (Read caret)) |> ok)
      "\x18\x03\x0c\x03doc\x02\x00\x01\x02\x07\x00");
  assert (
    String.equal
      (Bridge.Message.encode (command (Await_change (range, Unavailable Clipped))) |> ok)
      "\x18\x03\x0c\x03doc\x02\x01\x01\x02\x07\x01\x03\x05\x01\x05");
  let encoded_native =
    "\x01\x52\x03\x0c\x00\x00\x03\x03\x07\x00\x00\x00\x00\x00\x00\x28\x40\x00\x00\x00\x00\x00\x00\x42\x40\x00\x00\x00\x00\x00\x00\x00\x00\x00\x00\x00\x00\x00\x00\x30\x40"
  in
  (match Bridge.Event.decode encoded_native |> ok with
   | [ Editor_document_response (3L, Anchor (Observed observation)) ] ->
     assert (Result.is_error (Value.Expert.of_wire ~query:range observation));
     (match Value.Expert.of_wire ~query:caret observation |> ok with
      | Visible { range; geometry } ->
        assert (Int.equal (Gpuio.Editor_assistance.Range.byte_start range) 3);
        assert (Float.equal (Gpuio.Editor_geometry.width geometry) 0.);
        assert (Float.equal (Gpuio.Editor_geometry.x geometry) 12.);
        assert (Float.equal (Gpuio.Editor_geometry.y geometry) 36.);
        assert (Float.equal (Gpuio.Editor_geometry.height geometry) 16.)
      | Unavailable _ -> assert false)
   | _ -> assert false);
  let malformed =
    String.mapi encoded_native ~f:(fun i char -> if i = 32 then '\x40' else char)
  in
  assert (Result.is_error (Bridge.Event.decode malformed));
  [%expect {| |}]
;;

let%expect_test "bounded diagnostic batch and exact detail match the native bridge" =
  let module Value = Gpuio.Editor_diagnostic in
  let module Bridge = Gpuio_protocol.Wire in
  let range = Gpuio.Editor_assistance.Range.create ~byte_start:3 ~byte_end:3 |> ok in
  let entry message = Value.Entry.create ~severity:Error ~range ~message in
  let point = entry "λ" |> ok in
  let dense = entry (String.make Value.Entry.max_message_bytes 'x') |> ok in
  List.iter
    [ ""; "bad\000message"; "\255"; String.make 1_025 'x' ]
    ~f:(fun message -> assert (Result.is_error (entry message)));
  let all = List.init Value.Batch.max_entries ~f:(fun _ -> point) in
  assert (Result.is_ok (Value.Batch.create all));
  assert (Result.is_error (Value.Batch.create (point :: all)));
  assert (Result.is_error (Value.Batch.create (List.init 33 ~f:(fun _ -> dense))));
  let published = Value.Batch.create [ point ] |> ok |> Value.Expert.batch_to_wire in
  let message =
    Bridge.Message.Editor_document
      (3L, Assistance (document, Publish_diagnostics (2L, 9L, published)))
  in
  assert (
    String.equal
      (Bridge.Message.encode message |> ok)
      "\x18\x03\x0b\x03doc\x02\x06\x02\x09\x01\x03\x03\x03\x02\xce\xbb");
  let query : Wire.Anchor.Query.t =
    { scope = Assistance (2L, 7L)
    ; target = Diagnostic (9L, 0, { start = 3L; end_ = 3L })
    }
  in
  let message = Bridge.Message.Editor_document (3L, Anchor (document, Read query)) in
  assert (
    String.equal
      (Bridge.Message.encode message |> ok)
      "\x18\x03\x0c\x03doc\x02\x00\x01\x02\x07\x02\x09\x00\x03\x03");
  [%expect {| |}]
;;

let%expect_test "bounded completion and its exact dismissal match the native bridge" =
  let module Value = Gpuio.Editor_completion in
  let module Bridge = Gpuio_protocol.Wire in
  let candidate ?(label = "λ") ?detail replacement =
    let edit =
      Gpuio.Editor_document.Edit.create
        ~byte_start:3
        ~byte_end:4
        ~replacement:(Gpuio.Editor_document.Contents.of_string replacement |> ok)
      |> ok
    in
    let selection = Gpuio.Text_input.Selection.create ~anchor:5 ~head:3 |> ok in
    match detail with
    | Some detail -> Value.Candidate.create_with_detail ~label ~detail ~edit ~selection
    | None -> Value.Candidate.create ~label ~edit ~selection
  in
  let one = candidate "é" |> ok in
  let all = List.init Value.Batch.max_candidates ~f:(fun _ -> one) in
  assert (Result.is_ok (Value.Batch.create all));
  assert (Result.is_error (Value.Batch.create []));
  assert (Result.is_error (Value.Batch.create (one :: all)));
  let dense = candidate (String.make Value.Candidate.max_replacement_bytes 'x') |> ok in
  assert (Result.is_ok (Value.Batch.create [ dense; dense; dense ]));
  assert (Result.is_error (Value.Batch.create [ dense; dense; dense; dense ]));
  assert (
    Result.is_error
      (candidate (String.make (Value.Candidate.max_replacement_bytes + 1) 'x')));
  List.iter
    [ ""
    ; "a\nb"
    ; "a\000b"
    ; "\255"
    ; String.make (Value.Candidate.max_label_bytes + 1) 'x'
    ]
    ~f:(fun label -> assert (Result.is_error (candidate ~label "abc")));
  let described = candidate ~detail:"cap" "é" |> ok in
  let candidates = Value.Batch.create [ one ] |> ok in
  assert (Option.is_none (Value.Expert.to_described_wire candidates));
  let mixed = Value.Batch.create [ described; one ] |> ok in
  let described_payload = Option.value_exn (Value.Expert.to_described_wire mixed) in
  List.iter
    [ ""
    ; "a\nb"
    ; "a\000b"
    ; "\255"
    ; String.make (Value.Candidate.max_detail_bytes + 1) 'x'
    ]
    ~f:(fun detail -> assert (Result.is_error (candidate ~detail "abc")));
  let replacement = String.make 16_368 'x' in
  let dense_plain = candidate replacement |> ok in
  let dense_described =
    candidate ~detail:(String.make Value.Candidate.max_detail_bytes 'd') replacement |> ok
  in
  assert (Result.is_ok (Value.Batch.create (List.init 4 ~f:(fun _ -> dense_plain))));
  assert (Result.is_error (Value.Batch.create (List.init 4 ~f:(fun _ -> dense_described))));
  let send request =
    Bridge.Message.encode (Editor_document (3L, Assistance (document, request))) |> ok
  in
  assert (
    String.equal
      (send (Present_completion (2L, 9L, Value.Expert.to_wire candidates)))
      "\x18\x03\x0b\x03doc\x02\x07\x02\x09\x01\x02\xce\xbb\x03\x04\x02\xc3\xa9\x05\x03");
  assert (
    String.equal
      (send (Present_described_completion (2L, 9L, described_payload)))
      "\x18\x03\x0b\x03doc\x02\x0c\x02\x09\x02\x02\xce\xbb\x03\x04\x02\xc3\xa9\x05\x03\x01\x03cap\x02\xce\xbb\x03\x04\x02\xc3\xa9\x05\x03\x00");
  assert (
    String.equal
      (send (Present_completion_with_editor_strip (2L, 9L, described_payload)))
      "\x18\x03\x0b\x03doc\x02\x0d\x02\x09\x02\x02\xce\xbb\x03\x04\x02\xc3\xa9\x05\x03\x01\x03cap\x02\xce\xbb\x03\x04\x02\xc3\xa9\x05\x03\x00");
  assert (
    Result.is_error
      (Bridge.Message.encode
         (Editor_document
            (3L, Assistance (document, Present_completion_with_editor_strip (2L, 9L, []))))));
  let appearance : Bridge.Editor_document.Assistance.Completion_appearance.t =
    { choice =
        { popup_width = 330.
        ; row_height = 26.
        ; max_visible_rows = 6L
        ; empty_label = "None"
        ; popup_style = []
        ; option_style = []
        ; empty_style = []
        }
    ; label = "Completions"
    ; inset = 7.
    ; max_height = 180.
    ; heading_style = []
    ; detail_style = []
    ; heading_icon = Some (Gpuio_protocol.Resource_id.create ~slot:4L ~generation:7L |> ok)
    }
  in
  let styled appearance : Bridge.Editor_document.Assistance.Request.t =
    Present_styled_completion
      (2L, 9L, Caret_or_editor_strip, appearance, List.take described_payload 1)
  in
  assert (
    String.equal
      (send (styled appearance))
      "\x18\x03\x0b\x03doc\x02\x0e\x02\x09\x01\x00\x00\x00\x00\x00\xa0t@\x00\x00\x00\x00\x00\x00:@\x06\x04None\x00\x00\x00\x0bCompletions\x00\x00\x00\x00\x00\x00\x1c@\x00\x00\x00\x00\x00\x80f@\x00\x00\x01\x04\x07\x01\x02\xce\xbb\x03\x04\x02\xc3\xa9\x05\x03\x01\x03cap");
  let invalid =
    [ { appearance with max_height = 68. }
    ; { appearance with heading_style = [ Fields [ Foreground (Token 1L) ] ] }
    ; { appearance with detail_style = [ Fields [ Foreground (Rgba (-1L)) ] ] }
    ]
  in
  List.iter invalid ~f:(fun appearance ->
    assert (
      Result.is_error
        (Bridge.Message.encode
           (Editor_document (3L, Assistance (document, styled appearance))))));
  assert (
    String.equal
      (send (Dismiss_completion (2L, 9L)))
      "\x18\x03\x0b\x03doc\x02\x08\x02\x09");
  [%expect {| |}]
;;

let%expect_test
    "passive information is bounded and active parameters name valid label spans"
  =
  let module Info = Gpuio.Editor_information in
  let module Bridge = Gpuio_protocol.Wire in
  let parameter ~start ~stop =
    Info.Parameter.create ~byte_start:start ~byte_end:stop |> ok
  in
  let signature ?documentation parameters =
    Info.Signature.create ~label:"x(é)" ~parameters ?documentation ()
  in
  let whole = parameter ~start:2 ~stop:4 in
  let first = signature [ whole ] |> ok in
  assert (Result.is_error (signature [ parameter ~start:2 ~stop:3 ]));
  assert (Result.is_error (signature [ whole; whole ]));
  let offer ?active_parameter signature_index signatures =
    Info.Signatures.create
      ~signatures
      ~active_signature:signature_index
      ?active_parameter
      ()
  in
  assert (Result.is_ok (offer ~active_parameter:0 0 [ first ]));
  assert (Result.is_error (offer ~active_parameter:1 0 [ first ]));
  assert (Result.is_error (offer (-1) [ first ]));
  assert (Result.is_error (offer 0 []));
  assert (Result.is_error (offer 0 (List.init 9 ~f:(fun _ -> first))));
  let documentation = String.make Info.Signature.max_documentation_bytes 'd' in
  let dense = signature ~documentation [ whole ] |> ok in
  assert (Result.is_error (offer 0 (List.init 8 ~f:(fun _ -> dense))));
  assert (Result.is_error (Info.Hover.create ~text:"in\000valid"));
  assert (
    Result.is_error
      (Info.Hover.create ~text:(String.make (Info.Hover.max_text_bytes + 1) 'h')));
  let range : Wire.Assistance.Range.t = { start = 3L; end_ = 4L } in
  let info = Info.Hover.create ~text:"λ" |> ok in
  let send request =
    Bridge.Message.encode (Editor_document (3L, Assistance (document, request))) |> ok
  in
  assert (
    String.equal
      (send (Present_information (2L, 9L, Some range, Info.Expert.to_wire (Hover info))))
      "\x18\x03\x0b\x03doc\x02\x09\x02\x09\x01\x03\x04\x00\x02\xce\xbb");
  let module Text = Gpuio.Text_content in
  let span ~start_byte ~end_byte =
    let foreground =
      Gpuio.Color.rgba ~red:0x11 ~green:0x22 ~blue:0x33 ~alpha:0x44 |> ok
    in
    Text.Span.create ~start_byte ~end_byte ~foreground |> ok
  in
  let styled content = Info.Hover.create_styled content ~theme:Gpuio.Theme.default in
  let hover =
    Text.create "λ" ~spans:[ span ~start_byte:0 ~end_byte:2 ] |> ok |> styled |> ok
  in
  assert (
    String.equal
      (send (Present_information (2L, 9L, Some range, Info.Expert.to_wire (Hover hover))))
      "\x18\x03\x0b\x03doc\x02\x09\x02\x09\x01\x03\x04\x02\x02\xce\xbb\x01\x00\x02\xfd\x44\x33\x22\x11");
  let whole = span ~start_byte:0 ~end_byte:2 in
  assert (Result.is_error (Text.create "\xff"));
  assert (Result.is_error (Text.create "λ" ~spans:[ span ~start_byte:1 ~end_byte:2 ]));
  assert (Result.is_error (Text.create "λ" ~spans:[ whole; whole ]));
  let full = String.make Info.Hover.max_styled_text_bytes 'h' in
  assert (Result.is_error (Info.Hover.create ~text:full));
  assert (Result.is_ok (Text.create full |> ok |> styled));
  List.iter
    [ ""; "in\000valid"; full ^ "h" ]
    ~f:(fun text -> assert (Result.is_error (Text.create text |> ok |> styled)));
  let too_many = Info.Hover.max_spans + 1 in
  let spans = List.init too_many ~f:(fun i -> span ~start_byte:i ~end_byte:(i + 1)) in
  assert (Result.is_error (Text.create (String.make too_many 'h') ~spans |> ok |> styled));
  assert (String.equal (send Trigger_at_pointer) "\x18\x03\x0b\x03doc\x02\x0b");
  [%expect {| |}]
;;

let%expect_test
    "source navigation has opaque typed identities and bounded ordered choices"
  =
  let module Navigation = Gpuio.Editor_navigation in
  let first = Navigation.Source_id.of_string "backend-symbol-λ" |> ok in
  let second = Navigation.Source_id.of_string "backend-symbol-other" |> ok in
  let same = Navigation.Source_id.of_string "backend-symbol-λ" |> ok in
  assert (Navigation.Source_id.equal first same);
  assert (not (Navigation.Source_id.equal first second));
  assert (Result.is_error (Navigation.Source_id.of_string ""));
  assert (Result.is_error (Navigation.Source_id.of_string "bad\000identity"));
  let symbol = Gpuio.Editor_assistance.Range.create ~byte_start:2 ~byte_end:15 |> ok in
  let make source = Navigation.Location.create ~source ~range:symbol in
  let choices items = Navigation.Choices.create ~kind:Definition items in
  let ordered = choices [ make second; make first ] |> ok |> Navigation.Choices.items in
  let selected choice = Navigation.Choice.location choice |> Navigation.Location.source in
  assert (
    List.equal Navigation.Source_id.equal (List.map ordered ~f:selected) [ second; first ]);
  assert (
    List.for_all ordered ~f:(fun choice ->
      Navigation.Kind.equal (Navigation.Choice.kind choice) Definition));
  assert (List.is_empty (choices [] |> ok |> Navigation.Choices.items));
  let maximum = Navigation.Choices.max_locations in
  assert (Result.is_ok (choices (List.init maximum ~f:(fun _ -> make first))));
  assert (Result.is_error (choices (List.init (maximum + 1) ~f:(fun _ -> make first))));
  [%expect {| |}]
;;
