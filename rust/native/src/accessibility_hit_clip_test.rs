//! Effective GPUI prepaint geometry through the virtual platform adapter.
use gpui::{
    Context, InteractiveElement, IntoElement, ParentElement, Render, StatefulInteractiveElement,
    Styled, TestAppContext, Window, accesskit::Role, div, px,
};

struct Transcript {
    viewport_height: f32,
    show_row: bool,
}

impl Render for Transcript {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .flex()
            .flex_col()
            .child(
                div()
                    .id("toolbar-button")
                    .role(Role::Button)
                    .aria_label("Expand")
                    .w(px(100.))
                    .h(px(36.)),
            )
            .child(
                div()
                    .id("transcript")
                    .role(Role::Log)
                    .aria_label("Transcript")
                    .relative()
                    .overflow_hidden()
                    .w(px(100.))
                    .h(px(self.viewport_height))
                    .children(self.show_row.then(|| {
                        div()
                            .id("transcript-row")
                            .role(Role::Label)
                            .aria_label("Retained output")
                            .absolute()
                            .top(px(-70.))
                            .left(px(0.))
                            .w(px(100.))
                            .h(px(130.))
                    })),
            )
    }
}

#[test]
fn clipped_prepaint_keeps_the_scroll_row_and_its_raw_bounds() {
    let mut app = TestAppContext::single();
    let (view, cx) = app.add_window_view(|_, _| Transcript {
        viewport_height: 32.,
        show_row: true,
    });
    cx.simulate_a11y_active(true);
    let mut original_ids = None;
    for (height, show_row) in [(32., true), (40., true), (40., false)] {
        cx.update(|window, cx| {
            view.update(cx, |view, cx| {
                view.viewport_height = height;
                view.show_row = show_row;
                cx.notify();
            });
            window.simulate_next_frame(cx);
            window.draw(cx).clear(cx);
        });
        let update = cx.a11y_tree().unwrap();
        let named = |label| {
            update
                .nodes
                .iter()
                .find(|(_, node)| node.label() == Some(label))
                .unwrap()
        };
        let button = named("Expand");
        let viewport = named("Transcript");
        let clips: Vec<_> = update
            .nodes
            .iter()
            .filter(|(_, node)| node.clips_children())
            .collect();
        if show_row {
            let row = named("Retained output");
            let [clip] = clips.as_slice() else {
                panic!("expected one point clip");
            };
            assert_eq!(clip.1.role(), Role::GenericContainer);
            assert_eq!(viewport.1.children(), &[clip.0]);
            assert_eq!(clip.1.children(), &[row.0]);
            assert_eq!(clip.1.bounds(), viewport.1.bounds());
            assert!(row.1.bounds().unwrap().y0 < button.1.bounds().unwrap().y1);
            assert!(row.1.bounds().unwrap().y0 < clip.1.bounds().unwrap().y0);
            let ids = (clip.0, row.0);
            assert_eq!(*original_ids.get_or_insert(ids), ids);
        } else {
            assert!(clips.is_empty());
            assert!(viewport.1.children().is_empty());
        }
    }
}
