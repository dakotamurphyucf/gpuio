//! Exercise the exact completion owner with rendered anchors and native input.
use super::*;
use gpuio_protocol::{editor_assistance as wire, editor_completion::Candidate};

const ACK: Option<document::Response> = Some(document::Response::Assistance(wire::Response::Ack));

impl Fixture {
    fn completion_request(
        &mut self,
        request: wire::Request,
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

    fn observe_completion(&mut self) -> wire::Observation {
        assert_eq!(self.completion_request(wire::Request::Trigger), Ok(ACK));
        let Some(document::Response::Assistance(wire::Response::Observed(value))) =
            self.completion_request(wire::Request::Await).unwrap()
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
        self.completion_request(wire::Request::PresentCompletion(
            at.view_generation,
            at.request_id,
            candidates,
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
        f.completion_request(wire::Request::Configure(wire::Mode::Enabled(Some(7)))),
        Ok(ACK)
    );
    let current = f.observe_completion();
    let before = f.state();
    let rows = vec![candidate("first", (8, 8)), candidate("café", (8, 3))];
    assert_eq!(f.present(&current, rows), Ok(ACK));
    f.paint();
    assert!(f.completion_open());
    assert_eq!(f.state(), before);
    f.keys("down enter");
    assert!(!f.completion_open());
    assert_eq!(f.state().0, "λ café");
    assert_eq!(f.state().1, (8, 3));
    f.edit(|state, window, cx| assert!(state.focus_handle(cx).is_focused(window)));
    f.keys(if cfg!(target_os = "macos") {
        "cmd-z"
    } else {
        "ctrl-z"
    });
    assert_eq!(f.state().0, before.0);
    assert_eq!(f.state().1, before.1);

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

    let current = f.observe_completion();
    let before = f.state();
    assert_eq!(f.present(&current, vec![candidate("é", (4, 4))]), Ok(ACK));
    f.paint();
    f.keys("enter");
    assert!(!f.completion_open());
    assert_eq!(
        f.state(),
        before,
        "no edit or selection can survive invalid output"
    );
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

#[test]
fn completion_retires_exact_request_and_allows_native_marked_text() {
    use document::Error::{Composing, InvalidRange, NotEditable, StaleRequest, ViewHidden};
    let mut f = Fixture::new("λ c");
    f.activate();
    assert_eq!(
        f.completion_request(wire::Request::Configure(wire::Mode::Enabled(None))),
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
        f.completion_request(wire::Request::DismissCompletion(
            old.view_generation,
            old.request_id
        )),
        Err(StaleRequest)
    );
    assert!(f.completion_open());
    let dismiss = wire::Request::DismissCompletion(current.view_generation, current.request_id);
    assert_eq!(f.completion_request(dismiss.clone()), Ok(ACK));
    assert_eq!(f.completion_request(dismiss), Err(StaleRequest));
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
        f.completion_request(wire::Request::Configure(wire::Mode::Enabled(None))),
        Ok(ACK)
    );
    let current = f.observe_completion();
    assert_ne!(current.view_generation, old.view_generation);
    assert_eq!(f.present(&old, vec![row]), Err(StaleRequest));
    assert!(!f.completion_open());
}
