//! Assistance admission on the real retained editor, including native IME state.
use super::*;
use gpuio_protocol::{editor_assistance as wire, editor_document as document};
use wire::{Mode, Observation, Request, Trigger};

fn assistance(
    cx: &mut App,
    window: WindowHandle<View>,
    attachment: document::Attachment,
    request: Request,
) -> Result<Option<document::Response>, document::Error> {
    window
        .update(cx, |view, native, cx| {
            view.editors
                .get_mut(&attachment.node)
                .unwrap()
                .assistance_request(request, 72, native, cx)
        })
        .unwrap()
}

fn observed(
    cx: &mut App,
    window: WindowHandle<View>,
    attachment: document::Attachment,
) -> Observation {
    let Ok(Some(document::Response::Assistance(wire::Response::Observed(value)))) =
        assistance(cx, window, attachment, Request::Await)
    else {
        panic!("expected native assistance metadata")
    };
    value
}

fn resolve(observation: &Observation, start: i64, end: i64) -> Request {
    Request::Resolve(
        observation.view_generation,
        observation.request_id,
        wire::Reply {
            text: "language result".into(),
            ranges: vec![wire::Range { start, end }],
        },
    )
}

pub(super) fn exercise(
    cx: &mut App,
    window: WindowHandle<View>,
    attachment: document::Attachment,
    initial: document::Snapshot,
) -> impl FnOnce(&mut gpui::AsyncApp) + use<> {
    use document::{Error, ReloadPolicy, Response};
    let reloaded = apply_source(
        cx,
        window,
        attachment,
        document::Request::Reload(
            initial.guard,
            ReloadPolicy::DiscardLocal,
            "aλ\r\nz".into(),
            "pin".into(),
        ),
    );
    let send = move |cx: &mut App, request| assistance(cx, window, attachment, request);
    let ack = Ok(Some(Response::Assistance(wire::Response::Ack)));
    assert_eq!(send(cx, Request::Configure(Mode::Enabled(Some(17)))), ack);
    let original = observed(cx, window, attachment);
    assert!(original.context.available);
    let selected = apply_source(
        cx,
        window,
        attachment,
        document::Request::Navigate(
            target(&reloaded),
            document::Navigation::Select,
            EditorSelection { anchor: 3, head: 1 },
        ),
    );
    let moved = observed(cx, window, attachment);
    assert_eq!(moved.trigger, Trigger::SelectionChanged);
    assert_eq!(moved.context.revision, original.context.revision);
    assert_eq!(moved.context.selection, selected.selection);
    assert_eq!(send(cx, resolve(&original, 1, 3)), Err(Error::StaleRequest));
    assert_eq!(send(cx, resolve(&moved, 1, 2)), Err(Error::InvalidRange));
    assert_eq!(send(cx, resolve(&moved, 3, 4)), Err(Error::InvalidRange));
    assert_eq!(
        send(cx, Request::Cancel(moved.view_generation, moved.request_id)),
        ack
    );
    assert_eq!(send(cx, Request::Trigger), ack);
    let replacement = observed(cx, window, attachment);
    assert_eq!(replacement.trigger, Trigger::Explicit);
    assert_eq!(replacement.context.revision, moved.context.revision);
    assert_eq!(send(cx, resolve(&moved, 1, 3)), Err(Error::StaleRequest));
    assert_eq!(
        send(cx, Request::Cancel(moved.view_generation, moved.request_id)),
        Err(Error::StaleRequest)
    );
    assert_eq!(send(cx, resolve(&replacement, 1, 3)), ack);
    assert_eq!(
        send(cx, resolve(&replacement, 1, 3)),
        Err(Error::StaleRequest)
    );

    assert_eq!(send(cx, Request::Trigger), ack);
    let previous_generation = observed(cx, window, attachment);
    assert_eq!(send(cx, Request::Configure(Mode::Enabled(Some(42)))), ack);
    let current = observed(cx, window, attachment);
    assert_eq!(current.caller_generation, Some(42));
    assert_eq!(
        current.context.revision,
        previous_generation.context.revision
    );
    assert_eq!(
        send(cx, resolve(&previous_generation, 1, 3)),
        Err(Error::StaleRequest)
    );

    let (session, transport) = window
        .update(cx, |view, _, _| {
            (view.session.clone(), view.transport.clone())
        })
        .unwrap();
    let handle = selected.guard.document;
    move |cx| {
        let park = |cx: &mut gpui::AsyncApp| {
            let parked = Message::EditorDocument(
                72,
                document::Request::Assistance(handle.clone(), Request::Await),
            );
            transport.submit(parked.clone(), 24).unwrap();
            assert_eq!(transport.mailbox.lock().unwrap().pop(), Some(parked));
            assert_eq!(cx.update(|cx| send(cx, Request::Await)), Ok(None));
        };
        // The marked-input observer must wake the parked reader in a later
        // native turn without a separate snapshot read or an explicit trigger.
        park(cx);
        window
            .update(cx, |view, native, cx| {
                view.editors[&attachment.node].mark_test_text("版", native, cx);
            })
            .unwrap();
        let mut marked = None;
        for event in transport.mailbox.lock().unwrap().drain(256) {
            match event {
                Event::EditorDocumentResponse(
                    72,
                    Response::Assistance(wire::Response::Observed(value)),
                ) => marked = Some(value),
                Event::EditorEvent(..) => panic!("retained assistance published editor source"),
                _ => {}
            }
        }
        let marked = marked.expect("native composition wakes the parked observation");
        assert!(marked.context.composition.is_some());
        assert_eq!(
            cx.update(|cx| send(cx, resolve(&current, 1, 3))),
            Err(Error::StaleRequest)
        );
        assert_eq!(
            cx.update(|cx| send(cx, resolve(&marked, 1, 3))),
            Err(Error::Composing)
        );

        park(cx);
        let detached = apply(
            &session,
            attachment.window,
            1,
            vec![Op::SetRoot(None), Op::Remove(attachment.node)],
        )
        .unwrap();
        window
            .update(cx, |view, native, cx| {
                view.update_editors(&detached.dirty, native, cx)
            })
            .unwrap();
        assert!(transport.mailbox.lock().unwrap().drain(256).contains(
            &Event::EditorDocumentResponse(72, Response::Failed(Error::StaleView))
        ));
        let replacement_node = node(0, 2);
        let mut operations = source(replacement_node, &handle).to_vec();
        operations.push(Op::SetRoot(Some(replacement_node)));
        let remounted = apply(&session, attachment.window, 2, operations).unwrap();
        window
            .update(cx, |view, native, cx| {
                view.update_editors(&remounted.dirty, native, cx)
            })
            .unwrap();
        let replacement_attachment = document::Attachment {
            node: replacement_node,
            ..attachment
        };
        cx.update(|cx| {
            let send =
                |cx: &mut App, request| assistance(cx, window, replacement_attachment, request);
            assert_eq!(send(cx, Request::Await), Err(Error::AssistanceDisabled));
            assert_eq!(send(cx, Request::Configure(Mode::Enabled(Some(42)))), ack);
            let remounted = observed(cx, window, replacement_attachment);
            assert!(remounted.view_generation > marked.view_generation);
            assert_eq!(send(cx, resolve(&marked, 1, 3)), Err(Error::StaleRequest));
            assert_eq!(send(cx, resolve(&remounted, 1, 3)), ack);
        });
        window
            .update(cx, |view, native, cx| {
                view.retire_editor_documents(cx);
                native.remove_window();
            })
            .unwrap();
        println!("GPUIO_EDITOR_ASSISTANCE_NATIVE_OK");
    }
}

#[cfg(all(target_os = "macos", feature = "native-image-tests"))]
pub(super) fn exercise_diagnostic_paint(cx: &mut App, transport: Arc<Transport>) {
    use gpui::Hsla;
    use gpuio_protocol::editor_diagnostic::{Entry, Severity};

    let (window, placement, initial) = open_revision_fixture(cx, transport, 0);
    let source = "original λ glyphs\r\npoint diagnostic";
    let snapshot = apply_source(
        cx,
        window,
        placement,
        document::Request::Edit(
            target(&initial),
            vec![document::Edit {
                start: 0,
                end: initial.text.len() as i64,
                replacement: source.into(),
            }],
            EditorSelection { anchor: 0, head: 0 },
        ),
    );
    window
        .update(cx, |view, window, cx| {
            use gpui_base::input::{SourceHighlightLayer::*, SourceHighlightSpan};
            let base = view
                .session
                .borrow()
                .tree(placement.window)
                .unwrap()
                .revision();
            let result = apply(
                &view.session,
                placement.window,
                base,
                vec![Op::SetStyle(
                    placement.node,
                    vec![
                        Style::Width(Length::Px(460.)),
                        Style::Height(Length::Px(120.)),
                    ],
                )],
            )
            .unwrap();
            view.update_editors(&result.dirty, window, cx);
            let editor = view.editors[&placement.node].test_source_entity();
            editor.update(cx, |state, _| {
                for (layer, start, end, foreground) in
                    [(Lexical, 0, 17, 0x0044ff), (Semantic, 9, 11, 0x008844)]
                {
                    state
                        .set_source_highlights(
                            layer,
                            vec![SourceHighlightSpan {
                                start,
                                end,
                                foreground,
                            }],
                        )
                        .unwrap();
                }
            });
        })
        .unwrap();
    let send = |cx: &mut App, message| assistance(cx, window, placement, message);
    let ack = Ok(Some(document::Response::Assistance(wire::Response::Ack)));
    assert_eq!(send(cx, Request::Configure(Mode::Enabled(None))), ack);
    let request = observed(cx, window, placement);
    let entry = |start, end, severity, message: &str| Entry {
        range: wire::Range { start, end },
        severity,
        message: message.into(),
    };
    assert_eq!(
        send(
            cx,
            Request::PublishDiagnostics(
                request.view_generation,
                request.request_id,
                vec![
                    entry(0, 17, Severity::Warning, "Long warning"),
                    entry(9, 11, Severity::Error, "Overlapping error"),
                    entry(20, 20, Severity::Info, "Point information"),
                ]
            )
        ),
        ack
    );
    cx.update_window(window.into(), |_, window, cx| window.draw(cx).clear(cx))
        .unwrap();
    window
        .update(cx, |_, window, _| {
            let underlines = window.painted_underlines();
            assert_eq!(underlines.len(), 3);
            let glyphs = window.painted_monochrome_sprites();
            for color in [0x0044ff, 0x008844] {
                let ink = Hsla::from(gpui::rgb(color));
                assert!(glyphs.iter().any(|glyph| glyph.color == ink));
            }
            if let Some(directory) = std::env::var_os("GPUIO_RETAINED_DIAGNOSTIC_CAPTURE_DIR") {
                window
                    .render_to_image()
                    .expect("Metal diagnostic readback")
                    .save(std::path::PathBuf::from(directory).join("retained-diagnostic.png"))
                    .unwrap();
            }
        })
        .unwrap();
    assert!(read(cx, window, placement, &snapshot.guard.document) == snapshot);
    window
        .update(cx, |_, window, _| window.remove_window())
        .unwrap();
    println!("GPUIO_RETAINED_DIAGNOSTIC_PAINT_OK");
}
