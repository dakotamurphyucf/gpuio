//! Read-only eligibility, native anchor sampling and single-use publication.
use super::{Instance, State};
use crate::host::editor_assistance::Ticket;
use gpui::{App, Bounds, Pixels, Window, point, px, size};
use gpuio_protocol::{
    editor_anchor::{Observation, Query, Scope, Target, Unavailable},
    editor_assistance::Range,
    editor_document::Error,
};

impl Instance {
    pub(in crate::host) fn information_position(
        &self,
        ticket: &Ticket,
        range: Option<Range>,
        consume: bool,
        window: &Window,
        cx: &App,
    ) -> Result<Option<Bounds<Pixels>>, Error> {
        let State::SourceEditor(entity) = &self.state else {
            return Err(Error::StaleView);
        };
        if self.document.as_deref() != Some(&ticket.document) {
            return Err(Error::StaleView);
        }
        let attachment = self.route.attachment();
        let editor = entity.read(cx);
        let context = self.route.assistance_context(editor, window, cx);
        if consume {
            let mut session = self.route.session.borrow_mut();
            let state = session
                .editor_documents
                .assistance(&ticket.document, attachment)?;
            self.route
                .transport
                .editor_document_change(state.observe(context.clone()));
        }
        let (current, pointer) = {
            let session = self.route.session.borrow();
            let state = session
                .editor_documents
                .assistance_state(&ticket.document, attachment)?;
            (
                state.is_current(ticket.generation, ticket.request, &context),
                state.pointer_byte(),
            )
        };
        if !current {
            return Err(Error::StaleRequest);
        }
        let query = Query {
            scope: Scope::Assistance(ticket.generation, context.revision),
            target: range.map_or(Target::Caret, Target::Range),
        };
        let observation = self.route.sample_anchor(editor, query, window, cx)?;
        let geometry = match observation {
            Observation::Visible(_, geometry) => geometry,
            Observation::Unavailable(Unavailable::Unpainted) if !consume => return Ok(None),
            Observation::Unavailable(Unavailable::Composing) => return Err(Error::Composing),
            Observation::Unavailable(Unavailable::Disabled) => return Err(Error::NotEditable),
            Observation::Unavailable(_) => return Err(Error::ViewHidden),
        };
        if let Some(expected) = pointer {
            let current = editor
                .bridge_pointer_byte(window.mouse_position(), window)
                .map(|byte| byte as i64);
            if current != Some(expected) {
                return Err(Error::StaleRequest);
            }
        }
        if consume {
            self.route
                .session
                .borrow_mut()
                .editor_documents
                .assistance(&ticket.document, attachment)?
                .with_current(ticket.generation, ticket.request, |_| Ok(()))?;
        }
        Ok(Some(Bounds::new(
            point(px(geometry.x as f32), px(geometry.y as f32)),
            size(px(geometry.width as f32), px(geometry.height as f32)),
        )))
    }
}
