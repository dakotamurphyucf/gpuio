//! Native view on TestPlatform, with the existing buttons and accessibility adapter.
use super::popover_semantics_test::{apply, ax, button, draw, events, handler, id, with_view};
use super::*;
use gpui::{
    Entity, KeyDownEvent, KeyUpEvent, Keystroke, Modifiers, Pixels, PlatformInput, Point,
    TouchEvent, TouchId, TouchPhase, VisualTestContext, accesskit, point,
};
use gpuio_protocol::{
    list::{Config as ListConfig, IdRun, Order, Row, ScrollPolicy},
    row_actions::{Reveal, Role},
};

const COPY: u32 = 0x224488ff;
const COPY_FOCUS: u32 = 0x1188ddff;
const EDIT: u32 = 0x227744ff;
const ADJACENT: u32 = 0xbb6644ff;
const ALWAYS: u32 = 0x668844ff;
const FIRST_ROW: i64 = 3;
const FIRST_COPY: i64 = 6;
const FIRST_EDIT: i64 = 7;
const SECOND_ROW: i64 = 8;
const SECOND_COPY: i64 = 11;
const ALWAYS_ROW: i64 = 12;
const ALWAYS_BUTTON: i64 = 15;

fn row(row: i64, reveal: Reveal, actions: &[(i64, &str, u32)]) -> Vec<Op> {
    let body = row + 1;
    let strip = row + 2;
    let mut ops = vec![
        Op::Create(id(row), Kind::Container, "".into(), None),
        Op::SetStyle(
            id(row),
            vec![Style::Fields(vec![
                Field::Display(1),
                Field::Direction(0),
                Field::Height(Length::Px(45.)),
            ])],
        ),
        Op::SetRowActions(id(row), Some(Role::Row(reveal))),
        Op::Create(id(body), Kind::Text, "Saved turn body".into(), None),
        Op::SetStyle(id(body), vec![Style::Width(Length::Px(100.))]),
        Op::Create(id(strip), Kind::Container, "".into(), None),
        Op::SetStyle(
            id(strip),
            vec![Style::Fields(vec![Field::Display(1), Field::Direction(0)])],
        ),
        Op::SetRowActions(id(strip), Some(Role::Strip)),
    ];
    for (slot, label, color) in actions {
        ops.extend(button(*slot, label));
        ops.push(Op::SetStyle(
            id(*slot),
            vec![
                Style::Width(Length::Px(100.)),
                Style::Height(Length::Px(30.)),
                Style::Background(Color::Rgba(i64::from(*color))),
                Style::State(
                    1,
                    vec![Field::Background(Fill::Solid(Color::Rgba(i64::from(
                        COPY_FOCUS,
                    ))))],
                ),
            ],
        ));
    }
    ops.extend([
        Op::Splice(
            id(strip),
            0,
            0,
            actions.iter().map(|(n, _, _)| id(*n)).collect(),
        ),
        Op::Splice(id(row), 0, 0, vec![id(body), id(strip)]),
    ]);
    ops
}

fn paints(cx: &mut VisualTestContext, color: u32) -> bool {
    let expected: gpui::Background = rgba(color).into();
    cx.update(|window, _| {
        window
            .painted_quads()
            .iter()
            .any(|quad| quad.background == expected)
    })
}

fn button_bounds(owner: &Entity<View>, cx: &VisualTestContext, slot: i64) -> Bounds<Pixels> {
    owner.read_with(cx, |view, _| view.probes.borrow()[&id(slot)].bounds)
}

fn pointer(cx: &mut VisualTestContext, position: Point<Pixels>) {
    cx.simulate_mouse_move(position, None, Modifiers::default());
    draw(cx);
    draw(cx);
}

fn invoke_ax(cx: &mut VisualTestContext, target: accesskit::NodeId, action: accesskit::Action) {
    cx.simulate_a11y_action(accesskit::ActionRequest {
        action,
        target_node: target,
        target_tree: accesskit::TreeId::ROOT,
        data: None,
    });
    draw(cx);
}

fn pressed(transport: &Transport, expected: Option<i64>) {
    let pressed: Vec<_> = events(transport)
        .into_iter()
        .filter_map(|event| match event {
            Event::Press(_, node, _, _) => Some(node),
            _ => None,
        })
        .collect();
    assert_eq!(pressed, expected.map(id).into_iter().collect::<Vec<_>>());
}

#[test]
fn row_actions_follow_window_pointer_and_existing_keyboard_and_ax_targets() {
    with_view(|owner, cx, transport| {
        let list = id(2);
        // The retained arena appends one slot per Create, so keep the fixture's
        // row, content, strip, and action slots contiguous in creation order.
        let rows: Vec<_> = [FIRST_ROW, SECOND_ROW, ALWAYS_ROW]
            .into_iter()
            .enumerate()
            .map(|(index, slot)| Row {
                id: index as i64 + 1,
                node: id(slot),
            })
            .collect();
        let mut operations = vec![
            Op::SetStyle(
                id(0),
                vec![Style::Fields(vec![Field::Display(1), Field::Direction(1)])],
            ),
            Op::Create(list, Kind::VirtualList, "".into(), Some(handler(2))),
            Op::SetStyle(
                list,
                vec![
                    Style::Width(Length::Px(430.)),
                    Style::Height(Length::Px(175.)),
                ],
            ),
            Op::SetListConfig(
                list,
                ListConfig {
                    estimated_height: 45.,
                    overscan: 45.,
                    max_active: 8,
                    scroll_policy: ScrollPolicy::KeepPosition,
                    scrollbar: false,
                    managed: false,
                },
            ),
            Op::SetListOrder(
                list,
                Order {
                    revision: 1,
                    runs: vec![IdRun { first: 1, count: 3 }],
                },
            ),
        ];
        operations.extend(row(
            FIRST_ROW,
            Reveal::HoverOrFocus,
            &[
                (FIRST_COPY, "Copy first", COPY),
                (FIRST_EDIT, "Edit first", EDIT),
            ],
        ));
        operations.extend(row(
            SECOND_ROW,
            Reveal::HoverOrFocus,
            &[(SECOND_COPY, "Copy next", ADJACENT)],
        ));
        operations.extend(row(
            ALWAYS_ROW,
            Reveal::Always,
            &[(ALWAYS_BUTTON, "Always available", ALWAYS)],
        ));
        operations.extend([
            Op::Splice(list, 0, 0, rows.iter().map(|row| row.node).collect()),
            Op::SetListRows(list, rows),
            Op::Splice(id(0), 1, 0, vec![list]),
        ]);
        apply(owner, cx, operations);
        assert!(paints(cx, COPY) && paints(cx, EDIT) && paints(cx, ADJACENT) && paints(cx, ALWAYS));
        let (copy_ax, semantic) = ax(cx, "Copy first");
        assert_eq!(semantic.role(), accesskit::Role::Button);
        assert!(semantic.supports_action(accesskit::Action::Click));
        let edit_ax = ax(cx, "Edit first").0;
        let copy = button_bounds(owner, cx, FIRST_COPY);
        let adjacent = button_bounds(owner, cx, SECOND_COPY);
        let outside = point(px(540.), px(460.));

        pointer(cx, outside);
        assert!(!paints(cx, COPY) && !paints(cx, EDIT) && !paints(cx, ADJACENT));
        assert!(paints(cx, ALWAYS));
        assert_eq!(button_bounds(owner, cx, FIRST_COPY), copy);
        assert_eq!(ax(cx, "Copy first").0, copy_ax);
        assert_eq!(ax(cx, "Edit first").0, edit_ax);
        let open_ax = ax(cx, "Open").0;
        invoke_ax(cx, open_ax, accesskit::Action::Focus);

        // No MouseMove precedes this click. A hidden button must neither emit
        // Press nor take focus at its still-reserved layout position.
        events(transport);
        cx.simulate_click(copy.center(), Modifiers::default());
        draw(cx);
        assert_ne!(cx.a11y_tree().unwrap().focus, copy_ax);
        pressed(transport, None);
        pointer(cx, outside);

        // Accessibility activation still reaches the exact hidden button.
        invoke_ax(cx, copy_ax, accesskit::Action::Click);
        pressed(transport, Some(FIRST_COPY));
        assert!(!paints(cx, COPY));
        invoke_ax(cx, open_ax, accesskit::Action::Focus);
        cx.simulate_keystrokes("tab");
        draw(cx);
        assert_eq!(cx.a11y_tree().unwrap().focus, copy_ax);
        assert!(paints(cx, COPY_FOCUS) && paints(cx, EDIT) && !paints(cx, ADJACENT));
        cx.update(|window, cx| {
            let keystroke = Keystroke::parse("enter").unwrap();
            window.dispatch_event(
                PlatformInput::KeyDown(KeyDownEvent {
                    keystroke: keystroke.clone(),
                    is_held: false,
                    prefer_character_input: false,
                }),
                cx,
            );
            window.dispatch_event(PlatformInput::KeyUp(KeyUpEvent { keystroke }), cx);
        });
        pressed(transport, Some(FIRST_COPY));
        cx.simulate_keystrokes("shift-tab");
        draw(cx);
        assert_eq!(cx.a11y_tree().unwrap().focus, open_ax);
        assert!(!paints(cx, COPY) && !paints(cx, EDIT));

        let row_body = point(px(30.), copy.center().y);
        pointer(cx, row_body);
        assert!(paints(cx, COPY) && paints(cx, EDIT) && !paints(cx, ADJACENT));
        pointer(cx, copy.center());
        cx.simulate_click(copy.center(), Modifiers::default());
        pressed(transport, Some(FIRST_COPY));
        invoke_ax(cx, open_ax, accesskit::Action::Focus);
        pointer(cx, point(px(30.), adjacent.center().y));
        assert!(!paints(cx, COPY) && !paints(cx, EDIT) && paints(cx, ADJACENT));
        pointer(cx, outside);
        assert!(!paints(cx, COPY) && !paints(cx, ADJACENT));

        for phase in [TouchPhase::Started, TouchPhase::Ended] {
            cx.simulate_event(TouchEvent {
                id: TouchId(1),
                phase,
                position: outside,
                ..Default::default()
            });
        }
        draw(cx);
        assert!(paints(cx, COPY) && paints(cx, EDIT) && paints(cx, ADJACENT) && paints(cx, ALWAYS));
        pointer(cx, outside);
        assert!(!paints(cx, COPY) && !paints(cx, ADJACENT) && paints(cx, ALWAYS));
        apply(
            owner,
            cx,
            vec![Op::SetRowActions(
                id(FIRST_ROW),
                Some(Role::Row(Reveal::Always)),
            )],
        );
        assert!(paints(cx, COPY) && paints(cx, EDIT) && !paints(cx, ADJACENT));
        assert_eq!(ax(cx, "Copy first").0, copy_ax);
        assert_eq!(button_bounds(owner, cx, FIRST_COPY), copy);
    });
}
