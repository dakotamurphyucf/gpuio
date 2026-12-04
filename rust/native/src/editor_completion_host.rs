//! Window-local completion interaction. The retained editor owns source edits.
use super::{View, choice_popup, editor::CompletionAnchor, editor_assistance::Ticket, popup};
use gpui::{
    AnyElement, App, Bounds, Context, IntoElement, Keystroke, Pixels, Window, deferred, px,
};
use gpuio_protocol::{
    editor_completion::DescribedCandidate,
    editor_document::Error,
    v1::{ChoiceAppearance, ChoiceConfig, ChoiceItem, Placement},
};
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
    sync::Arc,
};

const ROW_HEIGHT: Pixels = px(26.);

pub(super) struct Active {
    ticket: Ticket,
    candidates: Vec<DescribedCandidate>,
    details: Option<Arc<[Option<String>]>>,
    config: Arc<ChoiceConfig>,
    popup: Rc<RefCell<choice_popup::State>>,
    viewport: Cell<Bounds<Pixels>>,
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

    pub(in crate::host) fn painted_active_row(
        &self,
    ) -> Option<(String, Bounds<Pixels>, Bounds<Pixels>)> {
        let popup = self.popup.borrow();
        let id = popup.navigation.active.as_ref()?;
        let row = popup.option_probes.borrow().get(id)?.bounds;
        Some((id.clone(), row, popup.popup_bounds.get()))
    }
}

impl View {
    pub(super) fn set_completion(
        &mut self,
        ticket: Ticket,
        candidates: Option<Vec<DescribedCandidate>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), Error> {
        if let Some(candidates) = candidates {
            let editor = self.editors.get(&ticket.node).ok_or(Error::StaleView)?;
            let described = candidates
                .iter()
                .any(|candidate| candidate.detail.is_some());
            let anchor = editor.completion_anchor(
                &ticket,
                Some(&candidates),
                choice_popup::minimum_row_viewport(ROW_HEIGHT, described),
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
                        label: candidate.candidate.label.clone(),
                        disabled: false,
                    })
                    .collect(),
                selected: None,
                disabled: false,
            });
            let details = described.then(|| {
                candidates
                    .iter()
                    .map(|candidate| candidate.detail.clone())
                    .collect()
            });
            let mut popup = choice_popup::State::default();
            popup.trigger.set(anchor.caret);
            popup.open(&config);
            self.completion = Some(Active {
                ticket,
                candidates,
                details,
                config,
                popup: Rc::new(RefCell::new(popup)),
                viewport: Cell::new(anchor.viewport),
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
        Ok(())
    }

    fn completion_position(
        &self,
        active: &Active,
        window: &Window,
        cx: &App,
    ) -> Option<CompletionAnchor> {
        if !active.popup.borrow().open {
            return None;
        }
        let ticket = &active.ticket;
        self.editors
            .get(&ticket.node)?
            .completion_anchor(
                ticket,
                None,
                choice_popup::minimum_row_viewport(ROW_HEIGHT, active.details.is_some()),
                window,
                cx,
            )
            .ok()
    }

    pub(super) fn refresh_completion(&mut self, window: &Window, cx: &mut Context<Self>) {
        let Some(active) = self.completion.as_ref() else {
            return;
        };
        match self.completion_position(active, window, cx) {
            Some(anchor) => {
                let popup = active.popup.borrow();
                let moved = popup.trigger.replace(anchor.caret) != anchor.caret;
                let resized = active.viewport.replace(anchor.viewport) != anchor.viewport;
                if moved || resized {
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
        let Some(anchor) = self.completion_position(active, window, cx) else {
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
            popup_width: if active.details.is_some() { 330. } else { 272. },
            row_height: ROW_HEIGHT.into(),
            max_visible_rows: 6,
            ..Default::default()
        });
        {
            let mut popup = active.popup.borrow_mut();
            popup.trigger.set(anchor.caret);
            popup.reconcile(&active.config, &appearance, true, anchor.viewport.size);
        }
        active.viewport.set(anchor.viewport);
        let content = choice_popup::element_within(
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
                details: active.details.clone(),
                selected_style: None,
            },
            window,
            anchor.viewport.size,
        );
        Some(
            deferred(popup::Surface {
                trigger: active.popup.borrow().trigger.clone(),
                placement: Placement {
                    offset: 3.,
                    ..Placement::default()
                },
                geometry: None,
                fit_within: Some(anchor.viewport),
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
            || !matches!(key.key.as_str(), "up" | "down" | "enter" | "tab" | "escape")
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
            "enter" | "tab" => {
                let popup = active.popup.borrow();
                let id = popup.navigation.active.clone();
                if key.key == "tab" {
                    let bounds = popup.popup_bounds.get();
                    if id.is_none() || bounds.size.width <= px(0.) || bounds.size.height <= px(0.) {
                        return false;
                    }
                }
                let ticket = active.ticket.clone();
                drop(popup);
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
        if let Some(anchor) = position
            && let Ok(index) = id.parse::<usize>()
            && let Some(described) = active.candidates.into_iter().nth(index)
            && let Some(editor) = self.editors.get(&ticket.node)
        {
            // Validation failure leaves the document, selection and undo unchanged.
            let candidate = described.candidate;
            let _ = editor.document_edit(
                anchor.revision,
                vec![candidate.edit],
                candidate.selection,
                window,
                cx,
            );
        }
        cx.notify();
    }
}
