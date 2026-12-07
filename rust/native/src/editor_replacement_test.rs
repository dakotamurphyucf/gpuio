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
    cx.update(|_, cx| match &owner.read(cx).editors[&node()].state {
        State::Input(field) => field.read(cx).bridge_history_bytes(),
        State::Textarea(field) => field.read(cx).bridge_history_bytes(),
        State::SourceEditor(_) => unreachable!("fixture uses a plain text input"),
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

fn select_at(
    anchor: i64,
    head: i64,
    expected: &EditorSnapshot,
    require_focus: bool,
) -> EditorCommand {
    EditorCommand::SelectAtSelection(
        EditorSelection { anchor, head },
        EditorObservedSelection {
            revision: expected.revision,
            selection: expected.selection.clone(),
            require_focus,
        },
    )
}

#[test]
fn native_guarded_selection_preserves_utf8_text_revision_and_undo_redo() {
    const ORIGINAL: &str = "é🧪\nbody";
    setup_kind(Kind::Textarea, ORIGINAL, |owner, cx| {
        cx.update(|window, _| window.activate_window());
        cx.run_until_parked();
        assert!(cx.update(|window, _| window.is_window_active()));
        let original = current(&owner, cx);
        assert!(original.focused);
        let edited = applied(request(
            &owner,
            cx,
            EditorCommand::Replace(
                format!("{ORIGINAL}!"),
                EditorSelectionPolicy::End,
                EditorUndoPolicy::Record,
                Some(original.revision),
            ),
        ));
        let undone = applied(request(&owner, cx, EditorCommand::Undo));
        assert_eq!(undone.text, ORIGINAL);
        let history = history_size(&owner, cx);
        let mut expected = undone.clone();
        for (anchor, head) in [(2, 6), (6, 2), (6, 6)] {
            expected = applied(request(
                &owner,
                cx,
                select_at(anchor, head, &expected, true),
            ));
            assert_eq!(expected.selection, EditorSelection { anchor, head });
            assert_eq!(expected.text, undone.text);
            assert_eq!(expected.revision, undone.revision);
            assert!(expected.focused);
            assert_eq!(history_size(&owner, cx), history);
        }

        let redone = applied(request(&owner, cx, EditorCommand::Redo));
        assert_eq!(redone.text, edited.text);
        assert_eq!(redone.selection, edited.selection);
        let undone_again = applied(request(&owner, cx, EditorCommand::Undo));
        assert_eq!(undone_again.text, ORIGINAL);
        assert_eq!(undone_again.selection, undone.selection);
    });
}

#[test]
fn native_guarded_selection_rejects_stale_revision_direction_boundary_focus_ime_and_lease() {
    setup_kind(Kind::Textarea, "é🧪\nbody", |owner, cx| {
        let assert_rejected = |cx: &mut VisualTestContext, command, error| {
            let current_before = current(&owner, cx);
            let history = history_size(&owner, cx);
            assert_eq!(request(&owner, cx, command), EditorResult::Failed(error));
            assert_eq!(current(&owner, cx), current_before);
            assert_eq!(history_size(&owner, cx), history);
        };

        select(&owner, cx, 6, 6);
        let caret = current(&owner, cx);
        select(&owner, cx, 2, 2);
        assert_rejected(
            cx,
            select_at(0, 0, &caret, false),
            EditorError::StaleSelection,
        );

        select(&owner, cx, 6, 2);
        let reversed = current(&owner, cx);
        select(&owner, cx, 2, 6);
        let forward = current(&owner, cx);
        assert_eq!(reversed.revision, forward.revision);
        assert_rejected(
            cx,
            select_at(2, 2, &reversed, false),
            EditorError::StaleSelection,
        );
        assert_rejected(
            cx,
            select_at(1, 2, &forward, false),
            EditorError::InvalidSelection,
        );
        let mut stale = forward.clone();
        stale.revision += 1;
        assert_rejected(
            cx,
            select_at(0, 0, &stale, false),
            EditorError::StaleRevision,
        );

        cx.update(|window, cx| window.blur(cx));
        let blurred = current(&owner, cx);
        assert!(!blurred.focused);
        assert_rejected(
            cx,
            select_at(0, 0, &blurred, true),
            EditorError::FocusBlocked,
        );
        let moved = applied(request(&owner, cx, select_at(0, 0, &blurred, false)));
        assert!(!moved.focused);

        applied(request(&owner, cx, EditorCommand::Focus));
        cx.update(|window, cx| {
            owner.update(cx, |view, cx| {
                view.editors[&node()].mark_test_text("仮", window, cx);
            });
        });
        let marked = current(&owner, cx);
        assert!(marked.composition.is_some());
        let command = select_at(0, 0, &marked, false);
        assert_rejected(cx, command.clone(), EditorError::Composing);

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
                assert_eq!(retired.snapshot(window, cx), marked);
            });
        });
    });
}
