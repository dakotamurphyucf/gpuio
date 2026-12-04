use binprot::BinProtWrite;
use gpuio_protocol::editor_document::*;
use gpuio_protocol::v1::{EditorSelection, Event, MAX_MESSAGE_BYTES, MAX_TEXT_BYTES, Message, Op};
use gpuio_protocol::{DecodeError, NodeId, WindowId, decode};

fn bytes(value: &impl BinProtWrite) -> Vec<u8> {
    let mut bytes = vec![];
    value.binprot_write(&mut bytes).unwrap();
    bytes
}

#[test]
fn document_values_match_paired_fixtures() {
    let document = Handle {
        id: "doc".into(),
        incarnation: 2,
    };
    let guard = Guard {
        document: document.clone(),
        revision: 7,
        checkpoint: 3,
    };
    let mut actual = vec![bytes(&Request::Reload(
        guard.clone(),
        ReloadPolicy::DiscardLocal,
        "λ".into(),
        "v2".into(),
    ))];
    actual.extend(
        [
            SaveOutcome::Persisted("v2".into()),
            SaveOutcome::Conflict,
            SaveOutcome::Failed,
        ]
        .into_iter()
        .map(|outcome| bytes(&Request::AcknowledgeSave(document.clone(), 9, outcome))),
    );
    actual.extend(
        [
            SaveAcknowledgement::SavedCurrent,
            SaveAcknowledgement::SavedEarlier,
            SaveAcknowledgement::ConflictRecorded,
            SaveAcknowledgement::FailureRecorded,
        ]
        .into_iter()
        .map(|acknowledgement| bytes(&Response::SaveAcknowledged(acknowledgement))),
    );
    actual.push(bytes(&Response::Snapshot(Snapshot {
        guard,
        text: "aλ".into(),
        selection: EditorSelection { anchor: 3, head: 1 },
        composition: None,
        status: Status::Dirty,
        backing: Backing::Version("v1".into()),
        attachment: None,
    })));
    let target = Target {
        document: document.clone(),
        attachment: Attachment {
            window: WindowId::from_parts(0, 1).unwrap(),
            node: NodeId::from_parts(1, 2).unwrap(),
        },
        revision: 7,
    };
    actual.extend([
        bytes(&Request::Edit(
            target.clone(),
            vec![
                Edit {
                    start: 0,
                    end: 1,
                    replacement: "λ".into(),
                },
                Edit {
                    start: 3,
                    end: 3,
                    replacement: "!".into(),
                },
            ],
            EditorSelection { anchor: 4, head: 2 },
        )),
        bytes(&Request::Navigate(
            target.clone(),
            Navigation::Reveal,
            EditorSelection { anchor: 3, head: 1 },
        )),
    ]);
    actual.extend(
        [
            Error::StaleRevision,
            Error::InvalidRange,
            Error::InvalidSelection,
            Error::NotEditable,
            Error::ViewHidden,
        ]
        .into_iter()
        .map(|error| bytes(&Response::Failed(error))),
    );
    actual.extend([
        bytes(&Request::AwaitChanges(document, 7)),
        bytes(&Request::CancelChanges),
        bytes(&Response::RevisionAdvanced(8)),
        bytes(&Response::ResnapshotRequired),
        bytes(&Response::ChangesCancelled),
        bytes(&Request::SetHighlights(
            target.clone(),
            HighlightLayer::Semantic,
            vec![HighlightSpan {
                start: 2,
                end: 4,
                foreground: 0x11_22_33,
            }],
        )),
        bytes(&Request::SetHighlights(
            target,
            HighlightLayer::Lexical,
            vec![],
        )),
        bytes(&Response::HighlightsSet),
    ]);
    let expected = include_str!("../../../test/fixtures/editor-document-values.hex")
        .lines()
        .map(|line| {
            line.as_bytes()
                .chunks_exact(2)
                .map(|pair| u8::from_str_radix(std::str::from_utf8(pair).unwrap(), 16).unwrap())
                .collect()
        })
        .collect::<Vec<Vec<u8>>>();
    assert_eq!(actual, expected);
}

#[test]
fn largest_document_values_allow_envelope_headroom() {
    let document = Handle {
        id: "i".repeat(MAX_IDENTITY_BYTES),
        incarnation: i64::MAX,
    };
    let backing = "b".repeat(MAX_IDENTITY_BYTES);
    let text = "x".repeat(MAX_TEXT_BYTES);
    let guard = Guard {
        document: document.clone(),
        revision: i64::MAX,
        checkpoint: i64::MAX,
    };
    let max_placement_part = i64::from(u32::MAX);
    let snapshot = Snapshot {
        guard: guard.clone(),
        text: text.clone(),
        selection: EditorSelection {
            anchor: MAX_TEXT_BYTES as i64,
            head: MAX_TEXT_BYTES as i64 - 1,
        },
        composition: Some(EditorSelection {
            anchor: MAX_TEXT_BYTES as i64 - 2,
            head: MAX_TEXT_BYTES as i64,
        }),
        status: Status::Composing,
        backing: Backing::Version(backing.clone()),
        attachment: Some(Attachment {
            window: WindowId::from_parts(max_placement_part, max_placement_part).unwrap(),
            node: NodeId::from_parts(max_placement_part, max_placement_part).unwrap(),
        }),
    };
    let snapshot_response = Response::Snapshot(snapshot);
    let open = Request::Open(
        document.id.clone(),
        text.clone(),
        Backing::Version(backing.clone()),
    );
    let seeded_open = Request::OpenWithLexical(
        document.id,
        text.clone(),
        Backing::Version(backing.clone()),
        (0..MAX_HIGHLIGHT_SPANS)
            .map(|index| HighlightSpan {
                start: (MAX_TEXT_BYTES - MAX_HIGHLIGHT_SPANS + index) as i64,
                end: (MAX_TEXT_BYTES - MAX_HIGHLIGHT_SPANS + index + 1) as i64,
                foreground: 0xff_ffff,
            })
            .collect(),
    );
    let lengths = [
        bytes(&open).len(),
        bytes(&seeded_open).len(),
        bytes(&Request::Reload(
            guard.clone(),
            ReloadPolicy::DiscardLocal,
            text.clone(),
            backing.clone(),
        ))
        .len(),
        bytes(&snapshot_response).len(),
        bytes(&Response::SavePrepared(Save {
            guard,
            sequence: i64::MAX,
            text,
            backing: Backing::Version(backing),
        }))
        .len(),
    ];
    assert_eq!(lengths, [262_669, 324_112, 262_696, 262_755, 262_705]);
    for length in lengths {
        assert!(length >= MAX_TEXT_BYTES);
        // Allow outer opcode, correlation and batch metadata.
        assert!(length + 64 <= MAX_MESSAGE_BYTES);
    }
    let message = Message::EditorDocument(i64::MAX, open);
    let encoded = bytes(&message);
    assert!(encoded.len() < MAX_MESSAGE_BYTES);
    assert_eq!(decode(&encoded), Ok(message));
    let seeded_message = Message::EditorDocument(i64::MAX, seeded_open);
    assert_eq!(decode(&bytes(&seeded_message)), Ok(seeded_message));
    let one = Event::EditorDocumentResponse(i64::MAX, snapshot_response);
    let mut batch = vec![one.clone(), one.clone(), one.clone()];
    assert!(bytes(&batch).len() < MAX_MESSAGE_BYTES);
    batch.push(one);
    assert!(bytes(&batch).len() > MAX_MESSAGE_BYTES);
}

#[test]
fn document_envelopes_preserve_tags_and_validate_untrusted_input() {
    let handle = Handle {
        id: "f".into(),
        incarnation: 1,
    };
    let read = Message::EditorDocument(3, Request::Read(handle.clone()));
    assert_eq!(bytes(&read), [24, 3, 1, 1, b'f', 1]);
    assert_eq!(decode(&bytes(&read)), Ok(read));
    assert_eq!(
        bytes(&vec![Event::EditorDocumentResponse(
            3,
            Response::SaveAcknowledged(SaveAcknowledgement::SavedEarlier),
        )]),
        [1, 82, 3, 3, 1]
    );
    assert_eq!(
        bytes(&vec![Event::EditorDocumentMountRejected(
            WindowId::from_parts(0, 1).unwrap(),
            3,
            handle.clone(),
            MountError::AlreadyMounted,
        )]),
        [1, 83, 0, 1, 3, 1, b'f', 1, 0]
    );
    let node = NodeId::from_parts(1, 2).unwrap();
    assert_eq!(
        bytes(&Op::SetEditorDocument(node, handle.clone())),
        [129, 1, 2, 1, b'f', 1]
    );

    for message in [
        Message::EditorDocument(0, Request::Read(handle.clone())),
        Message::EditorDocument(
            1,
            Request::Read(Handle {
                incarnation: 0,
                ..handle.clone()
            }),
        ),
        Message::EditorDocument(
            1,
            Request::Read(Handle {
                id: "".into(),
                ..handle.clone()
            }),
        ),
        Message::EditorDocument(
            1,
            Request::AcknowledgeSave(handle.clone(), 0, SaveOutcome::Failed),
        ),
        Message::EditorDocument(
            1,
            Request::Open("f".into(), "bad\0text".into(), Backing::Unbacked),
        ),
        Message::EditorDocument(
            1,
            Request::Close(
                Guard {
                    document: handle.clone(),
                    revision: -1,
                    checkpoint: 0,
                },
                ClosePolicy::Discard,
            ),
        ),
    ] {
        assert_eq!(decode(&bytes(&message)), Err(DecodeError::Malformed));
    }
    for request in [
        Request::Open(
            "x".repeat(MAX_IDENTITY_BYTES + 1),
            "".into(),
            Backing::Unbacked,
        ),
        Request::Open(
            "x".into(),
            "a".repeat(MAX_TEXT_BYTES + 1),
            Backing::Unbacked,
        ),
        Request::AcknowledgeSave(
            handle,
            1,
            SaveOutcome::Persisted("v".repeat(MAX_IDENTITY_BYTES + 1)),
        ),
    ] {
        assert_eq!(
            decode(&bytes(&Message::EditorDocument(1, request))),
            Err(DecodeError::LimitExceeded)
        );
    }
    assert_eq!(decode(&[24, 3, 6]), Err(DecodeError::Malformed));
    assert_eq!(decode(&[24, 3, 1, 1, b'f']), Err(DecodeError::Malformed));
    assert_eq!(
        decode(&[24, 3, 1, 1, b'f', 1, 0]),
        Err(DecodeError::Malformed)
    );
}

#[test]
fn edit_decode_bounds_the_batch_before_dispatch() {
    let target = Target {
        document: Handle {
            id: "f".into(),
            incarnation: 1,
        },
        attachment: Attachment {
            window: WindowId::from_parts(0, 1).unwrap(),
            node: NodeId::from_parts(1, 2).unwrap(),
        },
        revision: 7,
    };
    let edit = |start, end, replacement: &str| Edit {
        start,
        end,
        replacement: replacement.into(),
    };
    let selection = EditorSelection { anchor: 0, head: 0 };
    let message =
        |edits| Message::EditorDocument(3, Request::Edit(target.clone(), edits, selection.clone()));
    let maximum = message(
        (0..MAX_EDITS)
            .map(|index| {
                edit(
                    index as i64,
                    index as i64,
                    &"x".repeat(MAX_TEXT_BYTES / MAX_EDITS),
                )
            })
            .collect(),
    );
    let encoded = bytes(&maximum);
    assert!(encoded.len() + 64 < MAX_MESSAGE_BYTES);
    assert_eq!(decode(&encoded), Ok(maximum));
    for edits in [
        vec![],
        vec![edit(1, 2, "ok"), edit(1, 1, "!")],
        vec![edit(0, 2, "ok"), edit(1, 3, "!")],
        vec![edit(0, 0, "bad\0text")],
        vec![edit(-1, 0, "!")],
    ] {
        assert_eq!(decode(&bytes(&message(edits))), Err(DecodeError::Malformed));
    }
    for edits in [
        vec![edit(0, 0, "x"); MAX_EDITS + 1],
        vec![edit(0, 0, &"x".repeat(MAX_TEXT_BYTES)), edit(1, 1, "!")],
    ] {
        assert_eq!(
            decode(&bytes(&message(edits))),
            Err(DecodeError::LimitExceeded)
        );
    }
    let invalid = Message::EditorDocument(
        3,
        Request::Navigate(
            Target {
                revision: -1,
                ..target
            },
            Navigation::Reveal,
            selection,
        ),
    );
    assert_eq!(decode(&bytes(&invalid)), Err(DecodeError::Malformed));
}

#[test]
fn change_wait_decoding_checks_handle_correlation_and_revision() {
    let handle = Handle {
        id: "doc".into(),
        incarnation: 2,
    };
    for after in [0, 7, i64::MAX] {
        let wait = Message::EditorDocument(3, Request::AwaitChanges(handle.clone(), after));
        assert_eq!(decode(&bytes(&wait)), Ok(wait));
    }
    let wait = Message::EditorDocument(3, Request::AwaitChanges(handle, -1));
    assert_eq!(decode(&bytes(&wait)), Err(DecodeError::Malformed));
    let cancel = Message::EditorDocument(3, Request::CancelChanges);
    assert_eq!(bytes(&cancel), [24, 3, 9]);
    assert_eq!(decode(&bytes(&cancel)), Ok(cancel));
    assert_eq!(decode(&[24, 0, 9]), Err(DecodeError::Malformed));
    assert_eq!(decode(&[24, 3, 9, 0]), Err(DecodeError::Malformed));
}

#[test]
fn highlight_requests_are_bounded_and_validate_wire_fields() {
    let target = Target {
        document: Handle {
            id: "doc".into(),
            incarnation: 2,
        },
        attachment: Attachment {
            window: WindowId::from_parts(0, 1).unwrap(),
            node: NodeId::from_parts(1, 2).unwrap(),
        },
        revision: 7,
    };
    let span = |start, end, foreground| HighlightSpan {
        start,
        end,
        foreground,
    };
    let message = |spans| {
        Message::EditorDocument(
            3,
            Request::SetHighlights(target.clone(), HighlightLayer::Lexical, spans),
        )
    };
    let valid = message(
        (0..MAX_HIGHLIGHT_SPANS as i64)
            .map(|i| span(i, i + 1, 0xff_ffff))
            .collect(),
    );
    let encoded = bytes(&valid);
    assert!(encoded.len() < MAX_MESSAGE_BYTES);
    assert_eq!(decode(&encoded), Ok(valid));
    assert_eq!(
        decode(&bytes(&message(vec![
            span(0, 1, 0);
            MAX_HIGHLIGHT_SPANS + 1
        ]))),
        Err(DecodeError::LimitExceeded)
    );

    for spans in [
        vec![span(-1, 1, 0)],
        vec![span(1, 1, 0)],
        vec![span(1, MAX_TEXT_BYTES as i64 + 1, 0)],
        vec![span(0, 4, 0), span(3, 5, 0)],
        vec![span(0, 1, 0x100_0000)],
        vec![span(0, 1, -1)],
    ] {
        assert_eq!(decode(&bytes(&message(spans))), Err(DecodeError::Malformed));
    }
    let clear = message(vec![]);
    let mut encoded = bytes(&clear);
    assert_eq!(decode(&encoded), Ok(clear));
    let layer = encoded.len() - 2;
    encoded[layer] = 2;
    assert_eq!(decode(&encoded), Err(DecodeError::Malformed));
}

#[test]
fn opening_with_initial_lexical_uses_the_paired_wire_shape() {
    let open = |spans| {
        Message::EditorDocument(
            3,
            Request::OpenWithLexical("doc".into(), "aλ\r\n".into(), Backing::Unbacked, spans),
        )
    };
    let span = HighlightSpan {
        start: 1,
        end: 3,
        foreground: 7,
    };
    let request = open(vec![span]);
    let encoded = b"\x18\x03\x0d\x03doc\x05a\xce\xbb\r\n\x00\x01\x01\x03\x07";
    assert_eq!(bytes(&request).as_slice(), encoded);
    assert_eq!(decode(encoded), Ok(request));
    assert_eq!(
        decode(&bytes(&open(vec![span; MAX_HIGHLIGHT_SPANS + 1]))),
        Err(DecodeError::LimitExceeded),
    );
}

#[test]
fn assistance_matches_ocaml_and_checks_bounds_before_dispatch() {
    use assistance::{Mode, Range, Reply, Request as Command};
    use gpuio_protocol::editor_assistance as assistance;
    let handle = Handle {
        id: "doc".into(),
        incarnation: 2,
    };
    let message = |action| Message::EditorDocument(3, Request::Assistance(handle.clone(), action));
    let reply = Reply {
        text: "λ".into(),
        ranges: vec![Range { start: 3, end: 5 }],
    };
    let valid = message(Command::Resolve(2, 9, reply.clone()));
    assert_eq!(
        bytes(&valid),
        b"\x18\x03\x0b\x03doc\x02\x05\x02\x09\x02\xce\xbb\x01\x03\x05"
    );
    assert_eq!(decode(&bytes(&valid)), Ok(valid));
    let event = Event::EditorDocumentResponse(
        3,
        Response::Assistance(assistance::Response::Observed(assistance::Observation {
            request_id: 9,
            view_generation: 2,
            caller_generation: Some(6),
            context: assistance::Context {
                revision: 7,
                selection: EditorSelection { anchor: 3, head: 1 },
                composition: None,
                focused: true,
                available: true,
            },
            trigger: assistance::Trigger::SelectionChanged,
        })),
    );
    assert_eq!(
        bytes(&vec![event]),
        b"\x01\x52\x03\x0b\x01\x09\x02\x01\x06\x07\x03\x01\x00\x01\x01\x02"
    );
    for invalid in [
        message(Command::Configure(Mode::Enabled(Some(-1)))),
        message(Command::Cancel(0, 9)),
        message(Command::Resolve(2, 0, reply.clone())),
        message(Command::Resolve(
            2,
            9,
            Reply {
                text: "\0".into(),
                ranges: vec![],
            },
        )),
        message(Command::Resolve(
            2,
            9,
            Reply {
                text: String::new(),
                ranges: vec![Range { start: 3, end: 2 }],
            },
        )),
    ] {
        assert_eq!(decode(&bytes(&invalid)), Err(DecodeError::Malformed));
    }
    for too_large in [
        Reply {
            text: "x".repeat(assistance::MAX_REPLY_BYTES + 1),
            ranges: vec![],
        },
        Reply {
            text: String::new(),
            ranges: vec![Range { start: 0, end: 1 }; assistance::MAX_REPLY_RANGES + 1],
        },
    ] {
        assert_eq!(
            decode(&bytes(&message(Command::Resolve(2, 9, too_large)))),
            Err(DecodeError::LimitExceeded)
        );
    }
}

#[test]
fn visible_anchor_frames_are_bounded_and_match_ocaml() {
    use gpuio_protocol::{
        editor_anchor::{
            self as anchor, Observation, Query, Request as Command, Scope, Unavailable,
        },
        editor_assistance::Range,
        editor_geometry::Snapshot,
    };
    let handle = Handle {
        id: "doc".into(),
        incarnation: 2,
    };
    let message = |action| Message::EditorDocument(3, Request::Anchor(handle.clone(), action));
    let caret = Query {
        scope: Scope::Assistance(2, 7),
        target: anchor::Target::Caret,
    };
    let request = message(Command::Read(caret));
    assert_eq!(
        bytes(&request),
        b"\x18\x03\x0c\x03doc\x02\x00\x01\x02\x07\x00"
    );
    assert_eq!(decode(&bytes(&request)), Ok(request));
    let range = Query {
        target: anchor::Target::Range(Range { start: 3, end: 5 }),
        ..caret
    };
    let await_clip = message(Command::AwaitChange(
        range,
        Observation::Unavailable(Unavailable::Clipped),
    ));
    assert_eq!(
        bytes(&await_clip),
        b"\x18\x03\x0c\x03doc\x02\x01\x01\x02\x07\x01\x03\x05\x01\x05"
    );
    assert_eq!(decode(&bytes(&await_clip)), Ok(await_clip));

    let offset = Range { start: 3, end: 3 };
    let geometry = Snapshot {
        revision: 7,
        x: 12.,
        y: 36.,
        width: 0.,
        height: 16.,
    };
    let visible = Observation::Visible(offset, geometry);
    let event =
        Event::EditorDocumentResponse(3, Response::Anchor(anchor::Response::Observed(visible)));
    let mut expected = b"\x01\x52\x03\x0c\x00\x00\x03\x03\x07".to_vec();
    for number in [12., 36., 0., 16.] as [f64; 4] {
        expected.extend_from_slice(&number.to_le_bytes());
    }
    assert_eq!(bytes(&vec![event]), expected);
    for invalid in [
        message(Command::Read(Query {
            scope: Scope::Assistance(0, 7),
            ..caret
        })),
        message(Command::Read(Query {
            target: anchor::Target::Range(Range { start: 4, end: 3 }),
            ..caret
        })),
        message(Command::AwaitChange(range, visible)),
        message(Command::AwaitChange(
            caret,
            Observation::Visible(
                offset,
                Snapshot {
                    height: f64::NAN,
                    ..geometry
                },
            ),
        )),
        message(Command::AwaitChange(
            caret,
            Observation::Visible(
                offset,
                Snapshot {
                    width: 4.,
                    ..geometry
                },
            ),
        )),
        message(Command::AwaitChange(
            caret,
            Observation::Visible(
                offset,
                Snapshot {
                    revision: 8,
                    ..geometry
                },
            ),
        )),
    ] {
        assert_eq!(decode(&bytes(&invalid)), Err(DecodeError::Malformed));
    }
}

#[test]
fn bounded_diagnostic_batch_and_exact_detail_match_ocaml() {
    use gpuio_protocol::{
        editor_anchor::{self as anchor, Query, Scope, Target},
        editor_assistance::{self as assistance, Range},
        editor_diagnostic::{Entry, MAX_ENTRIES, MAX_MESSAGE_BYTES, Severity},
    };
    let handle = Handle {
        id: "doc".into(),
        incarnation: 2,
    };
    let publish = |entries| {
        Message::EditorDocument(
            3,
            Request::Assistance(
                handle.clone(),
                assistance::Request::PublishDiagnostics(2, 9, entries),
            ),
        )
    };
    let entry = Entry {
        severity: Severity::Error,
        range: Range { start: 3, end: 3 },
        message: "λ".into(),
    };
    let request = publish(vec![entry.clone()]);
    assert_eq!(
        bytes(&request),
        b"\x18\x03\x0b\x03doc\x02\x06\x02\x09\x01\x03\x03\x03\x02\xce\xbb"
    );
    assert_eq!(decode(&bytes(&request)), Ok(request));
    let clear = publish(vec![]);
    assert_eq!(decode(&bytes(&clear)), Ok(clear));
    let detail = |index| {
        Message::EditorDocument(
            3,
            Request::Anchor(
                handle.clone(),
                anchor::Request::Read(Query {
                    scope: Scope::Assistance(2, 7),
                    target: Target::Diagnostic(9, index, entry.range),
                }),
            ),
        )
    };
    let exact = detail(0);
    assert_eq!(
        bytes(&exact),
        b"\x18\x03\x0c\x03doc\x02\x00\x01\x02\x07\x02\x09\x00\x03\x03"
    );
    assert_eq!(decode(&bytes(&exact)), Ok(exact));
    assert_eq!(decode(&bytes(&detail(256))), Err(DecodeError::Malformed));
    let dense = Entry {
        message: "x".repeat(MAX_MESSAGE_BYTES),
        ..entry.clone()
    };
    for oversized in [
        publish(vec![entry.clone(); MAX_ENTRIES + 1]),
        publish(vec![dense.clone(); 33]),
        publish(vec![Entry {
            message: "x".repeat(MAX_MESSAGE_BYTES + 1),
            ..entry.clone()
        }]),
    ] {
        assert_eq!(decode(&bytes(&oversized)), Err(DecodeError::LimitExceeded));
    }
    for message in ["", "bad\0message"] {
        let invalid = Entry {
            message: message.into(),
            ..entry.clone()
        };
        assert_eq!(
            decode(&bytes(&publish(vec![invalid]))),
            Err(DecodeError::Malformed)
        );
    }
}

#[test]
fn completion_appearance_has_paired_bounded_encoding() {
    use gpuio_protocol::{
        ResourceId,
        editor_assistance::Request as Assistance,
        editor_completion::{Appearance, Candidate, DescribedCandidate, Placement},
        v1::{ChoiceAppearance, Color, Field, Style},
    };
    let handle = Handle {
        id: "doc".into(),
        incarnation: 2,
    };
    let appearance = Appearance {
        choice: ChoiceAppearance {
            popup_width: 330.,
            row_height: 26.,
            max_visible_rows: 6,
            empty_label: "None".into(),
            ..Default::default()
        },
        label: "Completions".into(),
        inset: 7.,
        max_height: 180.,
        heading_style: vec![],
        detail_style: vec![],
        heading_icon: ResourceId::from_parts(4, 7),
    };
    let candidate = DescribedCandidate {
        candidate: Candidate {
            label: "λ".into(),
            edit: Edit {
                start: 3,
                end: 4,
                replacement: "é".into(),
            },
            selection: EditorSelection { anchor: 5, head: 3 },
        },
        detail: Some("cap".into()),
    };
    let send = |appearance| {
        Message::EditorDocument(
            3,
            Request::Assistance(
                handle.clone(),
                Assistance::PresentStyledCompletion(
                    2,
                    9,
                    Placement::CaretOrEditorStrip,
                    appearance,
                    vec![candidate.clone()],
                ),
            ),
        )
    };
    let valid = send(appearance.clone());
    assert_eq!(bytes(&valid), b"\x18\x03\x0b\x03doc\x02\x0e\x02\x09\x01\x00\x00\x00\x00\x00\xa0t@\x00\x00\x00\x00\x00\x00:@\x06\x04None\x00\x00\x00\x0bCompletions\x00\x00\x00\x00\x00\x00\x1c@\x00\x00\x00\x00\x00\x80f@\x00\x00\x01\x04\x07\x01\x02\xce\xbb\x03\x04\x02\xc3\xa9\x05\x03\x01\x03cap");
    assert_eq!(decode(&bytes(&valid)), Ok(valid));

    for invalid in [
        Appearance {
            max_height: 68.,
            ..appearance.clone()
        },
        Appearance {
            label: "bad\ntitle".into(),
            ..appearance.clone()
        },
        Appearance {
            heading_style: vec![Style::Fields(vec![Field::FontSize(13.)])],
            ..appearance.clone()
        },
        Appearance {
            detail_style: vec![Style::State(1, vec![Field::FontSize(11.)])],
            ..appearance.clone()
        },
        Appearance {
            heading_style: vec![Style::Fields(vec![Field::Foreground(Color::Token(1))])],
            ..appearance.clone()
        },
        Appearance {
            detail_style: vec![Style::Fields(vec![Field::Foreground(Color::Rgba(-1))])],
            ..appearance.clone()
        },
    ] {
        assert_eq!(decode(&bytes(&send(invalid))), Err(DecodeError::Malformed));
    }
}

#[test]
fn bounded_completion_and_its_exact_dismissal_match_ocaml() {
    use gpuio_protocol::{
        editor_assistance::Request as Assistance,
        editor_completion::{
            Candidate, DescribedCandidate, MAX_CANDIDATES, MAX_DETAIL_BYTES, MAX_LABEL_BYTES,
            MAX_REPLACEMENT_BYTES,
        },
    };
    let handle = Handle {
        id: "doc".into(),
        incarnation: 2,
    };
    let send = |request| Message::EditorDocument(3, Request::Assistance(handle.clone(), request));
    let publish = |candidates| send(Assistance::PresentCompletion(2, 9, candidates));
    let candidate = Candidate {
        label: "λ".into(),
        edit: Edit {
            start: 3,
            end: 4,
            replacement: "é".into(),
        },
        selection: EditorSelection { anchor: 5, head: 3 },
    };
    let present = publish(vec![candidate.clone()]);
    assert_eq!(
        bytes(&present),
        b"\x18\x03\x0b\x03doc\x02\x07\x02\x09\x01\x02\xce\xbb\x03\x04\x02\xc3\xa9\x05\x03"
    );
    assert_eq!(decode(&bytes(&present)), Ok(present));
    let describe = |candidates| send(Assistance::PresentDescribedCompletion(2, 9, candidates));
    let described = DescribedCandidate {
        candidate: candidate.clone(),
        detail: Some("cap".into()),
    };
    let mixed = describe(vec![described.clone(), candidate.clone().into()]);
    assert_eq!(
        bytes(&mixed),
        b"\x18\x03\x0b\x03doc\x02\x0c\x02\x09\x02\x02\xce\xbb\x03\x04\x02\xc3\xa9\x05\x03\x01\x03cap\x02\xce\xbb\x03\x04\x02\xc3\xa9\x05\x03\x00"
    );
    assert_eq!(decode(&bytes(&mixed)), Ok(mixed));
    let strip = |candidates| {
        send(Assistance::PresentCompletionWithEditorStrip(
            2, 9, candidates,
        ))
    };
    let fallback = strip(vec![described.clone(), candidate.clone().into()]);
    assert_eq!(
        bytes(&fallback),
        b"\x18\x03\x0b\x03doc\x02\x0d\x02\x09\x02\x02\xce\xbb\x03\x04\x02\xc3\xa9\x05\x03\x01\x03cap\x02\xce\xbb\x03\x04\x02\xc3\xa9\x05\x03\x00"
    );
    assert_eq!(decode(&bytes(&fallback)), Ok(fallback));
    assert_eq!(decode(&bytes(&strip(vec![]))), Err(DecodeError::Malformed));
    let mut malformed = bytes(&strip(vec![described.clone()]));
    *malformed.last_mut().unwrap() = 0xff;
    assert_eq!(decode(&malformed), Err(DecodeError::Malformed));
    assert_eq!(
        decode(&bytes(&strip(vec![described.clone(); MAX_CANDIDATES + 1]))),
        Err(DecodeError::LimitExceeded)
    );
    for detail in ["", "line\nbreak", "null\0character"] {
        let publish = describe(vec![DescribedCandidate {
            detail: Some(detail.into()),
            ..described.clone()
        }]);
        assert_eq!(decode(&bytes(&publish)), Err(DecodeError::Malformed));
    }
    let invalid_utf8 = bytes(&describe(vec![described.clone()]));
    let mut invalid_utf8 = invalid_utf8;
    *invalid_utf8.last_mut().unwrap() = 0xff;
    assert_eq!(decode(&invalid_utf8), Err(DecodeError::Malformed));
    let oversized_detail = describe(vec![DescribedCandidate {
        detail: Some("x".repeat(MAX_DETAIL_BYTES + 1)),
        ..described.clone()
    }]);
    assert_eq!(
        decode(&bytes(&oversized_detail)),
        Err(DecodeError::LimitExceeded)
    );
    let dense_described = DescribedCandidate {
        candidate: Candidate {
            edit: Edit {
                replacement: "x".repeat(16_368),
                ..candidate.edit.clone()
            },
            ..candidate.clone()
        },
        detail: Some("d".repeat(MAX_DETAIL_BYTES)),
    };
    let dense_plain = publish(vec![dense_described.candidate.clone(); 4]);
    assert_eq!(decode(&bytes(&dense_plain)), Ok(dense_plain));
    assert_eq!(
        decode(&bytes(&describe(vec![dense_described; 4]))),
        Err(DecodeError::LimitExceeded)
    );
    let dismiss = send(Assistance::DismissCompletion(2, 9));
    assert_eq!(bytes(&dismiss), b"\x18\x03\x0b\x03doc\x02\x08\x02\x09");
    assert_eq!(decode(&bytes(&dismiss)), Ok(dismiss));
    let dense = Candidate {
        edit: Edit {
            replacement: "x".repeat(MAX_REPLACEMENT_BYTES),
            ..candidate.edit.clone()
        },
        ..candidate.clone()
    };
    for oversized in [
        publish(vec![candidate.clone(); MAX_CANDIDATES + 1]),
        publish(vec![dense; 4]),
        publish(vec![Candidate {
            label: "x".repeat(MAX_LABEL_BYTES + 1),
            ..candidate.clone()
        }]),
        publish(vec![Candidate {
            edit: Edit {
                replacement: "x".repeat(MAX_REPLACEMENT_BYTES + 1),
                ..candidate.edit.clone()
            },
            ..candidate.clone()
        }]),
    ] {
        assert_eq!(decode(&bytes(&oversized)), Err(DecodeError::LimitExceeded));
    }
    for invalid in [
        publish(vec![]),
        publish(vec![Candidate {
            label: "x\ny".into(),
            ..candidate.clone()
        }]),
        publish(vec![Candidate {
            label: String::new(),
            ..candidate.clone()
        }]),
        publish(vec![Candidate {
            edit: Edit {
                replacement: "a\0b".into(),
                ..candidate.edit.clone()
            },
            ..candidate.clone()
        }]),
        send(Assistance::DismissCompletion(0, 9)),
    ] {
        assert_eq!(decode(&bytes(&invalid)), Err(DecodeError::Malformed));
    }
}

#[test]
fn bounded_information_labels_indices_and_pointer_trigger_match_ocaml() {
    use gpuio_protocol::{
        editor_assistance::{Range, Request as Assistance},
        editor_information::{
            Content, MAX_DOCUMENTATION_BYTES, MAX_HOVER_BYTES, MAX_HOVER_SPANS,
            MAX_STYLED_HOVER_BYTES, Parameter, Signature, Signatures,
        },
        text_content::{Content as StyledText, Span},
    };
    let handle = Handle {
        id: "doc".into(),
        incarnation: 2,
    };
    let send = |request| Message::EditorDocument(3, Request::Assistance(handle.clone(), request));
    let present = |content| {
        send(Assistance::PresentInformation(
            2,
            9,
            Some(Range { start: 3, end: 4 }),
            content,
        ))
    };
    let hover = present(Content::Hover("λ".into()));
    assert_eq!(
        bytes(&hover),
        b"\x18\x03\x0b\x03doc\x02\x09\x02\x09\x01\x03\x04\x00\x02\xce\xbb"
    );
    assert_eq!(decode(&bytes(&hover)), Ok(hover));
    let styled = |text: &str, spans| {
        present(Content::StyledHover(StyledText {
            text: text.into(),
            spans,
        }))
    };
    let color = |start_byte, end_byte| Span {
        start_byte,
        end_byte,
        foreground: 0x11223344,
    };
    let valid_styled = styled("λ", vec![color(0, 2)]);
    assert_eq!(
        bytes(&valid_styled),
        b"\x18\x03\x0b\x03doc\x02\x09\x02\x09\x01\x03\x04\x02\x02\xce\xbb\x01\x00\x02\xfd\x44\x33\x22\x11"
    );
    let styled_frame = bytes(&valid_styled);
    assert_eq!(decode(&styled_frame), Ok(valid_styled));
    let mut invalid_utf8 = styled_frame.clone();
    let scalar = styled_frame
        .windows("λ".len())
        .position(|window| window == "λ".as_bytes())
        .unwrap();
    invalid_utf8[scalar] = 0xff;
    assert_eq!(decode(&invalid_utf8), Err(DecodeError::Malformed));
    for message in [
        styled("", vec![]),
        styled("invalid\0text", vec![]),
        styled("λ", vec![color(1, 2)]),
        styled("λx", vec![color(0, 3), color(2, 3)]),
    ] {
        assert_eq!(decode(&bytes(&message)), Err(DecodeError::Malformed));
    }
    let full = styled(&"h".repeat(MAX_STYLED_HOVER_BYTES), vec![]);
    assert_eq!(decode(&bytes(&full)), Ok(full));
    let too_many = MAX_HOVER_SPANS + 1;
    for message in [
        styled(&"h".repeat(MAX_STYLED_HOVER_BYTES + 1), vec![]),
        styled(
            &"h".repeat(too_many),
            (0..too_many as i64).map(|i| color(i, i + 1)).collect(),
        ),
    ] {
        assert_eq!(decode(&bytes(&message)), Err(DecodeError::LimitExceeded));
    }
    let pointer = send(Assistance::TriggerAtPointer);
    assert_eq!(bytes(&pointer), b"\x18\x03\x0b\x03doc\x02\x0b");
    assert_eq!(decode(&bytes(&pointer)), Ok(pointer));
    let signature = Signature {
        label: "x(é)".into(),
        parameters: vec![Parameter { start: 2, end: 4 }],
        documentation: Some("The exact source parameter.".into()),
    };
    let help = |signatures, active_signature, active_parameter| {
        present(Content::SignatureHelp(Signatures {
            signatures,
            active_signature,
            active_parameter,
        }))
    };
    let valid = help(vec![signature.clone()], 0, Some(0));
    assert_eq!(decode(&bytes(&valid)), Ok(valid));
    let dense = Signature {
        documentation: Some("d".repeat(MAX_DOCUMENTATION_BYTES)),
        ..signature.clone()
    };
    for message in [
        help(vec![dense; 8], 0, Some(0)),
        help(vec![signature.clone(); 9], 0, Some(0)),
        present(Content::Hover("h".repeat(MAX_HOVER_BYTES + 1))),
    ] {
        assert_eq!(decode(&bytes(&message)), Err(DecodeError::LimitExceeded));
    }
    let split = Signature {
        parameters: vec![Parameter { start: 2, end: 3 }],
        ..signature.clone()
    };
    for message in [
        help(vec![signature.clone()], -1, Some(0)),
        help(vec![signature.clone()], 0, Some(1)),
        help(vec![split], 0, Some(0)),
        help(vec![], 0, None),
        present(Content::Hover("invalid\0text".into())),
    ] {
        assert_eq!(decode(&bytes(&message)), Err(DecodeError::Malformed));
    }
}
