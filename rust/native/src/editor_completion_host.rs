//! Window-local completion interaction. The retained editor owns source edits.
use super::{View, choice_popup, popup};
use gpui::{AnyElement, App, Bounds, Context, IntoElement, Keystroke, Pixels, Window, deferred};
use gpuio_protocol::{
    NodeId, editor_assistance as assistance,
    editor_completion::Candidate,
    editor_document::{Error, Handle, Response},
    v1::{ChoiceAppearance, ChoiceConfig, ChoiceItem, Placement},
};
use std::{cell::RefCell, rc::Rc, sync::Arc};

#[derive(Clone, PartialEq, Eq)]
struct Ticket {
    document: Handle,
    node: NodeId,
    generation: i64,
    request: i64,
}

pub(super) struct Active {
    ticket: Ticket,
    candidates: Vec<Candidate>,
    config: Arc<ChoiceConfig>,
    popup: Rc<RefCell<choice_popup::State>>,
}

#[cfg(all(test, feature = "native-image-tests"))]
impl Active {
    pub(in crate::host) fn painted_row(&self, id: &str) -> Option<Bounds<Pixels>> {
        self.popup
            .borrow()
            .option_probes
            .borrow()
            .get(id)
            .map(|probe| probe.bounds)
    }
}

impl View {
    pub(super) fn editor_assistance_request(
        &mut self,
        document: Handle,
        node: NodeId,
        message: assistance::Request,
        correlation: i64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<Option<Response>, Error> {
        let editor = self.editors.get(&node).ok_or(Error::StaleView)?;
        let (generation, request, candidates) = match message {
            assistance::Request::PresentCompletion(generation, request, candidates) => {
                (generation, request, Some(candidates))
            }
            assistance::Request::DismissCompletion(generation, request) => {
                (generation, request, None)
            }
            message => {
                let result = editor.assistance_request(message, correlation, window, cx);
                self.refresh_completion(window, cx);
                return result;
            }
        };
        let ticket = Ticket {
            document,
            node,
            generation,
            request,
        };
        if let Some(candidates) = candidates {
            let (_, bounds) = editor.completion_anchor(
                &ticket.document,
                generation,
                request,
                Some(&candidates),
                window,
                cx,
            )?;
            let config = Arc::new(ChoiceConfig {
                label: "Completions".to_string(),
                items: candidates
                    .iter()
                    .enumerate()
                    .map(|(index, candidate)| ChoiceItem {
                        id: index.to_string(),
                        label: candidate.label.clone(),
                        disabled: false,
                    })
                    .collect(),
                selected: None,
                disabled: false,
            });
            let mut popup = choice_popup::State::default();
            popup.trigger.set(bounds);
            popup.open(&config);
            self.completion = Some(Active {
                ticket,
                candidates,
                config,
                popup: Rc::new(RefCell::new(popup)),
            });
            cx.notify();
        } else if self
            .completion
            .as_ref()
            .is_some_and(|active| active.ticket == ticket)
        {
            self.completion = None;
            cx.notify();
        } else {
            return Err(Error::StaleRequest);
        }
        Ok(Some(Response::Assistance(assistance::Response::Ack)))
    }

    fn completion_position(
        &self,
        active: &Active,
        window: &Window,
        cx: &App,
    ) -> Option<(i64, Bounds<Pixels>)> {
        if !active.popup.borrow().open {
            return None;
        }
        let ticket = &active.ticket;
        let (context, bounds) = self
            .editors
            .get(&ticket.node)?
            .completion_anchor(
                &ticket.document,
                ticket.generation,
                ticket.request,
                None,
                window,
                cx,
            )
            .ok()?;
        Some((context.revision, bounds))
    }

    pub(super) fn refresh_completion(&mut self, window: &Window, cx: &mut Context<Self>) {
        let Some(active) = self.completion.as_ref() else {
            return;
        };
        match self.completion_position(active, window, cx) {
            Some((_, bounds)) => {
                let popup = active.popup.borrow();
                if popup.trigger.replace(bounds) != bounds {
                    cx.notify();
                }
            }
            None => {
                self.completion = None;
                cx.notify();
            }
        }
    }

    pub(super) fn render_completion(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let active = self.completion.as_ref()?;
        let Some((_, bounds)) = self.completion_position(active, window, cx) else {
            self.completion = None;
            return None;
        };
        let ticket = active.ticket.clone();
        let view = cx.weak_entity();
        let choose: choice_popup::Choose = Rc::new(move |id, window, cx| {
            let _ = view.update(cx, |view, cx| {
                view.accept_completion(&ticket, id, window, cx);
            });
        });
        let appearance = Arc::new(ChoiceAppearance {
            popup_width: 272.,
            row_height: 26.,
            max_visible_rows: 6,
            ..Default::default()
        });
        active.popup.borrow().trigger.set(bounds);
        let content = choice_popup::element(
            choice_popup::Render {
                config: &active.config,
                appearance,
                state: active.popup.clone(),
                choose,
                owner: cx.entity_id(),
                active_descendant_owner: Some(self.editors[&active.ticket.node].focus_handle(cx)),
                fill_rows: true,
                pointer: true,
                menu: false,
                decoration: None,
                selected_style: None,
            },
            window,
        );
        Some(
            deferred(popup::Surface {
                trigger: active.popup.borrow().trigger.clone(),
                placement: Placement {
                    offset: 3.,
                    ..Placement::default()
                },
                geometry: None,
                content: content.into_any_element(),
            })
            .with_priority(25)
            .into_any_element(),
        )
    }

    pub(super) fn completion_key(
        &mut self,
        key: &Keystroke,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if key.modifiers.modified()
            || !matches!(key.key.as_str(), "up" | "down" | "enter" | "escape")
        {
            return false;
        }
        let Some(active) = self.completion.as_ref() else {
            return false;
        };
        if self.completion_position(active, window, cx).is_none() {
            self.completion = None;
            cx.notify();
            return false;
        }
        match key.key.as_str() {
            "up" | "down" => {
                let mut popup = active.popup.borrow_mut();
                popup.navigation.navigate(&active.config, &key.key);
                popup.reveal(&active.config);
            }
            "enter" => {
                let id = active.popup.borrow().navigation.active.clone();
                let ticket = active.ticket.clone();
                if let Some(id) = id {
                    self.accept_completion(&ticket, &id, window, cx);
                }
            }
            "escape" => self.completion = None,
            _ => return false,
        }
        window.prevent_default();
        cx.stop_propagation();
        cx.notify();
        true
    }

    fn accept_completion(
        &mut self,
        ticket: &Ticket,
        id: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(active) = self
            .completion
            .as_ref()
            .filter(|offer| &offer.ticket == ticket)
        else {
            return;
        };
        let position = self.completion_position(active, window, cx);
        let active = self.completion.take().expect("matching offer");
        if let Some((revision, _)) = position
            && let Ok(index) = id.parse::<usize>()
            && let Some(candidate) = active.candidates.into_iter().nth(index)
            && let Some(editor) = self.editors.get(&ticket.node)
        {
            // The atomic editor path validates the output selection and edits
            // together. A rejection leaves text, selection and undo untouched.
            let _ = editor.document_edit(
                revision,
                vec![candidate.edit],
                candidate.selection,
                window,
                cx,
            );
        }
        cx.notify();
    }
}
