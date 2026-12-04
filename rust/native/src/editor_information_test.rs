//! Exact pointer episodes and passive assistance on a painted retained source.
use super::*;
use gpuio_protocol::{
    editor_assistance as wire,
    editor_information::{Content, Parameter, Signature, Signatures},
};

const ACK: Option<document::Response> = Some(document::Response::Assistance(wire::Response::Ack));

impl Fixture {
    fn take_information_request(&mut self) -> wire::Observation {
        let Some(document::Response::Assistance(wire::Response::Observed(value))) =
            self.assistance(wire::Request::Await).unwrap()
        else {
            panic!("expected an assistance observation");
        };
        value
    }

    fn ask_information(&mut self, request: wire::Request) -> wire::Observation {
        assert_eq!(self.assistance(request), Ok(ACK));
        self.take_information_request()
    }

    fn information(
        &mut self,
        at: &wire::Observation,
        range: Option<Range>,
        content: Content,
    ) -> Result<Option<document::Response>, document::Error> {
        self.assistance(wire::Request::PresentInformation(
            at.view_generation,
            at.request_id,
            range,
            content,
        ))
    }

    fn information_anchor(&mut self) -> Option<gpui::Bounds<Pixels>> {
        self.cx.update(|_, cx| {
            self.view
                .read(cx)
                .information
                .as_ref()
                .and_then(|card| card.painted_anchor())
        })
    }

    fn information_panel(&mut self) -> Option<gpui::Bounds<Pixels>> {
        self.cx
            .update(|_, cx| self.view.read(cx).information.as_ref()?.painted_panel())
    }

    fn information_scroll(&mut self) -> gpui::ScrollHandle {
        self.cx.update(|_, cx| {
            self.view
                .read(cx)
                .information
                .as_ref()
                .and_then(|card| card.styled_scroll())
                .expect("active styled hover scroll")
        })
    }

    fn move_information_pointer(&mut self, position: gpui::Point<Pixels>) {
        self.cx
            .simulate_mouse_move(position, None, gpui::Modifiers::default());
        self.paint();
    }

    fn move_pointer(&mut self, start: i64, end: i64) {
        let query = self.query(Target::Range(Range { start, end }));
        let Observation::Visible(_, target) = self.read(query) else {
            panic!("test pointer needs painted source");
        };
        self.move_information_pointer(point(
            px((target.x + target.width / 3.) as f32),
            px((target.y + target.height / 2.) as f32),
        ));
    }
}

fn signature() -> Content {
    Content::SignatureHelp(Signatures {
        signatures: vec![Signature {
            label: "size(été)".into(),
            parameters: vec![Parameter { start: 5, end: 10 }],
            documentation: Some("Returns the value's size.".into()),
        }],
        active_signature: 0,
        active_parameter: Some(0),
    })
}

#[test]
fn editor_information_pointer_episode_fences_old_content_even_after_return() {
    let mut f = Fixture::new("let café = get(x)");
    f.activate();
    assert_eq!(
        f.assistance(wire::Request::Configure(wire::Mode::Enabled(None))),
        Ok(ACK)
    );
    let hover = Content::Hover("The current source symbol.".into());
    f.move_pointer(4, 5);
    let first = f.ask_information(wire::Request::TriggerAtPointer);
    assert!(matches!(first.trigger, wire::Trigger::AtPointer(4)));
    f.paint();
    f.move_pointer(12, 13);
    let later = f.take_information_request();
    assert_ne!(first.trigger, later.trigger);
    f.move_pointer(4, 5);
    let again = f.take_information_request();
    assert_eq!(first.trigger, again.trigger);
    assert_ne!(first.request_id, again.request_id);
    let range = Some(Range { start: 4, end: 9 });

    assert_eq!(
        f.information(&first, range, hover.clone()),
        Err(document::Error::StaleRequest)
    );
    assert_eq!(
        f.information(&later, range, hover.clone()),
        Err(document::Error::StaleRequest)
    );
    assert_eq!(f.information(&again, range, hover.clone()), Ok(ACK));
    f.paint();
    assert!(f.information_anchor().is_some());
    f.edit(|state, window, cx| assert!(state.focus_handle(cx).is_focused(window)));
    f.move_pointer(12, 13);
    assert!(f.information_anchor().is_none());
    let away = f.take_information_request();
    assert_ne!(away.trigger, again.trigger);
    assert_eq!(
        f.information(&again, range, hover),
        Err(document::Error::StaleRequest)
    );
    assert_eq!(
        f.edit(|state, _, _| state.value().to_string()),
        "let café = get(x)"
    );

    f.edit(|state, _, cx| assert!(state.bridge_select(4, 4, cx)));
    f.paint();
    assert_eq!(
        f.take_information_request().trigger,
        wire::Trigger::SelectionChanged
    );
    f.move_pointer(4, 5);
    assert_eq!(f.assistance(wire::Request::Await), Ok(None));
}

#[test]
fn editor_information_hover_survives_actual_gap_and_panel_reflow() {
    let mut f = Fixture::new("let café = get(x)");
    f.activate();
    assert_eq!(
        f.assistance(wire::Request::Configure(wire::Mode::Enabled(None))),
        Ok(ACK)
    );
    f.move_pointer(4, 5);
    let request = f.ask_information(wire::Request::TriggerAtPointer);
    let range = Some(Range { start: 4, end: 9 });
    let hover = Content::Hover("The current source symbol has information.".into());
    assert_eq!(f.information(&request, range, hover.clone()), Ok(ACK));
    f.paint();

    let anchor = f.information_anchor().expect("painted source anchor");
    let panel = f.information_panel().expect("painted hover panel");
    let x = anchor.left().max(panel.left())
        + (anchor.right().min(panel.right()) - anchor.left().max(panel.left())) / 2.;
    let gap_y = if panel.bottom() <= anchor.top() {
        (panel.bottom() + anchor.top()) / 2.
    } else {
        (panel.top() + anchor.bottom()) / 2.
    };
    f.move_information_pointer(point(x, gap_y));
    assert_eq!(f.information_panel(), Some(panel));
    let inside_panel = point(x, panel.top() + panel.size.height / 2.);
    f.move_information_pointer(inside_panel);
    assert_eq!(f.information_panel(), Some(panel));

    f.cx.simulate_resize(size(px(224.), px(240.)));
    f.cx.update(|window, _| assert_eq!(window.mouse_position(), inside_panel));
    f.paint();
    let compact = f
        .information_panel()
        .expect("current panel at the new viewport");
    assert!(compact.size.width < panel.size.width);
    assert!(compact.contains(&inside_panel));
    assert_eq!(
        f.edit(|state, window, cx| (
            state.value().to_string(),
            state.bridge_selection(),
            state.bridge_history_bytes(),
            state.focus_handle(cx).is_focused(window)
        )),
        ("let café = get(x)".into(), (0, 0), 0, true)
    );
    f.move_pointer(12, 13);
    assert!(f.information_panel().is_none());
    let next = f.take_information_request();
    assert_ne!(next.request_id, request.request_id);
    assert_eq!(
        f.information(&request, range, hover.clone()),
        Err(document::Error::StaleRequest)
    );

    f.move_pointer(4, 5);
    let again = f.take_information_request();
    assert_eq!(f.information(&again, range, hover.clone()), Ok(ACK));
    f.paint();
    let panel = f.information_panel().unwrap();
    f.move_information_pointer(panel.center());
    f.cx.simulate_keystrokes("x");
    f.paint();
    assert!(f.information_panel().is_none());
    assert_eq!(
        f.information(&again, range, hover),
        Err(document::Error::StaleRequest)
    );
}

#[test]
fn editor_information_styled_hover_wraps_without_rewriting_the_accessible_label() {
    use gpuio_protocol::text_content::{Content as StyledText, Span};

    let source = format!("let café = get(x)\n{}", "second line\n".repeat(60));
    let text = concat!(
        "fun({request: {title: string; context: json}; mode: [`Review(string) | `Pass]})",
        " -> [`Accepted({summary: string; evidence: json}) | `Rejected(string)]",
        "\nChecked · default"
    );
    let mut sizes = Vec::new();
    for (width, height, editor_width) in [(1280., 800., 548.), (390., 760., 232.)] {
        let mut f = Fixture::new(&source);
        f.cx.simulate_resize(size(px(width), px(height)));
        f.cx.simulate_a11y_active(true);
        f.apply(vec![Op::SetStyle(
            f.node,
            vec![
                Style::Width(Length::Px(f64::from(editor_width))),
                Style::Height(Length::Px(240.)),
            ],
        )]);
        f.activate();
        assert_eq!(
            f.assistance(wire::Request::Configure(wire::Mode::Enabled(None))),
            Ok(ACK)
        );
        let content = |text: &str| {
            Content::StyledHover(StyledText {
                text: text.into(),
                spans: vec![Span {
                    start_byte: 0,
                    end_byte: 3,
                    foreground: 0xcbb5faff,
                }],
            })
        };
        f.move_pointer(4, 5);
        let at = f.ask_information(wire::Request::TriggerAtPointer);
        let range = Some(Range { start: 4, end: 9 });
        assert_eq!(f.information(&at, range, content(text)), Ok(ACK));
        f.paint();
        let panel = f.information_panel().expect("painted attributed hover");
        assert!(panel.size.width <= px(editor_width));
        assert!(panel.size.height <= px(180.));
        let tree = f.cx.a11y_tree().expect("laid out hover accessibility");
        assert_eq!(
            tree.nodes
                .iter()
                .filter(|(_, node)| node.label() == Some(text))
                .count(),
            1
        );
        sizes.push(panel.size);

        f.cx.simulate_keystrokes("escape");
        f.paint();
        assert!(f.information_panel().is_none());
        let short = "fun(json) -> string\nChecked · default";
        f.move_pointer(4, 5);
        let at = f.ask_information(wire::Request::TriggerAtPointer);
        assert_eq!(f.information(&at, range, content(short)), Ok(ACK));
        f.paint();
        let compact_card = f.information_panel().expect("painted short hover");
        assert!(compact_card.size.height < panel.size.height);
        assert!(compact_card.size.width < panel.size.width);
        assert_eq!(
            f.edit(|state, window, cx| (
                state.value().to_string(),
                state.bridge_selection(),
                state.bridge_history_bytes(),
                state.focus_handle(cx).is_focused(window)
            )),
            (source.clone(), (0, 0), 0, true)
        );
        if width == 390. {
            f.cx.simulate_keystrokes("escape");
            f.paint();
            f.move_pointer(4, 5);
            let at = f.ask_information(wire::Request::TriggerAtPointer);
            let overflow = format!("{text}\n").repeat(16);
            assert_eq!(f.information(&at, range, content(&overflow)), Ok(ACK));
            f.paint();
            let panel = f.information_panel().expect("painted overflowing hover");
            let anchor = f.information_anchor().expect("still visible source anchor");
            assert!(panel.top() >= anchor.bottom() || panel.bottom() <= anchor.top());
            let position = panel.center();
            f.move_information_pointer(position);
            let scroll = f.information_scroll();
            assert!(scroll.max_offset().y > px(0.));
            assert_eq!(scroll.offset().y, px(0.));
            let editor_offset = f.edit(|state, _, _| state.scroll_offset());
            f.cx.update(|window, cx| {
                window.dispatch_event(
                    gpui::PlatformInput::ScrollWheel(gpui::ScrollWheelEvent {
                        position,
                        delta: gpui::ScrollDelta::Pixels(point(px(0.), px(-80.))),
                        touch_phase: gpui::TouchPhase::Moved,
                        modifiers: Default::default(),
                    }),
                    cx,
                );
            });
            f.paint();
            assert!(scroll.offset().y < px(0.));
            assert_eq!(f.edit(|state, _, _| state.scroll_offset()), editor_offset);
            assert_eq!(f.information_panel(), Some(panel));
            let tree = f.cx.a11y_tree().expect("scrolling hover accessibility");
            assert!(
                tree.nodes
                    .iter()
                    .any(|(_, node)| node.label() == Some(overflow.as_str()))
            );
        }
    }
    assert!(sizes[1].width < sizes[0].width);
    assert!(sizes[1].height > sizes[0].height);
}

#[test]
fn editor_information_signature_retains_visible_anchor_and_never_edits() {
    let text = format!("first\nsecond\nthird\n{}", "source line\n".repeat(40));
    let mut f = Fixture::new(&text);
    let mut read_only = editor_config(false);
    read_only.read_only = true;
    f.apply(vec![Op::SetEditor(f.node, read_only)]);
    f.activate();
    f.edit(|state, _, cx| assert!(state.bridge_select(15, 15, cx)));
    f.paint();
    assert_eq!(
        f.assistance(wire::Request::Configure(wire::Mode::Enabled(None))),
        Ok(ACK)
    );
    let old = f.ask_information(wire::Request::Trigger);
    f.edit(|state, _, cx| assert!(state.bridge_select(14, 14, cx)));
    f.paint();
    assert_eq!(
        f.information(&old, None, signature()),
        Err(document::Error::StaleRequest)
    );
    let current = f.ask_information(wire::Request::Trigger);
    assert_eq!(f.information(&current, None, signature()), Ok(ACK));
    f.paint();
    let before = f.information_anchor().unwrap();
    f.cx.simulate_resize(size(px(475.), px(255.)));
    f.paint();
    assert!(f.information_anchor().is_some());
    f.edit(|state, _, cx| state.set_scroll_offset(point(px(0.), px(-20.)), cx));
    f.paint();
    let after = f.information_anchor().unwrap();
    assert_ne!(before.origin.y, after.origin.y);
    assert_eq!(
        f.edit(|state, _, _| (
            state.value().to_string(),
            state.bridge_selection(),
            state.bridge_history_bytes()
        )),
        (text.clone(), (14, 14), 0)
    );

    f.cx.simulate_keystrokes("escape");
    f.paint();
    assert!(f.information_anchor().is_none());
    assert_eq!(
        f.information(&current, None, signature()),
        Err(document::Error::StaleRequest)
    );
    f.edit(|state, window, cx| assert!(state.focus_handle(cx).is_focused(window)));

    let pending = f.ask_information(wire::Request::Trigger);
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
    assert_eq!(
        f.information(&pending, None, signature()),
        Err(document::Error::StaleRequest)
    );

    f.edit(|state, window, cx| {
        state.replace_and_mark_text_in_range(None, "日", Some(0..1), window, cx);
    });
    let marking = f.ask_information(wire::Request::Trigger);
    assert_eq!(
        f.information(&marking, None, signature()),
        Err(document::Error::Composing)
    );
    assert!(f.edit(|state, _, _| state.bridge_composition()).is_some());
}
