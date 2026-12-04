//! Exact completion admission and caret sampling on the native source entity.
use super::{Instance, State};
use crate::host::editor_assistance::Ticket;
use gpui::{App, Bounds, Pixels, Size, Window};
use gpuio_protocol::{editor_completion::DescribedCandidate, editor_document::Error};

pub(in crate::host) struct CompletionAnchor {
    pub revision: i64,
    pub caret: Bounds<Pixels>,
    pub viewport: Bounds<Pixels>,
}

fn caret_visible(caret: Bounds<Pixels>, viewport: Bounds<Pixels>) -> bool {
    caret.left() >= viewport.left()
        && caret.left() < viewport.right()
        && caret.right() <= viewport.right()
        && caret.top() >= viewport.top()
        && caret.bottom() <= viewport.bottom()
}

impl Instance {
    pub(in crate::host) fn completion_anchor(
        &self,
        ticket: &Ticket,
        candidates: Option<&[DescribedCandidate]>,
        minimum_viewport: Size<Pixels>,
        window: &Window,
        cx: &App,
    ) -> Result<CompletionAnchor, Error> {
        let State::SourceEditor(entity) = &self.state else {
            return Err(Error::StaleView);
        };
        let handle = &ticket.document;
        if self.document.as_deref() != Some(handle) {
            return Err(Error::StaleView);
        }
        let attachment = self.route.attachment();
        let editor = entity.read(cx);
        let context = self.route.assistance_context(editor, window, cx);
        if candidates.is_some() {
            let mut session = self.route.session.borrow_mut();
            let state = session.editor_documents.assistance(handle, attachment)?;
            self.route
                .transport
                .editor_document_change(state.observe(context.clone()));
        }
        let current = self
            .route
            .session
            .borrow()
            .editor_documents
            .assistance_state(handle, attachment)?
            .is_current(ticket.generation, ticket.request, &context);
        if !current {
            return Err(Error::StaleRequest);
        }
        if context.composition.is_some() {
            return Err(Error::Composing);
        }
        if self.config.read_only || self.document_disabled() {
            return Err(Error::NotEditable);
        }
        if !context.focused || !context.available {
            return Err(Error::ViewHidden);
        }
        let head = context.selection.head as usize;
        let (caret, viewport) = editor
            .bridge_anchor_geometry(&(head..head), window)
            .map_err(|_| Error::ViewHidden)?;
        let viewport = viewport.intersect(&crate::window_frame::content_bounds(window));
        if viewport.size.width < minimum_viewport.width
            || viewport.size.height < minimum_viewport.height
            || !caret_visible(caret, viewport)
        {
            return Err(Error::ViewHidden);
        }
        if let Some(candidates) = candidates {
            let mut session = self.route.session.borrow_mut();
            session
                .editor_documents
                .assistance(handle, attachment)?
                .with_current(ticket.generation, ticket.request, |_| {
                    for described in candidates {
                        let edit = &described.candidate.edit;
                        let range = edit.start as usize..edit.end as usize;
                        if !editor.bridge_valid_source_range(&range) {
                            return Err(Error::InvalidRange);
                        }
                    }
                    Ok(())
                })?;
        }
        Ok(CompletionAnchor {
            revision: context.revision,
            caret,
            viewport,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::{point, px, size};

    #[test]
    fn a_complete_caret_can_touch_the_bottom_but_must_start_inside_the_right_edge() {
        let viewport = Bounds::new(point(px(12.), px(20.)), size(px(240.), px(80.)));
        let caret = |x, y| Bounds::new(point(px(x), px(y)), size(px(0.), px(17.)));
        assert!(caret_visible(caret(12., 83.), viewport));
        assert!(!caret_visible(caret(12., 84.), viewport));
        assert!(!caret_visible(caret(252., 83.), viewport));
    }
}
