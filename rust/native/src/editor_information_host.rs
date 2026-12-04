//! Passive native tooltip for one exact retained-editor assistance ticket.
use super::{
    View,
    editor::information::{Check, Position},
    editor_assistance::Ticket,
    popup, tooltip,
};
use gpui::{
    AnyElement, App, Bounds, Context, HighlightStyle, Keystroke, Pixels, Point, Role, ScrollHandle,
    StyledText, Window, canvas, deferred, div, prelude::*, px, rgba,
};
use gpuio_protocol::{
    NodeId,
    editor_assistance::Range,
    editor_document::{Error, Handle},
    editor_information::Content,
    v1::{Align, Placement, Side},
};
use std::{cell::Cell, rc::Rc};

const PANEL_GAP: f64 = 5.;

#[derive(Clone, Copy)]
struct PaintedPanel {
    bounds: Bounds<Pixels>,
    anchor: Bounds<Pixels>,
    viewport: Bounds<Pixels>,
}

impl PaintedPanel {
    fn contains_path(
        self,
        point: Point<Pixels>,
        anchor: Bounds<Pixels>,
        viewport: Bounds<Pixels>,
    ) -> bool {
        if self.anchor != anchor || self.viewport != viewport {
            return false;
        }
        let panel = self.bounds;
        if panel.contains(&point) {
            return true;
        }
        let (start, end) = if panel.bottom() <= anchor.top() {
            (panel.bottom(), anchor.top())
        } else if anchor.bottom() <= panel.top() {
            (anchor.bottom(), panel.top())
        } else {
            return false;
        };
        let left = panel.left().max(anchor.left());
        let right = panel.right().min(anchor.right());
        // Only the short gap between facing edges. Extending a rectangle across
        // their union would hide hover changes over unrelated source symbols.
        left < right
            && end - start <= px(PANEL_GAP as f32)
            && point.x >= left
            && point.x <= right
            && point.y >= start
            && point.y <= end
    }
}

struct Hover {
    original_byte: i64,
    range: Range,
    panel: Rc<Cell<Option<PaintedPanel>>>,
}

#[derive(Clone, Copy, PartialEq)]
struct Layout {
    anchor: Bounds<Pixels>,
    viewport: Option<Bounds<Pixels>>,
}

pub(super) struct Active {
    ticket: Ticket,
    range: Option<Range>,
    content: Content,
    painted: Option<Layout>,
    hover: Option<Hover>,
    styled_scroll: Option<ScrollHandle>,
}

impl Active {
    fn layout(&self, position: &Position, window: &Window) -> Layout {
        let viewport = matches!(self.content, Content::StyledHover(_)).then(|| {
            position
                .viewport
                .intersect(&crate::window_frame::content_bounds(window))
        });
        Layout {
            anchor: position.bounds,
            viewport,
        }
    }
}

#[cfg(all(test, feature = "native-image-tests"))]
impl Active {
    pub(in crate::host) fn painted_anchor(&self) -> Option<Bounds<Pixels>> {
        self.painted.map(|layout| layout.anchor)
    }

    pub(in crate::host) fn painted_panel(&self) -> Option<Bounds<Pixels>> {
        self.hover.as_ref()?.panel.get().map(|panel| panel.bounds)
    }

    pub(in crate::host) fn styled_scroll(&self) -> Option<ScrollHandle> {
        self.styled_scroll.clone()
    }
}

impl View {
    pub(super) fn present_information(
        &mut self,
        ticket: Ticket,
        range: Option<Range>,
        content: Content,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Result<(), Error> {
        let editor = self.editors.get(&ticket.node).ok_or(Error::StaleView)?;
        let position = editor
            .information_position(&ticket, range, Check::Admit, window, cx)?
            .ok_or(Error::ViewHidden)?;
        let hover = match (&content, range, position.original_pointer_byte) {
            (Content::Hover(_) | Content::StyledHover(_), Some(range), Some(original_byte))
                if (range.start..range.end).contains(&original_byte) =>
            {
                Some(Hover {
                    original_byte,
                    range,
                    panel: Rc::default(),
                })
            }
            _ => None,
        };
        let styled_scroll = matches!(content, Content::StyledHover(_)).then(ScrollHandle::new);
        self.information = Some(Active {
            ticket,
            range,
            content,
            painted: None,
            hover,
            styled_scroll,
        });
        self.refresh_completion(window, cx);
        cx.notify();
        Ok(())
    }

    pub(super) fn dismiss_information(
        &mut self,
        ticket: &Ticket,
        cx: &mut Context<Self>,
    ) -> Result<(), Error> {
        if self
            .information
            .as_ref()
            .is_some_and(|active| &active.ticket == ticket)
        {
            self.information = None;
            cx.notify();
            Ok(())
        } else {
            Err(Error::StaleRequest)
        }
    }

    fn information_position(
        &self,
        active: &Active,
        window: &Window,
        cx: &App,
    ) -> Result<Option<Position>, Error> {
        let check = if active.hover.is_some() {
            Check::RetainedHover
        } else {
            Check::SourcePointer
        };
        self.editors
            .get(&active.ticket.node)
            .ok_or(Error::StaleView)?
            .information_position(&active.ticket, active.range, check, window, cx)
    }

    pub(super) fn information_keeps_pointer(
        &self,
        document: &Handle,
        node: NodeId,
        point: Point<Pixels>,
        window: &Window,
        cx: &App,
    ) -> bool {
        let Some(active) = self
            .information
            .as_ref()
            .filter(|active| active.ticket.node == node && &active.ticket.document == document)
        else {
            return false;
        };
        let Some(hover) = &active.hover else {
            return false;
        };
        let Ok(Some(position)) = self.information_position(active, window, cx) else {
            return false;
        };
        let anchor = position.bounds;
        let viewport = active
            .layout(&position, window)
            .viewport
            .unwrap_or_else(|| crate::window_frame::content_bounds(window));
        if hover
            .panel
            .get()
            .is_some_and(|panel| panel.contains_path(point, anchor, viewport))
        {
            return true;
        }
        let byte = self.editors[&node].information_pointer_byte(point, window, cx);
        byte == Some(hover.original_byte)
            || (anchor.contains(&point)
                && byte.is_some_and(|byte| (hover.range.start..hover.range.end).contains(&byte)))
    }

    // A changed, still-visible anchor gets one complete repaint before testing
    // a stationary pointer against its new panel.
    pub(super) fn refresh_information(
        &mut self,
        after_paint: bool,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(active) = self.information.as_ref() else {
            return false;
        };
        match self.information_position(active, window, cx) {
            Ok(Some(position)) if active.painted != Some(active.layout(&position, window)) => {
                cx.notify();
                true
            }
            Ok(Some(_)) => false,
            Ok(None) if !after_paint => false,
            Ok(None) | Err(_) => {
                self.information = None;
                cx.notify();
                false
            }
        }
    }

    pub(super) fn render_information(
        &mut self,
        window: &Window,
        cx: &Context<Self>,
    ) -> Option<AnyElement> {
        let active = self.information.as_ref()?;
        let position = match self.information_position(active, window, cx) {
            Ok(position) => position,
            Err(_) => {
                self.information = None;
                return None;
            }
        };
        let active = self.information.as_mut().expect("current card");
        let painted_panel = active.hover.as_ref().map(|hover| {
            hover.panel.set(None);
            hover.panel.clone()
        });
        active.painted = position
            .as_ref()
            .map(|position| active.layout(position, window));
        let layout = active.painted?;
        let content = panel(
            &active.content,
            window,
            cx,
            painted_panel,
            active.styled_scroll.as_ref(),
            layout,
        );
        Some(
            deferred(popup::Surface {
                trigger: Rc::new(Cell::new(layout.anchor)),
                geometry: None,
                fit_within: layout.viewport,
                placement: Placement {
                    side: Side::Top,
                    align: Align::Start,
                    offset: PANEL_GAP,
                },
                content,
            })
            .with_priority(24)
            .into_any_element(),
        )
    }

    pub(super) fn information_key(
        &mut self,
        key: &Keystroke,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if key.key != "escape" || key.modifiers.modified() {
            return false;
        }
        let Some(active) = self.information.as_ref() else {
            return false;
        };
        let had_visible_card = matches!(self.information_position(active, window, cx), Ok(Some(_)));
        self.information = None;
        cx.notify();
        if had_visible_card {
            window.prevent_default();
            cx.stop_propagation();
        }
        had_visible_card
    }
}

fn panel(
    content: &Content,
    window: &Window,
    cx: &App,
    painted_panel: Option<Rc<Cell<Option<PaintedPanel>>>>,
    styled_scroll: Option<&ScrollHandle>,
    layout: Layout,
) -> AnyElement {
    let width = layout.viewport.map_or(360., |viewport| {
        f64::from(f32::from(
            (viewport.size.width - px(24.)).clamp(px(1.), px(330.)),
        ))
    });
    let base = tooltip::panel(window, width)
        .id("gpuio-editor-information")
        .role(Role::Tooltip)
        .overflow_hidden()
        .text_color(rgba(0xf1f3f8ff))
        .gap(px(5.));
    let card = match content {
        Content::Hover(text) => base.aria_label("Hover information").child(
            div()
                .id("hover-text")
                .role(Role::Label)
                .aria_label(text.clone())
                .child(text.clone()),
        ),
        Content::StyledHover(content) => {
            let height = layout.viewport.map_or(px(180.), |viewport| {
                let available_side = (layout.anchor.top() - viewport.top())
                    .max(viewport.bottom() - layout.anchor.bottom())
                    - px(PANEL_GAP as f32 + 8.);
                available_side
                    .max(px(32.))
                    .min(viewport.size.height - px(16.))
                    .clamp(px(1.), px(180.))
            });
            // Keep wheel input in this surface. Scrolling the covered editor
            // would invalidate the current source anchor as the card scrolls.
            base.aria_label("Hover information")
                .occlude()
                .w(gpui::Length::Auto)
                .max_w(px(width as f32))
                .max_h(height)
                .child(
                    div()
                        .id("hover-text")
                        .role(Role::Label)
                        .aria_label(content.text.clone())
                        .font_family(crate::font_defaults::monospace(cx))
                        .text_size(px(11.))
                        .whitespace_normal()
                        .min_w(px(0.))
                        .min_h(px(0.))
                        .overflow_y_scroll()
                        .track_scroll(styled_scroll.expect("styled hover owns a scroll handle"))
                        .child(crate::styled_text::element(
                            content.text.clone().into(),
                            &content.spans,
                        )),
                )
        }
        Content::SignatureHelp(values) => {
            let signature = &values.signatures[values.active_signature as usize];
            let highlights = values.active_parameter.map(|index| {
                let parameter = &signature.parameters[index as usize];
                (
                    parameter.start as usize..parameter.end as usize,
                    HighlightStyle {
                        color: Some(rgba(0xaecbffff).into()),
                        ..Default::default()
                    },
                )
            });
            let summary = match &highlights {
                Some((range, _)) => format!(
                    "Signature help. Active parameter {}",
                    &signature.label[range.clone()]
                ),
                None => "Signature help".to_owned(),
            };
            let label = StyledText::new(signature.label.clone()).with_highlights(highlights);
            let mut card = base.aria_label(summary).child(
                div()
                    .id("signature-label")
                    .role(Role::Label)
                    .aria_label(signature.label.clone())
                    .child(label),
            );
            if values.signatures.len() > 1 {
                card = card.child(div().text_color(rgba(0xaab2c0ff)).child(format!(
                    "Signature {} of {}",
                    values.active_signature + 1,
                    values.signatures.len(),
                )));
            }
            if let Some(documentation) = &signature.documentation {
                card = card.child(
                    div()
                        .id("signature-documentation")
                        .role(Role::Label)
                        .aria_label(documentation.clone())
                        .child(documentation.clone()),
                );
            }
            card
        }
    };
    let Some(painted) = painted_panel else {
        return card.into_any_element();
    };

    // An absolute child of the bordered card measures only its interior.
    // Sample the outer painted surface so the border does not widen the gap.
    div()
        .flex()
        .flex_col()
        .child(card)
        .child(
            canvas(
                |_, _, _| (),
                move |bounds, _, window, _| {
                    let viewport = layout
                        .viewport
                        .unwrap_or_else(|| crate::window_frame::content_bounds(window));
                    let visible = bounds
                        .intersect(&viewport)
                        .intersect(&window.content_mask().bounds)
                        .intersect(&window.fully_visible_bounds());
                    painted.set(
                        (visible.size.width > px(0.) && visible.size.height > px(0.)).then_some(
                            PaintedPanel {
                                bounds: visible,
                                anchor: layout.anchor,
                                viewport,
                            },
                        ),
                    );
                },
            )
            .absolute()
            .top_0()
            .left_0()
            .size_full(),
        )
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::{point, size};

    fn bounds(left: f32, top: f32, width: f32, height: f32) -> Bounds<Pixels> {
        Bounds::new(point(px(left), px(top)), size(px(width), px(height)))
    }

    #[test]
    fn editor_information_painted_path_uses_only_the_current_facing_edges() {
        let viewport = bounds(0., 0., 440., 240.);
        let anchor = bounds(100., 60., 25., 16.);
        let above = PaintedPanel {
            bounds: bounds(28., 30., 225., 25.),
            anchor,
            viewport,
        };
        let contains =
            |panel: PaintedPanel, x, y| panel.contains_path(point(px(x), px(y)), anchor, viewport);
        assert!(contains(above, 110., 57.));
        assert!(contains(above, 220., 40.));
        assert!(!contains(above, 200., 57.));
        assert!(!contains(above, 113., 77.));
        let below = PaintedPanel {
            bounds: bounds(92., 81., 225., 25.),
            ..above
        };
        assert!(contains(below, 110., 78.));
        assert!(!contains(below, 200., 78.));
        let detached = PaintedPanel {
            bounds: bounds(92., 89., 225., 25.),
            ..above
        };
        assert!(!contains(detached, 110., 81.));
        let other_viewport = bounds(0., 0., 220., 240.);
        let relocated_anchor = bounds(100., 62., 25., 16.);
        let inside_old = point(px(220.), px(40.));
        assert!(!above.contains_path(inside_old, anchor, other_viewport));
        assert!(!above.contains_path(inside_old, relocated_anchor, viewport));
    }
}
