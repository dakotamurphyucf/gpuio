//! Route exact editor assistance to its retained instance and window surface.
use super::{View, editor::CompletionPlacement};
use gpui::{Context, Pixels, Point, Window};
use gpuio_protocol::{
    NodeId,
    editor_assistance::{self as wire, Request},
    editor_document::{Error, Handle, Response},
};

#[derive(Clone, PartialEq, Eq)]
pub(super) struct Ticket {
    pub document: Handle,
    pub node: NodeId,
    pub generation: i64,
    pub request: i64,
}

pub(super) struct Pointer {
    document: Handle,
    node: NodeId,
}

impl View {
    pub(super) fn editor_assistance_request(
        &mut self,
        document: Handle,
        node: NodeId,
        message: Request,
        correlation: i64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<Option<Response>, Error> {
        let ticket = |generation, request| Ticket {
            document: document.clone(),
            node,
            generation,
            request,
        };
        match message {
            Request::PresentCompletion(generation, request, candidates) => {
                let candidates = candidates.into_iter().map(Into::into).collect();
                self.present_completion(
                    ticket(generation, request),
                    candidates,
                    CompletionPlacement::Caret,
                    None,
                    window,
                    cx,
                )?;
            }
            Request::PresentDescribedCompletion(generation, request, candidates) => {
                self.present_completion(
                    ticket(generation, request),
                    candidates,
                    CompletionPlacement::Caret,
                    None,
                    window,
                    cx,
                )?;
            }
            Request::PresentCompletionWithEditorStrip(generation, request, candidates) => {
                self.present_completion(
                    ticket(generation, request),
                    candidates,
                    CompletionPlacement::CaretOrEditorStrip,
                    None,
                    window,
                    cx,
                )?;
            }
            Request::PresentStyledCompletion(
                generation,
                request,
                placement,
                appearance,
                candidates,
            ) => {
                use gpuio_protocol::editor_completion::Placement;
                let placement = match placement {
                    Placement::Caret => CompletionPlacement::Caret,
                    Placement::CaretOrEditorStrip => CompletionPlacement::CaretOrEditorStrip,
                };
                self.present_completion(
                    ticket(generation, request),
                    candidates,
                    placement,
                    Some(appearance),
                    window,
                    cx,
                )?;
            }
            Request::DismissCompletion(generation, request) => {
                self.dismiss_completion(&ticket(generation, request), cx)?;
            }
            Request::PresentInformation(generation, request, range, content) => {
                self.present_information(ticket(generation, request), range, content, window, cx)?;
            }
            Request::DismissInformation(generation, request) => {
                self.dismiss_information(&ticket(generation, request), cx)?;
            }
            message => {
                let tracks_pointer = matches!(message, Request::TriggerAtPointer);
                let editor = self.editors.get(&node).ok_or(Error::StaleView)?;
                let result = editor.assistance_request(message, correlation, window, cx);
                if tracks_pointer && result.is_ok() {
                    self.assistance_pointer = Some(Pointer { document, node });
                    cx.notify();
                }
                self.refresh_completion(window, cx);
                self.refresh_information(false, window, cx);
                return result;
            }
        }
        Ok(Some(Response::Assistance(wire::Response::Ack)))
    }

    pub(super) fn move_assistance_pointer(
        &mut self,
        position: Option<Point<Pixels>>,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        let Some(pointer) = self.assistance_pointer.as_ref() else {
            return;
        };
        if position.is_some_and(|point| {
            self.information_keeps_pointer(&pointer.document, pointer.node, point, window, cx)
        }) {
            return;
        }
        if !self.editors.get(&pointer.node).is_some_and(|editor| {
            editor.move_assistance_pointer(&pointer.document, position, window, cx)
        }) {
            self.assistance_pointer = None;
        }
        self.refresh_information(false, window, cx);
    }

    pub(super) fn observe_assistance_pointer(&self, window: &mut Window, cx: &mut Context<Self>) {
        if self.assistance_pointer.is_none() {
            return;
        }
        let owner = cx.weak_entity();
        let moved = owner.clone();
        window.on_mouse_event(move |event: &gpui::MouseMoveEvent, phase, window, cx| {
            if phase.capture() {
                let _ = moved.update(cx, |view, cx| {
                    view.move_assistance_pointer(Some(event.position), window, cx);
                });
            }
        });
        window.on_mouse_event(move |_: &gpui::MouseExitEvent, phase, window, cx| {
            if phase.capture() {
                let _ = owner.update(cx, |view, cx| {
                    view.move_assistance_pointer(None, window, cx);
                });
            }
        });
    }
}
