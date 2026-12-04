//! Paint and lifetime observations for one retained editor.
use super::{Instance, Route, State};
use gpui::{App, Bounds, Focusable, Pixels, Window};
use gpui_base::input::{BridgeAnchorUnavailable, InputBaseState, InputModeKind};
use gpuio_protocol::{
    editor_anchor::{Observation, Query, Request, Response, Scope, Target, Unavailable},
    editor_assistance::Range,
    editor_document::{self as document, Error},
    editor_geometry::Snapshot,
};

#[derive(Clone, Copy)]
pub(super) enum Paint {
    Pending,
    Complete,
}

pub(super) struct Pending {
    query: Query,
    after: Observation,
    correlation: i64,
}

impl Route {
    pub(super) fn sample_anchor<M: InputModeKind>(
        &self,
        state: &InputBaseState<M>,
        query: Query,
        window: &Window,
        cx: &App,
    ) -> Result<Observation, Error> {
        self.sample_anchor_with_viewport(state, query, window, cx)
            .map(|(observation, _)| observation)
    }

    pub(super) fn sample_anchor_with_viewport<M: InputModeKind>(
        &self,
        state: &InputBaseState<M>,
        query: Query,
        window: &Window,
        cx: &App,
    ) -> Result<(Observation, Option<Bounds<Pixels>>), Error> {
        use Observation::Unavailable as Missing;
        if state.bridge_revision() != query.scope.revision() {
            return Err(Error::StaleRevision);
        }
        // The marked string is an input-method preview. Its offsets do
        // not attest original source range boundaries.
        if state.bridge_composition().is_some() {
            return Ok((Missing(Unavailable::Composing), None));
        }
        let range = match query.target {
            Target::Caret => {
                let (_, head) = state.bridge_selection();
                head..head
            }
            Target::Range(range) | Target::Diagnostic(_, _, range) => {
                let start = usize::try_from(range.start).map_err(|_| Error::InvalidRange)?;
                let end = usize::try_from(range.end).map_err(|_| Error::InvalidRange)?;
                if let Target::Diagnostic(request, index, _) = query.target
                    && (!matches!(query.scope, Scope::Assistance(..))
                        || !state.source_diagnostic_matches(request, index as usize, &(start..end)))
                {
                    return Err(Error::StaleRequest);
                }
                start..end
            }
        };
        if !state.bridge_valid_source_range(&range) {
            return Err(Error::InvalidRange);
        }
        if state.presentation().is_disabled() {
            return Ok((Missing(Unavailable::Disabled), None));
        }
        if !self.gate.borrow().eligible(self.node) {
            return Ok((Missing(Unavailable::Hidden), None));
        }
        let focus = state.focus_handle(cx);
        if !focus.is_rendered(window) {
            return Ok((Missing(Unavailable::Unpainted), None));
        }
        if !window.is_window_active() || !focus.is_focused(window) {
            return Ok((Missing(Unavailable::Unfocused), None));
        }
        let (bounds, viewport) = match state.bridge_anchor_geometry(&range, window) {
            Ok(bounds) => bounds,
            Err(BridgeAnchorUnavailable::Unpainted) => {
                return Ok((Missing(Unavailable::Unpainted), None));
            }
            Err(BridgeAnchorUnavailable::Clipped) => {
                return Ok((Missing(Unavailable::Clipped), None));
            }
        };
        let snapshot = Snapshot {
            revision: state.bridge_revision(),
            x: f32::from(bounds.left()) as f64,
            y: f32::from(bounds.top()) as f64,
            width: f32::from(bounds.size.width) as f64,
            height: f32::from(bounds.size.height) as f64,
        };
        let value = Observation::Visible(
            Range {
                start: range.start as i64,
                end: range.end as i64,
            },
            snapshot,
        );
        value
            .is_valid_for(query)
            .then_some((value, Some(viewport)))
            .ok_or(Error::NativeFailure)
    }

    pub(super) fn publish_anchor<M: InputModeKind>(
        &self,
        state: &InputBaseState<M>,
        window: &Window,
        cx: &App,
        paint: Paint,
    ) {
        let mut waiting = self.anchor_waiting.borrow_mut();
        let Some(waiter) = waiting.as_ref() else {
            return;
        };
        let value = self.sample_anchor(state, waiter.query, window, cx);
        // State can invalidate the last paint before the replacement frame.
        // Sample again after that frame before publishing an unavailable edge.
        if value == Ok(waiter.after)
            || (matches!(paint, Paint::Pending)
                && value == Ok(Observation::Unavailable(Unavailable::Unpainted)))
        {
            return;
        }
        self.transport.editor_document_change(Some((
            waiter.correlation,
            value.map_or_else(document::Response::Failed, checked_response),
        )));
        waiting.take();
    }

    pub(super) fn close_anchor(&self) {
        if let Some(waiter) = self.anchor_waiting.borrow_mut().take() {
            self.transport.editor_document_change(Some((
                waiter.correlation,
                document::Response::Failed(Error::StaleView),
            )));
        }
    }
}

fn checked_response(value: Observation) -> document::Response {
    document::Response::Anchor(Response::Observed(value))
}

impl Instance {
    pub(in crate::host) fn has_anchor_waiter(&self) -> bool {
        self.route.anchor_waiting.borrow().is_some()
    }

    pub(in crate::host) fn refresh_anchor(&self, window: &Window, cx: &App) {
        if let State::SourceEditor(entity) = &self.state {
            self.route
                .publish_anchor(entity.read(cx), window, cx, Paint::Complete);
        }
    }

    pub(in crate::host) fn anchor_request(
        &self,
        request: Request,
        correlation: i64,
        window: &Window,
        cx: &App,
    ) -> Result<Option<document::Response>, Error> {
        let State::SourceEditor(entity) = &self.state else {
            return Err(Error::StaleView);
        };
        let handle = self.document.as_ref().ok_or(Error::StaleView)?;
        let mut waiting = self.route.anchor_waiting.borrow_mut();
        let (query, after) = match request {
            Request::Read(query) => (query, None),
            Request::AwaitChange(query, after) => {
                if waiting.is_some() {
                    return Err(Error::Busy);
                }
                (query, Some(after))
            }
            Request::CancelWait => {
                if waiting
                    .as_ref()
                    .is_some_and(|waiter| waiter.correlation == correlation)
                {
                    waiting.take();
                    self.route.transport.editor_document_change(Some((
                        correlation,
                        document::Response::Anchor(Response::WaitCancelled),
                    )));
                }
                return Ok(None);
            }
        };
        let attachment = self.route.attachment();
        match query.scope {
            Scope::Placement(expected, _) if attachment == expected => {}
            Scope::Assistance(generation, _) => {
                let current = self
                    .route
                    .session
                    .borrow()
                    .editor_documents
                    .attachment_generation(handle, attachment)?;
                if current != generation {
                    return Err(Error::StaleView);
                }
            }
            Scope::Placement(_, _) => return Err(Error::StaleView),
        }
        let value = self
            .route
            .sample_anchor(entity.read(cx), query, window, cx)?;
        if let Some(after) = after.filter(|after| *after == value) {
            *waiting = Some(Pending {
                query,
                after,
                correlation,
            });
            return Ok(None);
        }
        Ok(Some(checked_response(value)))
    }
}
