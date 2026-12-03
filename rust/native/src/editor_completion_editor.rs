//! Exact completion admission and caret sampling on the native source entity.
use super::{Instance, State};
use gpui::{App, Bounds, Pixels, Window};
use gpuio_protocol::{
    editor_assistance::Context,
    editor_completion::DescribedCandidate,
    editor_document::{Error, Handle},
};

impl Instance {
    pub(in crate::host) fn completion_anchor(
        &self,
        handle: &Handle,
        generation: i64,
        request: i64,
        candidates: Option<&[DescribedCandidate]>,
        window: &Window,
        cx: &App,
    ) -> Result<(Context, Bounds<Pixels>), Error> {
        let State::SourceEditor(entity) = &self.state else {
            return Err(Error::StaleView);
        };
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
            .is_current(generation, request, &context);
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
        let caret = editor
            .bridge_anchor_bounds(&(head..head), window)
            .map_err(|_| Error::ViewHidden)?;
        if let Some(candidates) = candidates {
            let mut session = self.route.session.borrow_mut();
            session
                .editor_documents
                .assistance(handle, attachment)?
                .with_current(generation, request, |_| {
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
        Ok((context, caret))
    }
}
