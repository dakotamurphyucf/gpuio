//! Passive native tooltip for one exact retained-editor assistance ticket.
use super::{View, editor_assistance::Ticket, popup, tooltip};
use gpui::{
    AnyElement, App, Bounds, Context, HighlightStyle, Keystroke, Pixels, Role, StyledText, Window,
    deferred, div, prelude::*, px, rgba,
};
use gpuio_protocol::{
    editor_assistance::Range,
    editor_document::Error,
    editor_information::Content,
    v1::{Align, Placement, Side},
};
use std::{cell::Cell, rc::Rc};

pub(super) struct Active {
    ticket: Ticket,
    range: Option<Range>,
    content: Content,
    painted: Option<Bounds<Pixels>>,
}

#[cfg(all(test, feature = "native-image-tests"))]
impl Active {
    pub(in crate::host) fn painted_anchor(&self) -> Option<Bounds<Pixels>> {
        self.painted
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
        editor.information_position(&ticket, range, true, window, cx)?;
        self.information = Some(Active {
            ticket,
            range,
            content,
            painted: None,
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
    ) -> Result<Option<Bounds<Pixels>>, Error> {
        self.editors
            .get(&active.ticket.node)
            .ok_or(Error::StaleView)?
            .information_position(&active.ticket, active.range, false, window, cx)
    }

    pub(super) fn refresh_information(
        &mut self,
        after_paint: bool,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        let Some(active) = self.information.as_ref() else {
            return;
        };
        match self.information_position(active, window, cx) {
            Ok(Some(bounds)) => {
                if active.painted != Some(bounds) {
                    cx.notify();
                }
            }
            Ok(None) if !after_paint => {}
            Ok(None) | Err(_) => {
                self.information = None;
                cx.notify();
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
        active.painted = position;
        let bounds = position?;
        let content = panel(&active.content, window);
        Some(
            deferred(popup::Surface {
                trigger: Rc::new(Cell::new(bounds)),
                geometry: None,
                placement: Placement {
                    side: Side::Top,
                    align: Align::Start,
                    offset: 5.,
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

fn panel(content: &Content, window: &Window) -> AnyElement {
    let base = tooltip::panel(window, 360.)
        .id("gpuio-editor-information")
        .role(Role::Tooltip)
        .overflow_hidden()
        .text_color(rgba(0xf1f3f8ff))
        .gap(px(5.));
    match content {
        Content::Hover(text) => base.aria_label("Hover information").child(
            div()
                .id("hover-text")
                .role(Role::Label)
                .aria_label(text.clone())
                .child(text.clone()),
        ),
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
    }
    .into_any_element()
}
