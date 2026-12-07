//! The retained-document lifecycle on a real, hidden native GPUI window.
use super::*;
use gpuio_protocol::{HandlerId, editor_document as document};
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};

#[path = "editor_document_assistance_test.rs"]
mod assistance_test;

#[cfg(all(target_os = "macos", feature = "native-image-tests"))]
#[path = "editor_document_highlight_test.rs"]
mod highlight_test;

fn node(slot: i64, generation: i64) -> NodeId {
    NodeId::from_parts(slot, generation).unwrap()
}

fn source(id: NodeId, handle: &document::Handle) -> [Op; 3] {
    [
        Op::Create(
            id,
            Kind::SourceEditor,
            String::new(),
            Some(HandlerId::from_parts(id.slot() as i64, i64::from(id.generation())).unwrap()),
        ),
        Op::SetEditor(
            id,
            EditorConfig {
                label: "Source".into(),
                placeholder: String::new(),
                read_only: false,
                disabled: false,
                submit_on_enter: false,
                auto_focus: false,
                min_rows: 1,
                max_rows: 1,
            },
        ),
        Op::SetEditorDocument(id, handle.clone()),
    ]
}

fn apply(
    session: &SharedSession,
    window: WindowId,
    base: i64,
    operations: Vec<Op>,
) -> Result<crate::tree::Applied, ErrorCode> {
    session.borrow_mut().apply(&Transaction {
        window,
        base,
        revision: base + 1,
        operations,
    })
}

fn request(
    cx: &mut App,
    window: WindowHandle<View>,
    placement: document::Attachment,
    request: document::Request,
) -> Result<document::Response, document::Error> {
    window
        .update(cx, |view, native_window, cx| {
            view.editor_document_request(placement, request, native_window, cx)
        })
        .unwrap()
}

fn read(
    cx: &mut App,
    window: WindowHandle<View>,
    placement: document::Attachment,
    handle: &document::Handle,
) -> document::Snapshot {
    let document::Response::Snapshot(snapshot) = request(
        cx,
        window,
        placement,
        document::Request::Read(handle.clone()),
    )
    .unwrap() else {
        panic!("expected a document snapshot");
    };
    snapshot
}

#[test]
fn retained_document_viewport_restores_both_axes_and_clamps_to_the_new_frame() {
    use gpui::{TestAppContext, VisualTestContext};
    use gpuio_protocol::editor_viewport::{Offset, Snapshot};
    use std::os::unix::net::UnixStream;

    let mut app = TestAppContext::single();
    app.update(gpui_base::init);
    let (_reader, writer) = UnixStream::pair().unwrap();
    let transport = Arc::new(Transport::new(writer.as_raw_fd()).unwrap());
    let session = Rc::new(RefCell::new(Session::default()));
    session.borrow_mut().hello(VERSION, CAPABILITIES).unwrap();
    let id = WindowId::from_parts(0, 1).unwrap();
    session
        .borrow_mut()
        .open(1, id, "Retained viewport", 600., 420.)
        .unwrap();
    let text = format!("{}\n", "Wide source line ".repeat(12)).repeat(100);
    let open = |name: &str| {
        let mut session = session.borrow_mut();
        let available = session.editor_document_available_bytes();
        session
            .editor_documents
            .open(
                name.into(),
                text.clone(),
                document::Backing::Unbacked,
                available,
            )
            .unwrap()
    };
    let original = open("original");
    let other = open("other");
    let (owner, cx) = app.add_window_view(|_, _| View::new(id, session.clone(), transport.clone()));
    let root = node(0, 1);
    let source_node = |generation| node(1, generation);
    let apply_frame = |cx: &mut VisualTestContext, base, operations| {
        let applied = apply(&session, id, base, operations).unwrap();
        cx.update(|window, cx| {
            owner.update(cx, |view, cx| {
                view.update_editors(&applied.dirty, window, cx)
            })
        });
    };
    let mount = |generation, handle: &document::Handle, width, height| {
        let editor = source_node(generation);
        let mut operations = source(editor, handle).to_vec();
        operations.extend([
            Op::SetStyle(
                editor,
                vec![
                    Style::Width(Length::Px(width)),
                    Style::Height(Length::Px(height)),
                ],
            ),
            Op::Splice(root, 0, 0, vec![editor]),
        ]);
        operations
    };
    let unmount = |generation| {
        vec![
            Op::Splice(root, 0, 1, vec![]),
            Op::Remove(source_node(generation)),
        ]
    };
    let command = |cx: &mut VisualTestContext, generation, command| {
        cx.update(|window, cx| {
            owner.update(cx, |view, cx| {
                view.editors
                    .get_mut(&source_node(generation))
                    .unwrap()
                    .command(&command, window, cx)
            })
        })
    };
    let paint = |cx: &mut VisualTestContext, generation| -> Snapshot {
        cx.update(|window, cx| window.draw(cx).clear(cx));
        let EditorResult::Viewport(Some(paint)) =
            command(cx, generation, EditorCommand::ReadViewport)
        else {
            panic!("expected completed native layout for generation {generation}");
        };
        paint
    };
    let scroll_to_end = |cx: &mut VisualTestContext, generation| {
        assert_eq!(
            command(
                cx,
                generation,
                EditorCommand::ScrollViewport(Offset { x: 1e6, y: 1e6 })
            ),
            EditorResult::ViewportScrollAccepted
        );
        paint(cx, generation)
    };
    let mut initial = vec![
        Op::Create(root, Kind::Container, String::new(), None),
        Op::SetRoot(Some(root)),
    ];
    initial.extend(mount(1, &original, 220., 130.));
    apply_frame(cx, 0, initial);
    let selection = EditorSelection { anchor: 8, head: 2 };
    assert!(matches!(
        command(cx, 1, EditorCommand::Select(selection.clone())),
        EditorResult::Applied(_)
    ));
    paint(cx, 1);
    let before = scroll_to_end(cx, 1);
    assert!(before.offset.x > 100. && before.offset.y > 100.);
    assert!(before.first_buffer_line > 20);
    apply_frame(cx, 1, unmount(1));
    assert_eq!(
        session.borrow().editor_documents.attachment(&original),
        Ok(None)
    );

    apply_frame(cx, 2, mount(2, &other, 220., 130.));
    assert_eq!(paint(cx, 2).offset, Offset { x: 0., y: 0. });
    apply_frame(cx, 3, unmount(2));

    apply_frame(cx, 4, mount(3, &original, 220., 130.));
    // Retiring the new placement before its first paint preserves the seed.
    apply_frame(cx, 5, unmount(3));
    apply_frame(cx, 6, mount(4, &original, 220., 130.));
    let restored = paint(cx, 4);
    assert_eq!(restored.offset, before.offset);
    assert_eq!(restored.first_buffer_line, before.first_buffer_line);
    assert!(matches!(
        command(cx, 4, EditorCommand::Focus),
        EditorResult::Applied(_)
    ));
    assert_eq!(paint(cx, 4).offset, before.offset);
    let EditorResult::Applied(snapshot) = command(cx, 4, EditorCommand::ReadSnapshot) else {
        panic!("expected the restored native snapshot");
    };
    assert_eq!(snapshot.selection, selection);
    assert_eq!(snapshot.text, text);
    assert_eq!(snapshot.revision, 0);

    apply_frame(cx, 7, unmount(4));
    apply_frame(cx, 8, mount(5, &original, 460., 300.));
    let resized = paint(cx, 5);
    assert!(resized.width > before.width && resized.height > before.height);
    assert!(0. < resized.offset.x && resized.offset.x < before.offset.x);
    assert!(0. < resized.offset.y && resized.offset.y < before.offset.y);
    assert_eq!(resized.offset, scroll_to_end(cx, 5).offset);
}

fn target(snapshot: &document::Snapshot) -> document::Target {
    document::Target {
        document: snapshot.guard.document.clone(),
        attachment: snapshot.attachment.unwrap(),
        revision: snapshot.guard.revision,
    }
}

fn apply_source(
    cx: &mut App,
    window: WindowHandle<View>,
    attachment: document::Attachment,
    request_value: document::Request,
) -> document::Snapshot {
    let document::Response::Snapshot(snapshot) =
        request(cx, window, attachment, request_value).unwrap()
    else {
        panic!("expected a source snapshot");
    };
    snapshot
}

fn exercise_guarded_native_edits(
    cx: &mut App,
    window: WindowHandle<View>,
    attachment: document::Attachment,
    handle: &document::Handle,
) {
    use document::{Edit, Error, Navigation, ReloadPolicy, Request};
    let original = read(cx, window, attachment, handle);
    let reload = |cx: &mut App, snapshot: &document::Snapshot, text| {
        apply_source(
            cx,
            window,
            attachment,
            Request::Reload(
                snapshot.guard.clone(),
                ReloadPolicy::DiscardLocal,
                text,
                "v1".into(),
            ),
        )
    };
    let mut source = "q\n".repeat(MAX_TEXT_BYTES / 2 - 1);
    source.push_str("z!");
    let capacity = reload(cx, &original, source.clone());
    let selection = EditorSelection { anchor: 3, head: 2 };
    assert!(matches!(
        request(
            cx,
            window,
            attachment,
            Request::Edit(
                target(&capacity),
                vec![Edit {
                    start: 0,
                    end: 0,
                    replacement: "x".into()
                }],
                selection.clone(),
            )
        ),
        Err(Error::LimitExceeded)
    ));
    assert_eq!(read(cx, window, attachment, handle).guard, capacity.guard);
    let edited = apply_source(
        cx,
        window,
        attachment,
        Request::Edit(
            target(&capacity),
            vec![
                Edit {
                    start: 0,
                    end: 1,
                    replacement: String::new(),
                },
                Edit {
                    start: MAX_TEXT_BYTES as i64,
                    end: MAX_TEXT_BYTES as i64,
                    replacement: "?".into(),
                },
            ],
            selection.clone(),
        ),
    );
    let mut expected = source[1..].to_owned();
    expected.push('?');
    assert_eq!(edited.text, expected);
    assert_eq!(edited.selection, selection);
    assert_eq!(edited.guard.revision, capacity.guard.revision + 1);
    let undo_or_redo = |cx: &mut App, command| {
        window
            .update(cx, |view, native, cx| {
                let editor = view.editors.get_mut(&attachment.node).unwrap();
                assert!(matches!(
                    editor.command(&command, native, cx),
                    EditorResult::Applied(_)
                ));
            })
            .unwrap();
        read(cx, window, attachment, handle)
    };
    // The temporarily larger rope must not prevent the second half of either
    // replay. There is one native undo group for the whole batch.
    let undone = undo_or_redo(cx, EditorCommand::Undo);
    assert_eq!(undone.text, source);
    assert_eq!(undone.selection, capacity.selection);
    let redone = undo_or_redo(cx, EditorCommand::Redo);
    assert_eq!(redone.text, expected);
    assert_eq!(redone.selection, selection);

    let mut rows = "short\n".repeat(200);
    rows.push_str(&"wide ".repeat(400));
    let end = rows.len() as i64;
    let ready = reload(cx, &redone, rows);
    let draw = |cx: &mut App| {
        cx.update_window(window.into(), |_, native, cx| native.draw(cx).clear(cx))
            .unwrap();
    };
    draw(cx);
    let selected = apply_source(
        cx,
        window,
        attachment,
        Request::Navigate(
            target(&ready),
            Navigation::Reveal,
            EditorSelection {
                anchor: 0,
                head: end,
            },
        ),
    );
    assert_eq!(selected.guard, ready.guard);
    assert_eq!(selected.selection.head, end);
    draw(cx);
    window
        .update(cx, |view, native, cx| {
            let editor = view.editors.get_mut(&attachment.node).unwrap();
            let scroll = editor.scroll_offset(cx);
            assert!(
                scroll.x < gpui::px(0.),
                "horizontal reveal did not scroll: {scroll:?}"
            );
            assert!(
                scroll.y < gpui::px(0.),
                "vertical reveal did not scroll: {scroll:?}"
            );
            assert!(!editor.snapshot(native, cx).focused);
            let EditorResult::Viewport(Some(viewport)) =
                editor.command(&EditorCommand::ReadViewport, native, cx)
            else {
                panic!("expected a painted viewport");
            };
            assert_eq!(viewport.buffer_line_limit, 201);
            assert!(viewport.first_buffer_line > 0);
            let EditorResult::RangeBounds(Some(bounds)) = editor.command(
                &EditorCommand::ReadRangeBounds(
                    selected.guard.revision,
                    EditorSelection {
                        anchor: end,
                        head: end,
                    },
                ),
                native,
                cx,
            ) else {
                panic!("expected rendered geometry for the revealed head");
            };
            let input = editor.input_bounds(cx);
            assert!(bounds.x >= f64::from(f32::from(input.left())));
            assert!(bounds.x <= f64::from(f32::from(input.right())));
        })
        .unwrap();
    reload(cx, &selected, original.text);
}

fn open_revision_fixture(
    cx: &mut App,
    transport: Arc<Transport>,
    revision: i64,
) -> (WindowHandle<View>, document::Attachment, document::Snapshot) {
    use document::Backing;
    let session = Rc::new(RefCell::new(Session::default()));
    let id = WindowId::from_parts(0, 1).unwrap();
    let editor = node(0, 1);
    let attachment = document::Attachment {
        window: id,
        node: editor,
    };
    session.borrow_mut().hello(VERSION, CAPABILITIES).unwrap();
    session
        .borrow_mut()
        .open(1, id, "Revision limit test", 300., 180.)
        .unwrap();
    let handle = {
        let mut session = session.borrow_mut();
        let available = session.editor_document_available_bytes();
        let registry = &mut session.editor_documents;
        let handle = registry
            .open(
                "revision-limit".into(),
                "abc".into(),
                Backing::Unbacked,
                available,
            )
            .unwrap();
        // Seed a detached draft so the real source editor restores its revision.
        let mut draft = registry.attach(&handle, attachment).unwrap();
        draft.revision = revision;
        registry.detach(&handle, attachment, draft).unwrap();
        handle
    };
    let window = cx
        .open_window(
            WindowOptions {
                focus: false,
                show: false,
                ..Default::default()
            },
            |_, cx| cx.new(|_| View::new(id, session.clone(), transport)),
        )
        .unwrap();
    let mut operations = source(editor, &handle).to_vec();
    operations.push(Op::SetRoot(Some(editor)));
    let mounted = apply(&session, id, 0, operations).unwrap();
    window
        .update(cx, |view, window, cx| {
            view.update_editors(&mounted.dirty, window, cx)
        })
        .unwrap();
    let initial = read(cx, window, attachment, &handle);
    assert_eq!(initial.guard.revision, revision);
    (window, attachment, initial)
}

fn with_revision_fixture(
    cx: &mut App,
    transport: Arc<Transport>,
    revision: i64,
    exercise: impl FnOnce(&mut App, WindowHandle<View>, document::Attachment, document::Snapshot),
) {
    let (window, attachment, initial) = open_revision_fixture(cx, transport, revision);
    exercise(cx, window, attachment, initial);
    window
        .update(cx, |_, window, _| window.remove_window())
        .unwrap();
}

fn exercise_revision_exhaustion(
    cx: &mut App,
    window: WindowHandle<View>,
    attachment: document::Attachment,
    initial: document::Snapshot,
) {
    use document::{Edit, Error, Navigation, Request};
    let handle = &initial.guard.document;
    let select = |anchor, head| EditorSelection { anchor, head };
    let edit = |snapshot: &document::Snapshot, replacement: &str, selection| {
        Request::Edit(
            target(snapshot),
            vec![Edit {
                start: 0,
                end: 1,
                replacement: replacement.into(),
            }],
            selection,
        )
    };
    let last = apply_source(cx, window, attachment, edit(&initial, "x", select(0, 0)));
    assert_eq!(last.guard.revision, i64::MAX);
    assert_eq!(last.text, "xbc");

    assert!(matches!(
        request(cx, window, attachment, edit(&last, "y", select(3, 1))),
        Err(Error::RevisionExhausted)
    ));
    assert!(read(cx, window, attachment, handle) == last);
    let identical = apply_source(cx, window, attachment, edit(&last, "x", select(3, 1)));
    assert_eq!(identical.guard, last.guard);
    assert_eq!(identical.text, last.text);
    assert_eq!(identical.selection, select(3, 1));
    for navigation in [Navigation::Select, Navigation::Reveal] {
        let selected = apply_source(
            cx,
            window,
            attachment,
            Request::Navigate(target(&identical), navigation, select(2, 0)),
        );
        assert_eq!(selected.guard, last.guard);
        assert_eq!(selected.text, last.text);
        assert_eq!(selected.selection, select(2, 0));
    }
}

fn exercise_replay_revision_limit(
    cx: &mut App,
    window: WindowHandle<View>,
    attachment: document::Attachment,
    initial: document::Snapshot,
) {
    use document::{Edit, Request};
    let handle = &initial.guard.document;
    let initial = apply_source(
        cx,
        window,
        attachment,
        Request::Navigate(
            target(&initial),
            document::Navigation::Select,
            EditorSelection { anchor: 2, head: 0 },
        ),
    );
    let before_selection = initial.selection.clone();
    let altered = apply_source(
        cx,
        window,
        attachment,
        Request::Edit(
            target(&initial),
            vec![
                Edit {
                    start: 0,
                    end: 1,
                    replacement: "x".into(),
                },
                Edit {
                    start: 2,
                    end: 3,
                    replacement: "y".into(),
                },
            ],
            EditorSelection { anchor: 3, head: 1 },
        ),
    );
    assert_eq!(altered.text, "xby");

    let command = |cx: &mut App, command: EditorCommand| {
        window
            .update(cx, |view, native, cx| {
                view.editors
                    .get_mut(&attachment.node)
                    .unwrap()
                    .command(&command, native, cx)
            })
            .unwrap()
    };
    let unchanged_after_rejection = |cx: &mut App,
                                     current: &document::Snapshot,
                                     action: EditorCommand,
                                     opposite: EditorCommand| {
        for _ in 0..2 {
            assert!(matches!(
                command(cx, action.clone()),
                EditorResult::Failed(EditorError::LimitExceeded)
            ));
            assert!(read(cx, window, attachment, handle) == *current);
            assert!(matches!(
                command(cx, opposite.clone()),
                EditorResult::Applied(_)
            ));
            assert!(read(cx, window, attachment, handle) == *current);
        }
    };

    if altered.guard.revision == i64::MAX - 1 {
        unchanged_after_rejection(cx, &altered, EditorCommand::Undo, EditorCommand::Redo);
        return;
    }
    assert!(matches!(
        command(cx, EditorCommand::Undo),
        EditorResult::Applied(_)
    ));
    let undone = read(cx, window, attachment, handle);
    assert_eq!(undone.guard.revision, altered.guard.revision + 2);
    assert_eq!(undone.text, initial.text);
    assert_eq!(undone.selection, before_selection);
    if undone.guard.revision == i64::MAX - 1 {
        unchanged_after_rejection(cx, &undone, EditorCommand::Redo, EditorCommand::Undo);
        return;
    }
    assert!(matches!(
        command(cx, EditorCommand::Redo),
        EditorResult::Applied(_)
    ));
    let redone = read(cx, window, attachment, handle);
    assert_eq!(redone.guard.revision, i64::MAX);
    assert_eq!(redone.text, altered.text);
    assert_eq!(redone.selection, altered.selection);
    unchanged_after_rejection(cx, &redone, EditorCommand::Undo, EditorCommand::Redo);
}

fn commit_composition(
    cx: &mut App,
    window: WindowHandle<View>,
    node: NodeId,
    selection: EditorSelection,
) {
    window
        .update(cx, |view, window, cx| {
            let editor = view.editors.get_mut(&node).unwrap();
            editor.mark_test_text("に", window, cx);
            assert!(editor.is_composing(cx));
            // This is the EntityInputHandler route used by AppKit insertText:.
            // It commits without unmarkText, followed by ordinary text input.
            editor.commit_test_source_text("日", window, cx);
            assert!(!editor.is_composing(cx));
            editor.commit_test_source_text("!", window, cx);
            assert!(matches!(
                editor.command(&EditorCommand::Select(selection), window, cx),
                EditorResult::Applied(_)
            ));
        })
        .unwrap();
}

fn exercise_unmark_revision_limit(
    cx: &mut App,
    window: WindowHandle<View>,
    placement: document::Attachment,
    initial: document::Snapshot,
) {
    let handle = initial.guard.document;
    window
        .update(cx, |view, window, cx| {
            view.editors
                .get(&placement.node)
                .unwrap()
                .mark_test_text("λ", window, cx);
        })
        .unwrap();
    let marked = read(cx, window, placement, &handle);
    assert_eq!(marked.guard.revision, i64::MAX - 1);
    assert!(marked.composition.is_some());
    window
        .update(cx, |view, window, cx| {
            let editor = view.editors.get(&placement.node).unwrap();
            editor.unmark_test_source_text(window, cx);
            editor.unmark_test_source_text(window, cx);
        })
        .unwrap();
    let committed = read(cx, window, placement, &handle);
    assert_eq!(committed.guard.revision, i64::MAX);
    assert_eq!(committed.composition, None);
    assert_eq!(committed.text, marked.text);
    assert_eq!(committed.selection, marked.selection);
}

fn exercise(cx: &mut App, transport: Arc<Transport>) -> impl FnOnce(&mut gpui::AsyncApp) + use<> {
    use document::{
        Backing, ClosePolicy, Error, ReloadPolicy, Request, Response, SaveAcknowledgement,
        SaveOutcome, Status,
    };
    let session = Rc::new(RefCell::new(Session::default()));
    session.borrow_mut().hello(VERSION, CAPABILITIES).unwrap();
    let first = WindowId::from_parts(0, 1).unwrap();
    let second = WindowId::from_parts(1, 1).unwrap();
    for id in [first, second] {
        session
            .borrow_mut()
            .open(1, id, "Retained source test", 300., 180.)
            .unwrap();
    }
    let before = session.borrow().editor_document_available_bytes();
    let handle = session
        .borrow_mut()
        .editor_documents
        .open(
            "fixture".into(),
            "let λ = 2".into(),
            Backing::Version("v1".into()),
            before,
        )
        .unwrap();
    let create_window = |cx: &mut App, id: WindowId| {
        cx.open_window(
            WindowOptions {
                focus: false,
                show: false,
                ..Default::default()
            },
            |window, cx| {
                cx.new(|cx| {
                    let mut view = View::new(id, session.clone(), transport.clone());
                    window_host::watch(&mut view, window, cx);
                    view
                })
            },
        )
        .unwrap()
    };
    let root = node(0, 1);
    let editor = node(1, 1);
    let first_window = create_window(cx, first);
    let initial = |id| {
        let mut operations = vec![
            Op::Create(root, Kind::Container, String::new(), None),
            Op::SetRoot(Some(root)),
        ];
        operations.extend(source(id, &handle));
        operations.push(Op::SetEditorSearchable(id, true));
        operations.push(Op::Splice(root, 0, 0, vec![id]));
        operations
    };
    let mounted = apply(&session, first, 0, initial(editor)).unwrap();
    first_window
        .update(cx, |view, window, cx| {
            view.update_editors(&mounted.dirty, window, cx)
        })
        .unwrap();
    // An undrained mount must publish neither source text nor search metadata.
    assert!(
        !transport
            .mailbox
            .lock()
            .unwrap()
            .drain(256)
            .into_iter()
            .any(|event| matches!(
                event,
                Event::EditorEvent(..) | Event::EditorSearchObserved(..)
            ))
    );
    let placement = document::Attachment {
        window: first,
        node: editor,
    };

    let duplicate_id = node(2, 1);
    let mut duplicate = source(duplicate_id, &handle).to_vec();
    duplicate.push(Op::Splice(root, 1, 0, vec![duplicate_id]));
    let available_while_mounted = session.borrow().editor_document_available_bytes();
    assert!(matches!(
        apply(&session, first, 1, duplicate),
        Err(ErrorCode::InvalidTree)
    ));
    assert!(matches!(
        apply(&session, second, 0, initial(editor)),
        Err(ErrorCode::InvalidTree)
    ));
    assert_eq!(
        session.borrow().editor_document_available_bytes(),
        available_while_mounted
    );

    exercise_guarded_native_edits(cx, first_window, placement, &handle);
    let selected = EditorSelection { anchor: 6, head: 4 };
    first_window
        .update(cx, |view, window, cx| {
            let entity = view.editors.get_mut(&editor).unwrap();
            assert!(matches!(
                entity.command(&EditorCommand::Select(selected.clone()), window, cx),
                EditorResult::Applied(_)
            ));
        })
        .unwrap();
    let Response::SavePrepared(ticket) = request(
        cx,
        first_window,
        placement,
        Request::PrepareSave(handle.clone()),
    )
    .unwrap() else {
        panic!("expected a prepared save")
    };
    let _ = transport.mailbox.lock().unwrap().drain(128);
    first_window
        .update(cx, |view, window, cx| {
            view.editors
                .get(&editor)
                .unwrap()
                .mark_test_text("日本", window, cx);
        })
        .unwrap();
    let Response::Snapshot(marked) =
        request(cx, first_window, placement, Request::Read(handle.clone())).unwrap()
    else {
        panic!("expected a composing snapshot")
    };
    assert!(marked.text.contains("日本"));
    assert_eq!(marked.status, Status::Composing);
    assert!(marked.composition.is_some());
    assert_eq!(
        session
            .borrow_mut()
            .editor_documents
            .await_changes(&handle, ticket.guard.revision, 123),
        Ok(Some(Response::RevisionAdvanced(marked.guard.revision)))
    );
    assert!(
        !transport
            .mailbox
            .lock()
            .unwrap()
            .drain(128)
            .into_iter()
            .any(|event| matches!(event, Event::EditorEvent(_, id, ..) if id == editor))
    );
    for modifying in [
        Request::Edit(
            target(&marked),
            vec![document::Edit {
                start: 0,
                end: 1,
                replacement: "B".into(),
            }],
            selected.clone(),
        ),
        Request::Navigate(
            target(&marked),
            document::Navigation::Reveal,
            selected.clone(),
        ),
    ] {
        assert!(matches!(
            request(cx, first_window, placement, modifying),
            Err(Error::Composing)
        ));
        let after_rejection = read(cx, first_window, placement, &handle);
        assert!(after_rejection == marked);
    }
    assert!(matches!(
        request(
            cx,
            first_window,
            placement,
            Request::PrepareSave(handle.clone())
        ),
        Err(Error::Composing)
    ));
    assert!(matches!(
        request(
            cx,
            first_window,
            placement,
            Request::Reload(
                marked.guard.clone(),
                ReloadPolicy::DiscardLocal,
                "bad".into(),
                "v2".into()
            )
        ),
        Err(Error::Composing)
    ));
    assert!(matches!(
        request(
            cx,
            first_window,
            placement,
            Request::AcknowledgeSave(
                handle.clone(),
                ticket.sequence,
                SaveOutcome::Persisted("v2".into())
            )
        ),
        Ok(Response::SaveAcknowledged(
            SaveAcknowledgement::SavedEarlier
        ))
    ));

    let detached = apply(
        &session,
        first,
        1,
        vec![Op::Splice(root, 0, 1, vec![]), Op::Remove(editor)],
    )
    .unwrap();
    first_window
        .update(cx, |view, window, cx| {
            view.update_editors(&detached.dirty, window, cx)
        })
        .unwrap();
    let restored = session
        .borrow()
        .editor_documents
        .read(&handle, None)
        .unwrap();
    assert_eq!(restored.text, ticket.text);
    assert_eq!(restored.selection, selected);
    assert_eq!(restored.guard.revision, marked.guard.revision + 1);
    assert_eq!(restored.composition, None);
    assert_eq!(restored.attachment, None);
    assert!(matches!(
        request(cx, first_window, placement, Request::Read(handle.clone())),
        Err(Error::StaleView)
    ));

    assert_eq!(
        session
            .borrow_mut()
            .editor_documents
            .await_changes(&handle, marked.guard.revision, 124),
        Ok(Some(Response::RevisionAdvanced(restored.guard.revision)))
    );

    let replacement = node(1, 2);
    let mut operations = source(replacement, &handle).to_vec();
    operations.push(Op::Splice(root, 0, 0, vec![replacement]));
    let remount = apply(&session, first, 2, operations).unwrap();
    first_window
        .update(cx, |view, window, cx| {
            view.update_editors(&remount.dirty, window, cx)
        })
        .unwrap();
    let replacement_lease = document::Attachment {
        window: first,
        node: replacement,
    };
    let selection = EditorSelection { anchor: 8, head: 4 };
    commit_composition(cx, first_window, replacement, selection.clone());
    let before_detach = read(cx, first_window, replacement_lease, &handle);
    assert_eq!(before_detach.text, "let 日! = 2");
    assert_eq!(before_detach.selection, selection);
    assert_eq!(before_detach.composition, None);
    let detach_after_commit = apply(
        &session,
        first,
        3,
        vec![Op::Splice(root, 0, 1, vec![]), Op::Remove(replacement)],
    )
    .unwrap();
    first_window
        .update(cx, |view, window, cx| {
            view.update_editors(&detach_after_commit.dirty, window, cx)
        })
        .unwrap();
    let committed = session
        .borrow()
        .editor_documents
        .read(&handle, None)
        .unwrap();
    assert_eq!(committed.guard, before_detach.guard);
    assert_eq!(committed.text, before_detach.text);
    assert_eq!(committed.selection, before_detach.selection);

    let second_window = create_window(cx, second);
    let moved = apply(&session, second, 0, initial(editor)).unwrap();
    second_window
        .update(cx, |view, window, cx| {
            view.update_editors(&moved.dirty, window, cx)
        })
        .unwrap();
    let second_lease = document::Attachment {
        window: second,
        node: editor,
    };
    let Response::Snapshot(mounted) = request(
        cx,
        second_window,
        second_lease,
        Request::Read(handle.clone()),
    )
    .unwrap() else {
        panic!("expected a remounted snapshot")
    };
    assert_eq!(mounted.guard, committed.guard);
    assert_eq!(mounted.selection, committed.selection);
    assert_eq!(mounted.text, committed.text);
    assert_eq!(mounted.attachment, Some(second_lease));
    commit_composition(cx, second_window, editor, selection.clone());
    let before_close = read(cx, second_window, second_lease, &handle);
    assert_eq!(before_close.text, before_detach.text);
    assert!(before_close.guard.revision > before_detach.guard.revision);
    move |cx| {
        let _ = transport.mailbox.lock().unwrap().drain(256);
        // Reserve an actual response before parking. A GPUI input observation
        // must wake this waiter without a command or a source snapshot read.
        let park = |correlation, after| {
            transport
                .submit(
                    Message::EditorDocument(
                        correlation,
                        Request::AwaitChanges(handle.clone(), after),
                    ),
                    32,
                )
                .unwrap();
            let wait = transport.mailbox.lock().unwrap().pop().unwrap();
            assert!(
                matches!(wait, Message::EditorDocument(id, Request::AwaitChanges(..)) if id == correlation)
            );
            assert_eq!(
                session
                    .borrow_mut()
                    .editor_documents
                    .await_changes(&handle, after, correlation),
                Ok(None),
            );
        };
        let expect_progress = |correlation, revision| {
            let events = transport.mailbox.lock().unwrap().drain(256);
            assert!(events.contains(&Event::EditorDocumentResponse(
                correlation,
                Response::RevisionAdvanced(revision)
            )));
            assert!(
                !events
                    .iter()
                    .any(|event| matches!(event, Event::EditorEvent(_, id, ..) if *id == editor))
            );
        };
        let after = before_close.guard.revision;
        park(125, after);
        second_window
            .update(cx, |view, window, cx| {
                view.editors
                    .get(&editor)
                    .unwrap()
                    .mark_test_text("版", window, cx);
            })
            .unwrap();
        expect_progress(125, after + 1);
        let marked = cx.update(|cx| read(cx, second_window, second_lease, &handle));
        assert_eq!(marked.status, Status::Composing);
        park(126, marked.guard.revision);
        second_window
            .update(cx, |view, window, cx| {
                view.editors
                    .get(&editor)
                    .unwrap()
                    .unmark_test_source_text(window, cx);
            })
            .unwrap();
        expect_progress(126, after + 2);
        let unmarked = cx.update(|cx| read(cx, second_window, second_lease, &handle));
        assert_eq!(unmarked.composition, None);
        assert_eq!(unmarked.text, marked.text);
        assert_eq!(unmarked.selection, marked.selection);

        let replay = |cx: &mut gpui::AsyncApp, command, expected: &str| {
            second_window.update(cx, |view, window, cx| {
                let result = view.editors.get_mut(&editor).unwrap().command(&command, window, cx);
                assert!(matches!(result, EditorResult::Applied(snapshot) if snapshot.text == expected));
            }).unwrap();
        };
        replay(cx, EditorCommand::Undo, &before_close.text);
        replay(cx, EditorCommand::Redo, &unmarked.text);
        let after_replay = cx.update(|cx| read(cx, second_window, second_lease, &handle));

        #[cfg(target_os = "macos")]
        {
            use objc2::{msg_send, runtime::AnyObject};
            transport.mailbox.lock().unwrap().drain(256);
            let native_view = super::editor_test::native_view(cx, second_window);
            // Invoke the OS delegate outside GPUI's app borrow, as AppKit does.
            unsafe {
                let native: *mut AnyObject = msg_send![native_view as *mut AnyObject, window];
                let _: () = msg_send![native, performClose: std::ptr::null::<AnyObject>()];
            }
            assert!(
                transport
                    .mailbox
                    .lock()
                    .unwrap()
                    .drain(256)
                    .iter()
                    .any(|event| {
                        matches!(event, Event::CloseRequested(window) if *window == second)
                    })
            );
            assert_eq!(
                session.borrow().editor_documents.attachment(&handle),
                Ok(Some(second_lease))
            );
        }
        second_window
            .update(cx, |view, window, cx| {
                view.retire_editor_documents(cx);
                session.borrow_mut().close(second).unwrap();
                window.remove_window();
            })
            .unwrap();

        let final_draft = session
            .borrow()
            .editor_documents
            .read(&handle, None)
            .unwrap();
        assert_eq!(after_replay.guard, final_draft.guard);
        assert_eq!(after_replay.selection, final_draft.selection);
        assert_eq!(after_replay.text, final_draft.text);
        assert_eq!(final_draft.attachment, None);
        assert!(matches!(
            session
                .borrow_mut()
                .editor_documents
                .close(&final_draft.guard, ClosePolicy::Recover),
            Ok((Response::Recovered(_), None))
        ));
        let reclaimed = session.borrow().editor_document_available_bytes();
        assert!(reclaimed > available_while_mounted);
        first_window
            .update(cx, |_, window, _| window.remove_window())
            .unwrap();
    }
}

pub fn run() {
    let mut descriptors = [0; 2];
    assert_eq!(unsafe { libc::pipe(descriptors.as_mut_ptr()) }, 0);
    let _reader = unsafe { OwnedFd::from_raw_fd(descriptors[0]) };
    let writer = unsafe { OwnedFd::from_raw_fd(descriptors[1]) };
    let transport = Arc::new(Transport::new(writer.as_raw_fd()).unwrap());
    let result = Rc::new(RefCell::new(None));
    let outcome = result.clone();
    gpui_platform::application().run(move |cx| {
        cx.set_quit_mode(gpui::QuitMode::Explicit);
        gpui_base::init(cx);
        cx.spawn(async move |cx| {
            *outcome.borrow_mut() = Some(std::panic::catch_unwind(std::panic::AssertUnwindSafe(
                || {
                    #[cfg(all(target_os = "macos", feature = "native-image-tests"))]
                    highlight_test::run(cx, transport.clone());
                    #[cfg(all(target_os = "macos", feature = "native-image-tests"))]
                    cx.update(|cx| {
                        assistance_test::exercise_diagnostic_paint(cx, transport.clone())
                    });
                    let assistance = cx.update(|cx| {
                        let (window, attachment, opened) =
                            open_revision_fixture(cx, transport.clone(), 4);
                        assistance_test::exercise(cx, window, attachment, opened)
                    });
                    assistance(cx);
                    let close = cx.update(|cx| {
                        with_revision_fixture(
                            cx,
                            transport.clone(),
                            i64::MAX - 1,
                            exercise_revision_exhaustion,
                        );
                        with_revision_fixture(
                            cx,
                            transport.clone(),
                            i64::MAX - 2,
                            exercise_unmark_revision_limit,
                        );
                        for remaining in [2, 4, 5] {
                            with_revision_fixture(
                                cx,
                                transport.clone(),
                                i64::MAX - remaining,
                                exercise_replay_revision_limit,
                            );
                        }
                        exercise(cx, transport)
                    });
                    close(cx);
                },
            )));
            cx.update(stop_application);
        })
        .detach();
    });
    if let Err(failure) = result
        .borrow_mut()
        .take()
        .expect("native lifecycle did not run")
    {
        std::panic::resume_unwind(failure);
    }
    println!("GPUIO_RETAINED_EDITOR_NATIVE_OK");
}
