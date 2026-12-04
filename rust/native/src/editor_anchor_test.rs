//! Completed TestPlatform paints and native input callbacks for retained anchors.
use super::{super::View, *};
use crate::session::Session;
use gpui::{Pixels, TestAppContext, VisualTestContext, point, px, size};
use gpuio_protocol::editor_anchor::{
    Observation, Query, Request, Response, Scope, Target, Unavailable,
};
use gpuio_protocol::editor_assistance::Range;
use std::os::{fd::AsRawFd, unix::net::UnixStream};

struct Fixture {
    view: Entity<View>,
    cx: VisualTestContext,
    handle: document::Handle,
    node: NodeId,
    _reader: UnixStream,
}

fn node(slot: i64, generation: i64) -> NodeId {
    NodeId::from_parts(slot, generation).unwrap()
}

fn editor_config(disabled: bool) -> EditorConfig {
    EditorConfig {
        label: "Source".into(),
        placeholder: String::new(),
        read_only: false,
        disabled,
        submit_on_enter: false,
        auto_focus: false,
        min_rows: 1,
        max_rows: 1,
    }
}

impl Fixture {
    fn new(text: &str) -> Self {
        Self::open(document::Request::Open(
            "anchor".into(),
            text.into(),
            document::Backing::Unbacked,
        ))
    }

    fn open(request: document::Request) -> Self {
        use crate::editor_document_store::Dispatch;
        let mut app = TestAppContext::single();
        app.update(gpui_base::init);
        let (reader, writer) = UnixStream::pair().unwrap();
        let transport = Arc::new(Transport::new(writer.as_raw_fd()).unwrap());
        let session = Rc::new(RefCell::new(Session::default()));
        let wid = WindowId::from_parts(0, 1).unwrap();
        session.borrow_mut().hello(VERSION, CAPABILITIES).unwrap();
        session
            .borrow_mut()
            .open(1, wid, "Anchor", 440., 240.)
            .unwrap();
        let Dispatch::Complete(document::Response::Opened(handle)) = session
            .borrow_mut()
            .editor_documents
            .request(request, None, crate::editor_document_store::RESERVED_BYTES)
            .unwrap()
        else {
            panic!("document open response");
        };
        let (view, cx) = app.add_window_view(|_, _| View::new(wid, session, transport));
        let mut fixture = Self {
            view,
            cx: cx.clone(),
            handle,
            node: node(1, 1),
            _reader: reader,
        };
        let mut operations = vec![
            Op::Create(node(0, 1), Kind::Container, "".into(), None),
            Op::SetRoot(Some(node(0, 1))),
        ];
        operations.extend(fixture.mount_ops());
        let initial_node = fixture.node;
        fixture.apply_with(operations, |view, window, cx| {
            let editor = &view.editors[&initial_node];
            let query = Query {
                scope: Scope::Placement(editor.route.attachment(), 0),
                target: Target::Caret,
            };
            assert_eq!(
                editor.anchor_request(Request::Read(query), 1, window, cx),
                Ok(Some(observed(Observation::Unavailable(
                    Unavailable::Unpainted
                ))))
            );
        });
        fixture
    }

    fn mount_ops(&self) -> Vec<Op> {
        let id = self.node;
        vec![
            Op::Create(id, Kind::SourceEditor, "".into(), None),
            Op::SetEditor(id, editor_config(false)),
            Op::SetEditorDocument(id, self.handle.clone()),
            Op::SetStyle(
                id,
                vec![
                    Style::Width(Length::Px(340.)),
                    Style::Height(Length::Px(155.)),
                ],
            ),
            Op::Splice(node(0, 1), 0, 0, vec![id]),
        ]
    }

    fn apply(&mut self, ops: Vec<Op>) {
        self.apply_with(ops, |_, _, _| {});
    }

    fn apply_with(&mut self, ops: Vec<Op>, check: impl FnOnce(&View, &Window, &App)) {
        self.cx.update(|window, cx| {
            self.view.update(cx, |view, cx| {
                let base = view.session.borrow().tree(view.id).unwrap().revision();
                let applied = view
                    .session
                    .borrow_mut()
                    .apply(&Transaction {
                        window: view.id,
                        base,
                        revision: base + 1,
                        operations: ops,
                    })
                    .unwrap();
                view.update_editors(&applied.dirty, window, cx);
                check(view, window, cx);
                cx.notify();
            })
        });
    }

    fn query(&mut self, target: Target) -> Query {
        self.cx.update(|_, cx| {
            let view = self.view.read(cx);
            let editor = &view.editors[&self.node];
            let State::SourceEditor(state) = &editor.state else {
                unreachable!()
            };
            Query {
                scope: Scope::Placement(
                    editor.route.attachment(),
                    state.read(cx).bridge_revision(),
                ),
                target,
            }
        })
    }

    fn send(
        &mut self,
        id: i64,
        request: Request,
    ) -> Result<Option<document::Response>, document::Error> {
        self.cx.update(|window, cx| {
            self.view.read(cx).editors[&self.node].anchor_request(request, id, window, cx)
        })
    }

    fn wait_command(&mut self, id: i64, request: Request) {
        self.cx.update(|window, cx| {
            let view = self.view.read(cx);
            let queued = {
                let mut mailbox = view.transport.mailbox.lock().unwrap();
                mailbox
                    .submit(
                        gpuio_protocol::v1::Message::EditorDocument(
                            id,
                            document::Request::Anchor(self.handle.clone(), request),
                        ),
                        1,
                    )
                    .unwrap();
                mailbox.pop().unwrap()
            };
            let gpuio_protocol::v1::Message::EditorDocument(
                id,
                document::Request::Anchor(_, request),
            ) = queued
            else {
                unreachable!()
            };
            assert_eq!(
                view.editors[&self.node].anchor_request(request, id, window, cx),
                Ok(None)
            );
        });
    }

    fn scroll_and_read(&mut self, offset: Pixels, query: Query) -> Observation {
        self.cx.update(|window, cx| {
            let State::SourceEditor(state) = &self.view.read(cx).editors[&self.node].state else {
                unreachable!()
            };
            state.clone().update(cx, |state, cx| {
                state.set_scroll_offset(point(px(0.), offset), cx);
            });
            let Some(document::Response::Anchor(Response::Observed(value))) =
                self.view.read(cx).editors[&self.node]
                    .anchor_request(Request::Read(query), 1, window, cx)
                    .unwrap()
            else {
                panic!("expected an anchor sample")
            };
            value
        })
    }

    fn read(&mut self, query: Query) -> Observation {
        let Some(document::Response::Anchor(Response::Observed(value))) =
            self.send(1, Request::Read(query)).unwrap()
        else {
            panic!("expected an anchor sample")
        };
        value
    }

    fn paint(&mut self) {
        self.cx.update(|window, cx| window.draw(cx).clear(cx));
        self.cx.run_until_parked();
    }

    fn edit<T>(
        &mut self,
        f: impl FnOnce(&mut EditorState, &mut Window, &mut Context<EditorState>) -> T,
    ) -> T {
        self.cx.update(|window, cx| {
            let State::SourceEditor(state) = &self.view.read(cx).editors[&self.node].state else {
                unreachable!()
            };
            let state = state.clone();
            state.update(cx, |state, cx| f(state, window, cx))
        })
    }

    fn activate(&mut self) {
        self.cx.update(|window, _| window.activate_window());
        self.cx.run_until_parked();
        self.edit(|state, window, cx| state.focus(window, cx));
        self.paint();
    }

    fn assistance(
        &mut self,
        request: gpuio_protocol::editor_assistance::Request,
    ) -> Result<Option<document::Response>, document::Error> {
        self.cx.update(|window, cx| {
            self.view.update(cx, |view, cx| {
                view.editor_assistance_request(
                    self.handle.clone(),
                    self.node,
                    request,
                    42,
                    window,
                    cx,
                )
            })
        })
    }

    fn receipts(&mut self) -> Vec<(i64, document::Response)> {
        self.cx
            .update(|_, cx| {
                self.view
                    .read(cx)
                    .transport
                    .mailbox
                    .lock()
                    .unwrap()
                    .drain(128)
            })
            .into_iter()
            .filter_map(|event| match event {
                Event::EditorDocumentResponse(id, response) => {
                    assert!(!matches!(response, document::Response::Snapshot(_)));
                    Some((id, response))
                }
                Event::EditorEvent(..) => panic!("anchor observation copied source"),
                _ => None,
            })
            .collect()
    }
}

#[test]
fn initial_lexical_paints_on_first_attach_and_only_current_lexical_survives_remount() {
    let source = "é\r\nlet value = 7\n";
    let start = source.find("let").unwrap();
    let ink = 0x12_d4_87;
    let checked_ink = 0xf3_38_67;
    let highlight = |start: usize, foreground| document::HighlightSpan {
        start: start as i64,
        end: (start + 3) as i64,
        foreground,
    };
    let mut fixture = Fixture::open(document::Request::OpenWithLexical(
        "lexical".into(),
        source.into(),
        document::Backing::Unbacked,
        vec![highlight(start, ink)],
    ));
    let colors = |fixture: &mut Fixture| {
        fixture.cx.update(|window, cx| {
            window.draw(cx).clear(cx);
            let sprites = window.painted_monochrome_sprites();
            [ink, checked_ink].map(|foreground| {
                let expected: gpui::Hsla = gpui::rgb(foreground as u32).into();
                sprites.iter().any(|sprite| sprite.color == expected)
            })
        })
    };
    let set_layer = |fixture: &mut Fixture, revision, layer, span| {
        fixture.cx.update(|window, cx| {
            fixture.view.update(cx, |view, cx| {
                view.editors[&fixture.node]
                    .document_set_highlights(revision, layer, vec![span], window, cx)
                    .unwrap();
            });
        });
    };
    let remount = |fixture: &mut Fixture, generation| {
        fixture.apply(vec![
            Op::Splice(node(0, 1), 0, 1, vec![]),
            Op::Remove(fixture.node),
        ]);
        fixture.node = node(1, generation);
        fixture.apply(fixture.mount_ops());
    };

    assert_eq!(colors(&mut fixture), [true, false]);
    set_layer(
        &mut fixture,
        0,
        document::HighlightLayer::Semantic,
        highlight(start, checked_ink),
    );
    assert_eq!(colors(&mut fixture), [false, true]);
    remount(&mut fixture, 2);
    assert_eq!(colors(&mut fixture), [true, false]);
    fixture.activate();
    fixture.edit(|state, _, cx| {
        assert_eq!(state.bridge_revision(), 0);
        assert_eq!(state.value().as_ref(), source);
        assert!(state.bridge_select(start, start, cx));
    });
    fixture.cx.simulate_keystrokes("x");
    fixture.edit(|state, _, _| {
        assert_eq!(state.bridge_revision(), 1);
        assert_eq!(state.value().as_ref(), "é\r\nxlet value = 7\n");
    });
    assert_eq!(colors(&mut fixture), [false, false]);
    set_layer(
        &mut fixture,
        1,
        document::HighlightLayer::Lexical,
        highlight(start + 1, ink),
    );
    assert_eq!(colors(&mut fixture), [true, false]);
    fixture.edit(|state, window, cx| {
        state.replace_and_mark_text_in_range(None, "日", Some(0..1), window, cx);
        assert!(state.bridge_composition().is_some());
    });
    remount(&mut fixture, 3);
    fixture.edit(|state, _, _| {
        assert!(state.bridge_composition().is_none());
        assert_eq!(state.value().as_ref(), "é\r\nxlet value = 7\n");
    });
    assert_eq!(colors(&mut fixture), [false, false]);
}

fn observed(value: Observation) -> document::Response {
    document::Response::Anchor(Response::Observed(value))
}

#[test]
fn native_retained_anchor_tracks_directed_selection_scroll_resize_and_retirement() {
    use document::Error::{Busy, InvalidRange, StaleView};
    let text = format!(
        "λ🙂abcdefghijklmnopqrstuvwxyz\r\n{}",
        "the next native line\n".repeat(80)
    );
    let mut f = Fixture::new(&text);
    let caret = f.query(Target::Caret);
    let range = f.query(Target::Range(Range { start: 0, end: 2 }));
    let unpainted = Observation::Unavailable(Unavailable::Unpainted);
    assert_eq!(
        f.read(caret),
        Observation::Unavailable(Unavailable::Unfocused)
    );
    f.activate();

    let first = f.read(caret);
    let first_range = f.read(range);
    let Observation::Visible(caret_range, caret_bounds) = first else {
        panic!("{first:?}")
    };
    let Observation::Visible(_, range_bounds) = first_range else {
        panic!("{first_range:?}")
    };
    assert_eq!(caret_range, Range { start: 0, end: 0 });
    assert_eq!(caret_bounds.width, 0.);
    assert_eq!(caret_bounds.height, range_bounds.height);
    assert_eq!(caret_bounds.x, range_bounds.x);
    assert_eq!(caret_bounds.y, range_bounds.y);
    assert!(range_bounds.width > 0.);
    for ending in [1, 33] {
        let split = Query {
            target: Target::Range(Range {
                start: 0,
                end: ending,
            }),
            ..range
        };
        assert_eq!(f.send(2, Request::Read(split)), Err(InvalidRange));
    }

    f.wait_command(3, Request::AwaitChange(caret, first));
    assert_eq!(
        f.send(4, Request::AwaitChange(range, first_range)),
        Err(Busy)
    );
    f.wait_command(4, Request::CancelWait);
    assert!(f.receipts().is_empty());
    f.edit(|state, _, cx| assert!(state.bridge_select(6, 2, cx)));
    f.paint();
    let selected = f.read(caret);
    let Observation::Visible(head, selected_bounds) = selected else {
        panic!("{selected:?}")
    };
    assert_eq!(head.start, 2);
    assert_eq!(selected_bounds.revision, caret_bounds.revision);
    assert!(selected_bounds.x > caret_bounds.x);
    assert_eq!(f.receipts(), vec![(3, observed(selected))]);

    f.wait_command(5, Request::AwaitChange(range, first_range));
    assert_eq!(f.scroll_and_read(px(-420.), range), unpainted);
    f.paint();
    let clipped = Observation::Unavailable(Unavailable::Clipped);
    assert_eq!(f.read(range), clipped);
    assert_eq!(f.receipts(), vec![(5, observed(clipped))]);
    f.edit(|state, _, cx| state.set_scroll_offset(point(px(0.), px(0.)), cx));
    f.paint();
    assert_eq!(f.read(range), first_range);

    let wide = f.query(Target::Range(Range { start: 0, end: 30 }));
    let old_width = f.read(wide);
    assert!(matches!(old_width, Observation::Visible(..)));
    f.wait_command(6, Request::AwaitChange(wide, old_width));
    f.cx.simulate_resize(size(px(60.), px(180.)));
    f.paint();
    assert_eq!(f.read(wide), clipped);
    assert_eq!(f.receipts().first().map(|value| value.0), Some(6));
    f.cx.simulate_resize(size(px(440.), px(240.)));
    f.paint();
    assert_eq!(f.read(range), first_range);

    f.wait_command(7, Request::AwaitChange(range, first_range));
    f.wait_command(7, Request::CancelWait);
    assert_eq!(
        f.receipts(),
        vec![(7, document::Response::Anchor(Response::WaitCancelled))]
    );
    f.wait_command(8, Request::AwaitChange(range, first_range));
    f.apply(vec![
        Op::Splice(node(0, 1), 0, 1, vec![]),
        Op::Remove(f.node),
    ]);
    assert_eq!(
        f.receipts(),
        vec![(8, document::Response::Failed(StaleView))]
    );
    f.node = node(1, 2);
    f.apply(f.mount_ops());
    f.activate();
    assert_eq!(f.send(9, Request::Read(caret)), Err(StaleView));
    let reopened = f.query(Target::Caret);
    assert!(matches!(f.read(reopened), Observation::Visible(..)));
}

#[test]
fn native_retained_anchor_fences_inactive_hidden_disabled_and_marked_input() {
    let mut f = Fixture::new("");
    f.activate();
    let caret = f.query(Target::Caret);
    let first = f.read(caret);
    let Observation::Visible(_, bounds) = first else {
        panic!("{first:?}")
    };
    assert!(bounds.height > 0.);
    assert_eq!(bounds.width, 0.);
    f.wait_command(12, Request::AwaitChange(caret, first));
    f.cx.deactivate_window();
    f.cx.run_until_parked();
    let inactive = Observation::Unavailable(Unavailable::Unfocused);
    assert_eq!(f.read(caret), inactive);
    assert_eq!(f.receipts(), vec![(12, observed(inactive))]);

    f.activate();
    f.apply(vec![Op::SetStyle(
        node(0, 1),
        vec![Style::Fields(vec![Field::Display(3)])],
    )]);
    f.paint();
    assert_eq!(f.read(caret), Observation::Unavailable(Unavailable::Hidden));
    f.apply(vec![Op::SetStyle(node(0, 1), vec![])]);
    f.apply(vec![Op::SetEditor(f.node, editor_config(true))]);
    f.paint();
    assert_eq!(
        f.read(caret),
        Observation::Unavailable(Unavailable::Disabled)
    );
    f.apply(vec![Op::SetEditor(f.node, editor_config(false))]);
    f.activate();

    f.edit(|state, window, cx| {
        state.replace_and_mark_text_in_range(None, "日", Some(0..1), window, cx)
    });
    let current = f.query(Target::Caret);
    let before = f.edit(|state, _, _| {
        (
            state.value(),
            state.bridge_selection(),
            state.bridge_history_bytes(),
        )
    });
    assert_eq!(
        f.send(14, Request::Read(caret)),
        Err(document::Error::StaleRevision)
    );
    assert_eq!(
        f.read(current),
        Observation::Unavailable(Unavailable::Composing)
    );
    let after = f.edit(|state, _, _| {
        (
            state.value(),
            state.bridge_selection(),
            state.bridge_history_bytes(),
        )
    });
    assert_eq!(before, after);
    assert!(f.receipts().is_empty());
}

#[test]
fn native_retained_diagnostics_publish_atomic_paint_and_retire_exact_detail() {
    use document::Error::{InvalidRange, StaleRequest, StaleRevision};
    use gpuio_protocol::{
        editor_assistance as wire,
        editor_diagnostic::{Entry, Severity},
    };

    let mut f = Fixture::new("aλz\r\nend");
    f.activate();
    let ack = Ok(Some(document::Response::Assistance(wire::Response::Ack)));
    assert_eq!(
        f.assistance(wire::Request::Configure(wire::Mode::Enabled(Some(7)))),
        ack
    );
    let observe = |fixture: &mut Fixture| {
        let Some(document::Response::Assistance(wire::Response::Observed(observation))) =
            fixture.assistance(wire::Request::Await).unwrap()
        else {
            panic!("expected exact assistance request");
        };
        observation
    };
    let original = observe(&mut f);
    let entry = |start, end, severity| Entry {
        range: Range { start, end },
        severity,
        message: "details".into(),
    };
    let publish = |observation: &wire::Observation, entries| {
        wire::Request::PublishDiagnostics(
            observation.view_generation,
            observation.request_id,
            entries,
        )
    };
    let good = [
        entry(0, 3, Severity::Warning),
        entry(1, 4, Severity::Error),
        entry(6, 6, Severity::Info),
    ];
    let detail = |observation: &wire::Observation| Query {
        scope: Scope::Assistance(observation.view_generation, observation.context.revision),
        target: Target::Diagnostic(observation.request_id, 2, Range { start: 6, end: 6 }),
    };
    let source_before = f.edit(|state, _, _| {
        (
            state.value(),
            state.bridge_selection(),
            state.bridge_revision(),
            state.bridge_history_bytes(),
        )
    });
    for invalid in [entry(0, 2, Severity::Hint), entry(4, 5, Severity::Hint)] {
        let mut batch = good.to_vec();
        batch.push(invalid);
        assert_eq!(f.assistance(publish(&original, batch)), Err(InvalidRange));
    }
    assert_eq!(
        f.send(40, Request::Read(detail(&original))),
        Err(StaleRequest)
    );
    assert_eq!(f.assistance(publish(&original, good.to_vec())), ack);
    assert_eq!(
        f.assistance(publish(&original, Vec::new())),
        Err(StaleRequest)
    );
    f.paint();
    let point = f.read(detail(&original));
    let Observation::Visible(_, point_bounds) = point else {
        panic!("{point:?}")
    };
    assert_eq!(point_bounds.width, 0.);
    f.cx.update(|window, cx| {
        use gpui::Hsla;
        let colors = &gpui_base::Theme::global(cx).tokens.colors;
        let underlines = window.painted_underlines();
        assert_eq!(underlines.len(), 2, "{underlines:?}");
        assert!(
            underlines
                .iter()
                .any(|line| line.color == colors.destructive && line.color.a == 1.)
        );
        let marker = Hsla::from(gpui::rgb(0x1766ad));
        let scale = window.scale_factor();
        let markers: Vec<_> = window
            .painted_quads()
            .iter()
            .filter(|quad| quad.background == marker.into())
            .map(|quad| quad.bounds)
            .collect();
        assert_eq!(markers.len(), 1, "{markers:?}");
        // The quad snaps to a physical pixel while the anchor uses logical coordinates.
        assert!(
            (f64::from(markers[0].left()) - point_bounds.x * f64::from(scale)).abs() <= 0.51,
            "{markers:?} point x {} scale {scale}",
            point_bounds.x
        );
    });
    assert_eq!(f.assistance(wire::Request::Trigger), ack);
    let second = observe(&mut f);
    f.wait_command(41, Request::AwaitChange(detail(&original), point));
    assert_eq!(f.assistance(publish(&second, Vec::new())), ack);
    f.paint();
    assert_eq!(
        f.receipts(),
        vec![(41, document::Response::Failed(StaleRequest))]
    );
    assert_eq!(
        f.send(43, Request::Read(detail(&original))),
        Err(StaleRequest)
    );
    f.cx.update(|window, _| assert!(window.painted_underlines().is_empty()));
    let unchanged = f.edit(|state, _, _| {
        (
            state.value(),
            state.bridge_selection(),
            state.bridge_revision(),
            state.bridge_history_bytes(),
        )
    });
    assert_eq!(source_before, unchanged);

    assert_eq!(f.assistance(wire::Request::Trigger), ack);
    let third = observe(&mut f);
    assert_eq!(f.assistance(publish(&third, good.to_vec())), ack);
    let next = f.read(detail(&third));
    f.wait_command(44, Request::AwaitChange(detail(&third), next));
    f.edit(|state, window, cx| state.replace_text_in_range(Some(0..0), "x", window, cx));
    f.paint();
    assert_eq!(
        f.receipts(),
        vec![(44, document::Response::Failed(StaleRevision))]
    );
    f.cx.update(|window, _| assert!(window.painted_underlines().is_empty()));
}

#[path = "editor_completion_test.rs"]
mod completion;

#[path = "editor_information_test.rs"]
mod information;
