//! Exercise the exact completion owner with rendered anchors and native input.
use super::*;
use gpuio_protocol::{
    editor_assistance as wire,
    editor_completion::{Candidate, DescribedCandidate},
};

const ACK: Option<document::Response> = Some(document::Response::Assistance(wire::Response::Ack));

impl Fixture {
    fn observe_completion(&mut self) -> wire::Observation {
        assert_eq!(self.assistance(wire::Request::Trigger), Ok(ACK));
        let Some(document::Response::Assistance(wire::Response::Observed(value))) =
            self.assistance(wire::Request::Await).unwrap()
        else {
            panic!("missing current observation")
        };
        value
    }

    fn present(
        &mut self,
        at: &wire::Observation,
        candidates: Vec<Candidate>,
    ) -> Result<Option<document::Response>, document::Error> {
        self.assistance(wire::Request::PresentCompletion(
            at.view_generation,
            at.request_id,
            candidates,
        ))
    }

    fn present_described(
        &mut self,
        at: &wire::Observation,
        options: Vec<DescribedCandidate>,
    ) -> Result<Option<document::Response>, document::Error> {
        self.assistance(wire::Request::PresentDescribedCompletion(
            at.view_generation,
            at.request_id,
            options,
        ))
    }

    fn present_with_editor_strip(
        &mut self,
        at: &wire::Observation,
        options: Vec<DescribedCandidate>,
    ) -> Result<Option<document::Response>, document::Error> {
        self.assistance(wire::Request::PresentCompletionWithEditorStrip(
            at.view_generation,
            at.request_id,
            options,
        ))
    }

    fn completion_open(&mut self) -> bool {
        self.cx
            .update(|_, cx| self.view.read(cx).completion.is_some())
    }

    fn scroll_completion_past_caret(&mut self, clip: NodeId) -> gpui::Bounds<Pixels> {
        use gpui_base::input::BridgeAnchorUnavailable;

        self.cx.update(|window, cx| {
            let scroll = &self.view.read(cx).scrolls[&clip].handle;
            scroll.set_offset(point(px(0.), px(-72.)));
            assert_eq!(scroll.offset().y, px(-72.));
            window.refresh();
        });
        self.paint();
        self.edit(|editor, window, cx| {
            assert!(editor.focus_handle(cx).is_focused(window));
            let (anchor, head) = editor.bridge_selection();
            assert_eq!(anchor, head);
            assert_eq!(
                editor.bridge_anchor_geometry(&(head..head), window),
                Err(BridgeAnchorUnavailable::Clipped)
            );
            editor.bridge_anchor_viewport(window).unwrap()
        })
    }

    fn painted_completion_row(&mut self) -> gpui::Bounds<Pixels> {
        self.cx.update(|_, cx| {
            let (_, row) = self
                .view
                .read(cx)
                .completion
                .as_ref()
                .unwrap()
                .painted_active_row()
                .unwrap();
            fully_painted_row(row)
        })
    }

    fn keys(&mut self, keys: &str) {
        self.cx.simulate_keystrokes(keys);
        self.paint();
    }

    fn state(&mut self) -> (String, (usize, usize), i64, usize) {
        self.edit(|state, _, _| {
            (
                state.value().to_string(),
                state.bridge_selection(),
                state.bridge_revision(),
                state.bridge_history_bytes(),
            )
        })
    }
}

fn candidate(replacement: &str, selection: (i64, i64)) -> Candidate {
    Candidate {
        label: "Identifier".into(),
        edit: document::Edit {
            start: 3,
            end: 4,
            replacement: replacement.into(),
        },
        selection: EditorSelection {
            anchor: selection.0,
            head: selection.1,
        },
    }
}

#[test]
fn completion_acceptance_uses_the_atomic_edit_and_keeps_native_focus() {
    let mut f = Fixture::new("λ c");
    f.activate();
    f.edit(|state, _, cx| assert!(state.bridge_select(4, 4, cx)));
    f.paint();
    assert_eq!(
        f.assistance(wire::Request::Configure(wire::Mode::Enabled(Some(7)))),
        Ok(ACK)
    );
    let before = f.state();
    let undo = if cfg!(target_os = "macos") {
        "cmd-z"
    } else {
        "ctrl-z"
    };
    for keys in ["down enter", "down tab"] {
        let current = f.observe_completion();
        let rows = vec![candidate("first", (8, 8)), candidate("café", (8, 3))];
        assert_eq!(f.present(&current, rows), Ok(ACK));
        f.paint();
        assert!(f.completion_open());
        assert_eq!(f.state().0, before.0);
        assert_eq!(f.state().1, before.1);
        f.keys(keys);
        assert!(!f.completion_open());
        assert_eq!(f.state().0, "λ café");
        assert_eq!(f.state().1, (8, 3));
        f.edit(|state, window, cx| assert!(state.focus_handle(cx).is_focused(window)));
        f.keys(undo);
        assert_eq!(f.state().0, before.0);
        assert_eq!(f.state().1, before.1);
    }

    let current = f.observe_completion();
    assert_eq!(
        f.present(&current, vec![candidate("café", (8, 8))]),
        Ok(ACK)
    );
    f.paint();
    let row = f.cx.update(|_, cx| {
        f.view
            .read(cx)
            .completion
            .as_ref()
            .unwrap()
            .painted_row("0")
            .unwrap()
    });
    assert!(row.size.width > px(250.));
    f.cx.simulate_click(
        point(row.right() - px(8.), row.top() + row.size.height / 2.),
        gpui::Modifiers::default(),
    );
    f.paint();
    assert_eq!(f.state().0, "λ café");
    f.keys(if cfg!(target_os = "macos") {
        "cmd-z"
    } else {
        "ctrl-z"
    });
    assert_eq!(f.state().0, before.0);

    let before = f.state();
    for key in ["enter", "tab"] {
        let current = f.observe_completion();
        assert_eq!(f.present(&current, vec![candidate("é", (4, 4))]), Ok(ACK));
        f.paint();
        f.keys(key);
        assert!(!f.completion_open());
        assert_eq!(
            f.state(),
            before,
            "refused completion preserves text, selection and undo without indenting"
        );
    }
    let current = f.observe_completion();
    assert_eq!(
        f.present(&current, vec![candidate("café", (8, 8))]),
        Ok(ACK)
    );
    f.paint();
    f.keys("escape");
    assert!(!f.completion_open());
    assert_eq!(f.state(), before);
    f.keys("enter");
    assert_eq!(f.state().0, "λ c\n");
}

fn path_option(range: std::ops::Range<usize>, replacement: &str) -> DescribedCandidate {
    let caret = (range.start + replacement.len()) as i64;
    DescribedCandidate {
        candidate: Candidate {
            label: replacement.into(),
            edit: document::Edit {
                start: range.start as i64,
                end: range.end as i64,
                replacement: replacement.into(),
            },
            selection: EditorSelection {
                anchor: caret,
                head: caret,
            },
        },
        detail: Some("Authorized path".into()),
    }
}

fn fully_painted_row(row: crate::host::choice_popup::OptionProbe) -> gpui::Bounds<Pixels> {
    assert_eq!(row.bounds.size.height, px(26.));
    // A complete row can exactly meet the clip's bottom and right edges.
    assert_eq!(
        row.bounds.intersect(&row.paint_clip),
        row.bounds,
        "the laid-out row is clipped by {:?}",
        row.paint_clip
    );
    row.bounds
}

#[test]
fn styled_completion_keeps_a_full_clickable_row_in_a_small_editor() {
    use gpuio_protocol::{
        ResourceId,
        editor_completion::{Appearance, Placement},
    };

    let mut f = Fixture::new("λ c");
    let narrow_editor = |width, height| {
        vec![
            Style::Width(Length::Px(width)),
            Style::Height(Length::Px(height)),
            Style::Shrink(0.),
        ]
    };
    let appearance = Appearance {
        choice: ChoiceAppearance {
            popup_width: 330.,
            row_height: 26.,
            max_visible_rows: 6,
            option_style: vec![Style::State(
                1,
                vec![Field::Foreground(Color::Rgba(0x86ddc8ff))],
            )],
            ..Default::default()
        },
        label: "Choices".into(),
        inset: 7.,
        max_height: 180.,
        heading_style: vec![Style::Fields(vec![Field::FontSize(11.)])],
        detail_style: vec![],
        heading_icon: ResourceId::from_parts(1, 99),
    };
    let present = |f: &mut Fixture, at: wire::Observation| {
        let rows = (0..8)
            .map(|i| DescribedCandidate {
                candidate: candidate(&format!("value_{i}"), (10, 10)),
                detail: Some("Captured declaration with a longer type signature".into()),
            })
            .collect();
        f.assistance(wire::Request::PresentStyledCompletion(
            at.view_generation,
            at.request_id,
            Placement::CaretOrEditorStrip,
            appearance.clone(),
            rows,
        ))
    };

    f.apply(vec![Op::SetStyle(f.node, narrow_editor(235., 108.))]);
    f.activate();
    f.edit(|state, _, cx| assert!(state.bridge_select(4, 4, cx)));
    f.paint();
    assert_eq!(
        f.assistance(wire::Request::Configure(wire::Mode::Enabled(Some(7)))),
        Ok(ACK)
    );
    let before = f.state();
    let at = f.observe_completion();
    assert_eq!(present(&mut f, at), Ok(ACK));
    f.paint();
    for _ in 0..7 {
        f.keys("down");
    }
    let bounds = f.cx.update(|_, cx| {
        let view = f.view.read(cx);
        let (id, row) = view
            .completion
            .as_ref()
            .unwrap()
            .painted_active_row()
            .unwrap();
        assert_eq!(id, "7");
        assert_eq!(row.color, gpui::Hsla::from(gpui::rgba(0x86ddc8ff)));
        let row = fully_painted_row(row);
        let viewport = view.editors[&f.node].input_bounds(cx);
        assert!(row.is_contained_within(&viewport));
        assert!(row.left() >= viewport.left() + px(12.));
        assert!(row.right() <= viewport.right() - px(12.));
        row
    });
    f.cx.simulate_click(bounds.center(), gpui::Modifiers::default());
    f.paint();
    assert!(!f.completion_open());
    assert_eq!(f.state().0, "λ value_7");
    assert_eq!(f.state().1, (10, 10));
    f.edit(|editor, window, cx| assert!(editor.focus_handle(cx).is_focused(window)));
    f.keys(if cfg!(target_os = "macos") {
        "cmd-z"
    } else {
        "ctrl-z"
    });
    assert_eq!(f.state().0, before.0);
    assert_eq!(f.state().1, before.1);

    f.apply(vec![Op::SetStyle(f.node, narrow_editor(90., 70.))]);
    f.paint();
    let at = f.observe_completion();
    assert_eq!(present(&mut f, at), Err(document::Error::ViewHidden));
    assert!(!f.completion_open());
    assert_eq!(f.state().0, before.0);
}

#[test]
fn path_completion_in_a_split_editor_keeps_full_rows_clickable() {
    let source = "(* é 😀 *)\r\nlet origin = \"src/helpe\"\r\n";
    let start = source.find("src/helpe").unwrap();
    let end = start + "src/helpe".len();
    let mut f = Fixture::new(source);
    let inspector = node(2, 1);
    f.cx.simulate_resize(size(px(690.), px(260.)));
    f.apply(vec![
        Op::SetStyle(
            node(0, 1),
            vec![Style::Fields(vec![Field::Display(1), Field::Direction(0)])],
        ),
        Op::Create(
            inspector,
            Kind::Button,
            "Inspector".into(),
            Some(gpuio_protocol::HandlerId::from_parts(2, 1).unwrap()),
        ),
        Op::SetStyle(
            inspector,
            vec![
                Style::Width(Length::Px(200.)),
                Style::Height(Length::Px(155.)),
            ],
        ),
        Op::Splice(node(0, 1), 1, 0, vec![inspector]),
    ]);
    let undo = if cfg!(target_os = "macos") {
        "cmd-z"
    } else {
        "ctrl-z"
    };
    for (width, height, last) in [(430., 155., 0), (235., 108., 7)] {
        f.apply(vec![Op::SetStyle(
            f.node,
            vec![
                Style::Width(Length::Px(width)),
                Style::Height(Length::Px(height)),
                Style::Shrink(0.),
            ],
        )]);
        f.activate();
        f.edit(|state, _, cx| assert!(state.bridge_select(end, end, cx)));
        f.paint();
        assert_eq!(
            f.assistance(wire::Request::Configure(wire::Mode::Enabled(Some(7)))),
            Ok(ACK)
        );
        let rows: Vec<_> = (0..=last)
            .map(|index| path_option(start..end, &format!("src/helpers_{index}.chatml")))
            .collect();
        let wanted = &rows[last].candidate.edit.replacement;
        let current = f.observe_completion();
        assert_eq!(f.present_described(&current, rows.clone()), Ok(ACK));
        f.paint();
        for _ in 0..last {
            f.keys("down");
        }
        let (editor, row, inspector) = f.cx.update(|_, cx| {
            let view = f.view.read(cx);
            let (active, row) = view
                .completion
                .as_ref()
                .unwrap()
                .painted_active_row()
                .unwrap();
            assert_eq!(active, last.to_string());
            let inspector_bounds = view.probes.borrow()[&inspector].bounds;
            (
                view.editors[&f.node].input_bounds(cx),
                fully_painted_row(row),
                inspector_bounds,
            )
        });
        assert!(
            row.is_contained_within(&editor) && row.right() <= inspector.left(),
            "painted row {row:?} extends into the Inspector outside {editor:?}"
        );
        if last == 0 {
            assert!(row.size.width >= px(320.));
            let state = f.state();
            let sibling_point = point(inspector.left() + px(6.), row.center().y);
            assert!(inspector.contains(&sibling_point));
            f.cx.simulate_click(sibling_point, gpui::Modifiers::default());
            f.paint();
            assert!(!f.completion_open());
            assert_eq!(f.state(), state);
            f.activate();
            let current = f.observe_completion();
            assert_eq!(f.present_described(&current, rows.clone()), Ok(ACK));
            f.paint();
        } else {
            assert!(row.size.width > px(145.) && row.size.width < px(235.));
        }
        let row = f.cx.update(|_, cx| {
            let view = f.view.read(cx);
            let (_, row) = view
                .completion
                .as_ref()
                .unwrap()
                .painted_active_row()
                .unwrap();
            fully_painted_row(row)
        });
        f.cx.simulate_click(row.center(), gpui::Modifiers::default());
        f.paint();
        assert!(!f.completion_open());
        assert_eq!(f.state().0, source.replacen("src/helpe", wanted, 1));
        let caret = start + wanted.len();
        assert_eq!(f.state().1, (caret, caret));
        f.edit(|state, window, cx| assert!(state.focus_handle(cx).is_focused(window)));
        f.keys(undo);
        assert_eq!((f.state().0, f.state().1), (source.into(), (end, end)));
    }
}

#[test]
fn completion_retires_when_a_nested_clip_cannot_show_a_full_row() {
    let source = "src/helpe";
    let mut f = Fixture::new(source);
    let clip = node(2, 1);
    let viewport_style = |height| {
        vec![
            Style::Width(Length::Px(340.)),
            Style::Height(Length::Px(height)),
            Style::Fields(vec![
                Field::Display(1),
                Field::Direction(1),
                Field::OverflowY(3),
            ]),
        ]
    };
    f.apply(vec![
        Op::Create(clip, Kind::Container, "".into(), None),
        Op::SetStyle(clip, viewport_style(50.)),
        Op::Splice(node(0, 1), 0, 1, vec![clip]),
        Op::Splice(clip, 0, 0, vec![f.node]),
        Op::SetStyle(
            f.node,
            vec![
                Style::Width(Length::Px(340.)),
                Style::Height(Length::Px(155.)),
                Style::Shrink(0.),
            ],
        ),
    ]);
    f.activate();
    let end = source.len();
    f.edit(|state, _, cx| assert!(state.bridge_select(end, end, cx)));
    f.paint();
    assert_eq!(
        f.assistance(wire::Request::Configure(wire::Mode::Enabled(Some(7)))),
        Ok(ACK)
    );
    let candidate = path_option(0..end, "src/helpers.chatml");
    let before = f.state();
    let current = f.observe_completion();
    assert_eq!(
        f.present_described(&current, vec![candidate.clone()]),
        Err(document::Error::ViewHidden)
    );
    assert!(!f.completion_open());
    assert_eq!(f.state(), before);
    // A plain row needs no descriptive heading and still fits this viewport.
    assert_eq!(
        f.present(&current, vec![candidate.candidate.clone()]),
        Ok(ACK)
    );
    f.paint();
    f.cx.update(|_, cx| {
        let view = f.view.read(cx);
        let (_, row) = view
            .completion
            .as_ref()
            .unwrap()
            .painted_active_row()
            .unwrap();
        assert!(fully_painted_row(row).is_contained_within(&view.probes.borrow()[&clip].bounds));
    });
    f.keys("escape");

    f.apply(vec![Op::SetStyle(clip, viewport_style(108.))]);
    f.paint();
    let current = f.observe_completion();
    assert_eq!(
        f.present_described(&current, vec![candidate.clone()]),
        Ok(ACK)
    );
    f.paint();
    f.cx.update(|window, cx| {
        let view = f.view.read(cx);
        let handle = &view.scrolls[&clip].handle;
        handle.set_offset(point(px(0.), px(-36.)));
        assert_eq!(handle.offset().y, px(-36.));
        window.refresh();
    });
    f.paint();
    assert!(!f.completion_open());
    assert_eq!(f.state(), before);

    f.cx.update(|window, cx| {
        f.view.read(cx).scrolls[&clip]
            .handle
            .set_offset(Default::default());
        window.refresh();
    });
    f.paint();
    let current = f.observe_completion();
    assert_eq!(f.present_described(&current, vec![candidate]), Ok(ACK));
    f.paint();
    f.apply(vec![Op::SetStyle(clip, viewport_style(50.))]);
    f.paint();
    assert!(!f.completion_open());
    assert_eq!(f.state(), before);
    // The completion no longer intercepts Tab or Enter, including after reflow.
    f.cx.update(|window, cx| {
        f.view.update(cx, |view, cx| {
            assert!(!view.completion_key(&gpui::Keystroke::parse("tab").unwrap(), window, cx));
        });
    });
    f.keys("enter");
    assert_eq!(f.state().0, "src/helpe\n");
}

#[test]
fn completion_editor_strip_requires_a_current_painted_viewport() {
    use document::Error::{StaleRequest, ViewHidden};
    use gpui_base::input::BridgeAnchorUnavailable;
    use gpuio_protocol::{HandlerId, input};

    let source = "λ c\nnext line";
    let mut f = Fixture::new(source);
    let clip = node(2, 1);
    let sibling = node(3, 1);
    let sibling_handler = HandlerId::from_parts(3, 1).unwrap();
    let viewport_style = |width, height| {
        vec![
            Style::Width(Length::Px(width)),
            Style::Height(Length::Px(height)),
            Style::Fields(vec![
                Field::Display(1),
                Field::Direction(1),
                Field::OverflowX(1),
                Field::OverflowY(3),
            ]),
        ]
    };
    f.apply(vec![
        Op::Create(clip, Kind::Container, "".into(), None),
        Op::SetStyle(clip, viewport_style(340., 145.)),
        Op::Create(sibling, Kind::InputRegion, "".into(), Some(sibling_handler)),
        Op::SetInputRegion(
            sibling,
            input::Config {
                label: "Adjacent pointer target".into(),
                disabled: false,
                focus: input::Focus::None,
                subscriptions: vec![input::Subscription {
                    kind: input::Kind::MouseDown,
                    phase: input::Phase::Bubble,
                    policy: input::Policy::PreventDefault,
                }],
            },
        ),
        Op::SetStyle(
            sibling,
            vec![Style::Fields(vec![
                Field::Position(1),
                Field::Left(Length::Px(210.)),
                Field::Top(Length::Px(0.)),
                Field::Width(Length::Px(130.)),
                Field::Height(Length::Px(145.)),
            ])],
        ),
        Op::Splice(node(0, 1), 0, 1, vec![clip, sibling]),
        Op::Splice(clip, 0, 0, vec![f.node]),
        Op::SetStyle(
            f.node,
            vec![
                Style::Width(Length::Px(340.)),
                Style::Height(Length::Px(280.)),
                Style::Shrink(0.),
            ],
        ),
    ]);
    f.activate();
    f.edit(|state, _, cx| assert!(state.bridge_select(4, 4, cx)));
    f.paint();
    assert_eq!(
        f.assistance(wire::Request::Configure(wire::Mode::Enabled(Some(7)))),
        Ok(ACK)
    );
    let before = f.state();
    let row = path_option(3..4, "café");

    let current = f.observe_completion();
    assert_eq!(
        f.present_with_editor_strip(&current, vec![row.clone()]),
        Ok(ACK),
        "the opt-in also admits the ordinary visible caret"
    );
    f.paint();
    f.keys("escape");
    assert_eq!(f.state(), before);

    let viewport = f.scroll_completion_past_caret(clip);
    let current = f.observe_completion();
    assert_eq!(
        f.present_described(&current, vec![row.clone()]),
        Err(ViewHidden)
    );
    assert_eq!(
        f.present_with_editor_strip(&current, vec![row.clone()]),
        Ok(ACK)
    );
    f.paint();
    let painted = f.painted_completion_row();
    assert!(painted.is_contained_within(&viewport));
    assert!(painted.top() - viewport.top() <= px(32.));
    assert!(viewport.right() - painted.right() <= px(32.));
    assert_eq!(f.state(), before);
    f.keys("tab");
    assert_eq!(f.state().0, "λ café\nnext line");
    assert_eq!(f.state().1, (8, 8));
    f.edit(|state, window, cx| assert!(state.focus_handle(cx).is_focused(window)));
    f.keys(if cfg!(target_os = "macos") {
        "cmd-z"
    } else {
        "ctrl-z"
    });
    assert_eq!(f.state().0, before.0);
    assert_eq!(f.state().1, before.1);
    assert_eq!(
        f.present_with_editor_strip(&current, vec![row.clone()]),
        Err(StaleRequest)
    );

    f.scroll_completion_past_caret(clip);
    let current = f.observe_completion();
    assert_eq!(
        f.present_with_editor_strip(&current, vec![row.clone()]),
        Ok(ACK)
    );
    f.paint();
    let old_row = f.painted_completion_row();
    let trailing_point = point(old_row.right() - px(8.), old_row.center().y);
    let (painted, viewport, sibling_observations) = f.cx.update(|window, cx| {
        // App::flush_effects also draws dirty windows in test mode. Sample the first
        // frame and dispatch its pointer event inside the same update as the reflow.
        f.view.update(cx, |view, cx| {
            apply_ops(view, vec![Op::SetStyle(clip, viewport_style(210., 145.))], window, cx);
        });
        window.refresh();
        window.draw(cx).clear(cx);
        let (painted, viewport) = {
            let view = f.view.read(cx);
            let State::SourceEditor(editor) = &view.editors[&f.node].state else {
                unreachable!()
            };
            let editor = editor.read(cx);
            assert_eq!(
                editor.bridge_anchor_geometry(&(4..4), window),
                Err(BridgeAnchorUnavailable::Clipped)
            );
            let viewport = editor.bridge_anchor_viewport(window).unwrap();
            let painted = view.completion.as_ref().and_then(|offer| offer.painted_row("0"));
            (painted, viewport)
        };
        assert!(!viewport.contains(&trailing_point));
        let modifiers = gpui::Modifiers::default();
        let button = gpui::MouseButton::Left;
        window.dispatch_event(gpui::PlatformInput::MouseDown(gpui::MouseDownEvent {
            position: trailing_point, modifiers, button, click_count: 1, first_mouse: false,
        }), cx);
        window.dispatch_event(gpui::PlatformInput::MouseUp(gpui::MouseUpEvent {
            position: trailing_point, modifiers, button, click_count: 1,
        }), cx);
        let sibling_observations = f.view.read(cx).transport.mailbox.lock().unwrap().drain(128)
            .into_iter().filter(|event| {
                matches!(event, Event::InputObserved(_, node, handler, _, input::Event::MouseDown(_))
                    if *node == sibling && *handler == sibling_handler)
            }).count();
        (painted, viewport, sibling_observations)
    });
    let after_click = f.state();
    assert!(
        sibling_observations == 1
            && after_click.0 == before.0
            && after_click.1 == before.1
            && painted.is_none_or(|row| row.intersect(&viewport) == row),
        "first frame exposed an obsolete completion row: old={old_row:?}, row={painted:?}, viewport={viewport:?}, point={trailing_point:?}, sibling presses={sibling_observations}, source changed={}, selection changed={}",
        after_click.0 != before.0,
        after_click.1 != before.1,
    );

    // A click outside the current offer closes it. Re-open on the reflowed editor.
    let current = f.observe_completion();
    assert_eq!(
        f.present_with_editor_strip(&current, vec![row.clone()]),
        Ok(ACK)
    );
    f.paint();
    let relocated = f.painted_completion_row();
    assert_eq!(relocated.intersect(&viewport), relocated);
    f.cx.simulate_click(relocated.center(), gpui::Modifiers::default());
    assert_eq!(f.state().0, "λ café\nnext line");
    assert_eq!(f.state().1, (8, 8));
    f.keys(if cfg!(target_os = "macos") {
        "cmd-z"
    } else {
        "ctrl-z"
    });
    assert_eq!(f.state().0, before.0);
    assert_eq!(f.state().1, before.1);

    f.scroll_completion_past_caret(clip);
    let current = f.observe_completion();
    assert_eq!(f.present_with_editor_strip(&current, vec![row]), Ok(ACK));
    f.paint();
    f.apply(vec![Op::SetStyle(clip, viewport_style(210., 42.))]);
    f.paint();
    assert!(!f.completion_open());
    f.keys("enter");
    assert_eq!(f.state().0, "λ c\n\nnext line");
}

#[test]
fn completion_editor_strip_follows_a_nested_deferred_editor() {
    use gpuio_protocol::{
        HandlerId,
        v1::{FocusScopeConfig, OverlayConfig, OverlayKind},
    };

    let mut f = Fixture::new("λ c\nnext line");
    let outer = node(2, 1);
    let inner = node(3, 1);
    let clip = node(4, 1);
    let mut ops = Vec::new();
    for (dialog, label, handler) in [(outer, "Outer dialog", 2), (inner, "Editor dialog", 3)] {
        ops.extend([
            Op::Create(
                dialog,
                Kind::FocusScope,
                "".into(),
                HandlerId::from_parts(handler, 1),
            ),
            Op::SetFocusScope(
                dialog,
                FocusScopeConfig {
                    trap: true,
                    auto_focus: true,
                    restore_focus: true,
                },
            ),
            Op::SetOverlay(
                dialog,
                Some(OverlayConfig {
                    kind: OverlayKind::Dialog,
                    label: label.into(),
                    width: 320.,
                    dismiss_on_escape: true,
                    dismiss_on_outside_pointer: false,
                }),
            ),
        ]);
    }
    ops.extend([
        Op::Create(clip, Kind::Container, "".into(), None),
        Op::SetStyle(
            clip,
            vec![
                Style::Height(Length::Px(120.)),
                Style::Fields(vec![
                    Field::Display(1),
                    Field::Direction(1),
                    Field::OverflowY(3),
                ]),
            ],
        ),
        Op::Splice(node(0, 1), 0, 1, vec![outer]),
        Op::Splice(outer, 0, 0, vec![inner]),
        Op::Splice(inner, 0, 0, vec![clip]),
        Op::Splice(clip, 0, 0, vec![f.node]),
        Op::SetStyle(
            f.node,
            vec![Style::Height(Length::Px(280.)), Style::Shrink(0.)],
        ),
    ]);
    f.apply(ops);
    f.activate();
    f.edit(|state, _, cx| assert!(state.bridge_select(4, 4, cx)));
    f.paint();
    assert_eq!(
        f.assistance(wire::Request::Configure(wire::Mode::Enabled(Some(7)))),
        Ok(ACK)
    );
    let viewport = f.scroll_completion_past_caret(clip);

    let current = f.observe_completion();
    assert_eq!(
        f.present_with_editor_strip(&current, vec![path_option(3..4, "café")]),
        Ok(ACK)
    );
    f.paint();
    let row = f.painted_completion_row();
    assert_eq!(row.intersect(&viewport), row);
    f.cx.simulate_click(row.center(), gpui::Modifiers::default());
    assert_eq!(f.state().0, "λ café\nnext line");
}

#[test]
fn completion_retires_exact_request_and_allows_native_marked_text() {
    use document::Error::{Composing, InvalidRange, NotEditable, StaleRequest, ViewHidden};
    let mut f = Fixture::new("λ c");
    f.activate();
    assert_eq!(
        f.assistance(wire::Request::Configure(wire::Mode::Enabled(None))),
        Ok(ACK)
    );
    let row = candidate("é", (5, 5));
    let stale = f.observe_completion();
    f.edit(|state, _, cx| assert!(state.bridge_select(4, 4, cx)));
    f.paint();
    assert_eq!(f.present(&stale, vec![row.clone()]), Err(StaleRequest));
    let old = f.observe_completion();
    let current = f.observe_completion();
    assert_eq!(f.present(&old, vec![row.clone()]), Err(StaleRequest));
    let mut split_scalar = row.clone();
    split_scalar.edit.start = 1;
    let before = f.state();
    assert_eq!(f.present(&current, vec![split_scalar]), Err(InvalidRange));
    assert_eq!(f.state(), before);
    assert_eq!(f.present(&current, vec![row.clone()]), Ok(ACK));
    f.paint();
    assert!(f.completion_open());

    let current = f.observe_completion();
    assert!(
        !f.completion_open(),
        "same-revision trigger supersedes the offer"
    );
    assert_eq!(f.present(&current, vec![row.clone()]), Ok(ACK));
    assert_eq!(
        f.assistance(wire::Request::DismissCompletion(
            old.view_generation,
            old.request_id
        )),
        Err(StaleRequest)
    );
    assert!(f.completion_open());
    let dismiss = wire::Request::DismissCompletion(current.view_generation, current.request_id);
    assert_eq!(f.assistance(dismiss.clone()), Ok(ACK));
    assert_eq!(f.assistance(dismiss), Err(StaleRequest));
    assert!(!f.completion_open());
    assert_eq!(f.present(&current, vec![row.clone()]), Err(StaleRequest));

    let current = f.observe_completion();
    assert_eq!(f.present(&current, vec![row.clone()]), Ok(ACK));
    f.edit(|state, window, cx| {
        state.replace_and_mark_text_in_range(None, "日", Some(0..1), window, cx);
    });
    f.paint();
    assert!(!f.completion_open());
    assert_eq!(f.present(&current, vec![row.clone()]), Err(StaleRequest));
    let marked = f.observe_completion();
    let before = f.state();
    let composition = f.edit(|state, _, _| state.bridge_composition()).unwrap();
    assert_eq!(f.present(&marked, vec![row.clone()]), Err(Composing));
    assert_eq!(f.state(), before);
    assert_eq!(
        f.edit(|state, _, _| state.bridge_composition()),
        Some(composition)
    );
    f.edit(|state, window, cx| state.unmark_text(window, cx));

    f.apply(vec![Op::SetEditor(f.node, editor_config(true))]);
    f.paint();
    let disabled = f.observe_completion();
    assert_eq!(f.present(&disabled, vec![row.clone()]), Err(NotEditable));
    f.apply(vec![Op::SetEditor(f.node, editor_config(false))]);
    f.activate();
    f.apply(vec![Op::SetStyle(
        node(0, 1),
        vec![Style::Fields(vec![Field::Display(3)])],
    )]);
    f.paint();
    let hidden = f.observe_completion();
    assert_eq!(f.present(&hidden, vec![row.clone()]), Err(ViewHidden));
    f.apply(vec![Op::SetStyle(node(0, 1), vec![])]);
    f.activate();
    let old = f.observe_completion();
    f.apply(vec![
        Op::Splice(node(0, 1), 0, 1, vec![]),
        Op::Remove(f.node),
    ]);
    f.node = node(1, 2);
    f.apply(f.mount_ops());
    f.activate();
    assert_eq!(
        f.assistance(wire::Request::Configure(wire::Mode::Enabled(None))),
        Ok(ACK)
    );
    let current = f.observe_completion();
    assert_ne!(current.view_generation, old.view_generation);
    assert_eq!(f.present(&old, vec![row]), Err(StaleRequest));
    assert!(!f.completion_open());
}
