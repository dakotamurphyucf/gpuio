//! Retained native editor commands in TestPlatform, with no global input.
use super::super::View;
use super::viewport_tests::{request, setup_kind};
use super::*;
use gpui::VisualTestContext;

fn node() -> NodeId {
    NodeId::from_parts(1, 1).unwrap()
}

fn applied(result: EditorResult) -> EditorSnapshot {
    match result {
        EditorResult::Applied(snapshot) => snapshot,
        other => panic!("expected native editor snapshot: {other:?}"),
    }
}

fn current(owner: &Entity<View>, cx: &mut VisualTestContext) -> EditorSnapshot {
    applied(request(owner, cx, EditorCommand::ReadSnapshot))
}

fn select(owner: &Entity<View>, cx: &mut VisualTestContext, anchor: i64, head: i64) {
    let picked = EditorSelection { anchor, head };
    let actual = applied(request(owner, cx, EditorCommand::Select(picked.clone())));
    assert_eq!(actual.selection, picked);
}

fn history_size(owner: &Entity<View>, cx: &mut VisualTestContext) -> usize {
    cx.update(|_, cx| {
        let State::Input(field) = &owner.read(cx).editors[&node()].state else {
            unreachable!("fixture mounts one single-line input")
        };
        field.read(cx).bridge_history_bytes()
    })
}

fn replacement(expected: &EditorSnapshot, require_focus: bool) -> EditorCommand {
    EditorCommand::ReplaceAtSelection(
        "Task".into(),
        EditorSelectionPolicy::End,
        EditorUndoPolicy::Record,
        EditorObservedSelection {
            revision: expected.revision,
            selection: expected.selection.clone(),
            require_focus,
        },
    )
}

#[test]
fn native_guarded_replacement_preserves_caret_direction_and_undo_on_rejection() {
    setup_kind(Kind::Input, "Ta", |owner, cx| {
        // First move an empty selection. Then reverse a selection with the same span.
        for ((old_anchor, old_head), (new_anchor, new_head)) in [((2, 2), (0, 0)), ((2, 0), (0, 2))]
        {
            select(&owner, cx, old_anchor, old_head);
            let observed = current(&owner, cx);
            select(&owner, cx, new_anchor, new_head);
            let after_move = current(&owner, cx);
            let history = history_size(&owner, cx);
            assert_eq!(after_move.revision, observed.revision);
            assert_eq!(after_move.text, observed.text);
            assert_eq!(
                request(&owner, cx, replacement(&observed, false)),
                EditorResult::Failed(EditorError::StaleSelection)
            );
            assert_eq!(current(&owner, cx), after_move);
            assert_eq!(history_size(&owner, cx), history);
        }

        cx.update(|window, _| window.activate_window());
        cx.run_until_parked();
        assert!(cx.update(|window, _| window.is_window_active()));
        select(&owner, cx, 2, 0);
        let observed = current(&owner, cx);
        assert!(observed.focused);
        let inserted = applied(request(&owner, cx, replacement(&observed, true)));
        assert_eq!(inserted.text, "Task");
        assert_eq!(inserted.selection, EditorSelection { anchor: 4, head: 4 });
        assert_eq!(inserted.revision, observed.revision + 1);
        assert_eq!(inserted.focused, observed.focused);
        let undone = applied(request(&owner, cx, EditorCommand::Undo));
        assert_eq!(undone.text, "Ta");
        assert_eq!(undone.selection, observed.selection);
        assert_eq!(applied(request(&owner, cx, EditorCommand::Undo)), undone);
        assert_eq!(
            request(&owner, cx, replacement(&observed, false)),
            EditorResult::Failed(EditorError::StaleRevision)
        );

        // The legacy operation remains revision-only, including after a caret move.
        select(&owner, cx, 0, 0);
        let old_request = EditorCommand::Replace(
            "Task".into(),
            EditorSelectionPolicy::End,
            EditorUndoPolicy::Record,
            Some(undone.revision),
        );
        assert_eq!(applied(request(&owner, cx, old_request)).text, "Task");
    });
}

#[test]
fn native_guarded_replacement_never_steals_focus_overwrites_marked_text_or_reuses_a_lease() {
    setup_kind(Kind::Input, "Ta", |owner, cx| {
        cx.update(|window, cx| window.blur(cx));
        let blurred = current(&owner, cx);
        assert!(!blurred.focused);
        let before = history_size(&owner, cx);
        assert_eq!(
            request(&owner, cx, replacement(&blurred, true)),
            EditorResult::Failed(EditorError::FocusBlocked)
        );
        assert_eq!(current(&owner, cx), blurred);
        assert_eq!(history_size(&owner, cx), before);

        applied(request(&owner, cx, EditorCommand::Focus));
        cx.update(|window, cx| {
            owner.update(cx, |view, cx| {
                view.editors[&node()].mark_test_text("仮", window, cx);
            });
        });
        let composing = current(&owner, cx);
        assert!(composing.composition.is_some());
        let history = history_size(&owner, cx);
        let command = replacement(&composing, false);
        assert_eq!(
            request(&owner, cx, command.clone()),
            EditorResult::Failed(EditorError::Composing)
        );
        assert_eq!(current(&owner, cx), composing);
        assert_eq!(history_size(&owner, cx), history);

        cx.update(|window, cx| {
            owner.update(cx, |view, cx| {
                let base = view.session.borrow().tree(view.id).unwrap().revision();
                view.session
                    .borrow_mut()
                    .apply(&Transaction {
                        window: view.id,
                        base,
                        revision: base + 1,
                        operations: vec![
                            Op::Splice(NodeId::from_parts(0, 1).unwrap(), 0, 1, vec![]),
                            Op::Remove(node()),
                        ],
                    })
                    .unwrap();
                let retired = view.editors.get_mut(&node()).unwrap();
                assert_eq!(
                    retired.command(&command, window, cx),
                    EditorResult::Failed(EditorError::StaleEditor)
                );
                assert_eq!(retired.snapshot(window, cx), composing);
            });
        });
        assert_eq!(history_size(&owner, cx), history);
    });
}
