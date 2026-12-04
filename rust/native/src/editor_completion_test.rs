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

    fn completion_open(&mut self) -> bool {
        self.cx
            .update(|_, cx| self.view.read(cx).completion.is_some())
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
