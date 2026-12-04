//! Exact completion admission and caret sampling on the native source entity.
use super::{Instance, State};
use gpui::{App, Bounds, Pixels, Window};
use gpuio_protocol::{
    editor_completion::DescribedCandidate,
    editor_document::{Error, Handle},
};

pub(in crate::host) struct CompletionAnchor {
    pub revision: i64,
    pub caret: Bounds<Pixels>,
    pub viewport: Bounds<Pixels>,
}

impl Instance {
    pub(in crate::host) fn completion_anchor(
        &self,
        handle: &Handle,
        generation: i64,
        request: i64,
        candidates: Option<&[DescribedCandidate]>,
        window: &Window,
        cx: &App,
    ) -> Result<CompletionAnchor, Error> {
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
        let (caret, viewport) = editor
            .bridge_anchor_geometry(&(head..head), window)
            .map_err(|_| Error::ViewHidden)?;
        let viewport = viewport.intersect(&crate::window_frame::content_bounds(window));
        if viewport.size.width <= gpui::px(0.)
            || viewport.size.height <= gpui::px(0.)
            || !caret.is_contained_within(&viewport)
        {
            return Err(Error::ViewHidden);
        }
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
        Ok(CompletionAnchor {
            revision: context.revision,
            caret,
            viewport,
        })
    }
}
