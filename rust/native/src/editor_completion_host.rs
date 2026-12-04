//! Window-local completion interaction. The retained editor owns source edits.
use super::{
    View, choice_popup,
    editor::{CompletionAnchor, CompletionPlacement},
    editor_assistance::Ticket,
    popup,
};
use gpui::{
    AnyElement, App, Bounds, Context, Element, EntityId, GlobalElementId, InspectorElementId,
    IntoElement, Keystroke, LayoutId, Pixels, Window, deferred, px,
};
use gpuio_protocol::{
    NodeId,
    editor_completion::DescribedCandidate,
    editor_document::Error,
    v1::{Align, ChoiceAppearance, ChoiceConfig, ChoiceItem, Placement},
};
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
    sync::Arc,
};

const ROW_HEIGHT: Pixels = px(26.);

/// A parent can move or clip the editor after render, before the deferred popup
/// registers its hitboxes. Skip that frame until its new anchor has painted.
struct CheckedPopup {
    surface: AnyElement,
    editor_prepaint: Rc<Cell<Option<bool>>>,
    owner: EntityId,
}

impl IntoElement for CheckedPopup {
    type Element = Self;

    fn into_element(self) -> Self {
        self
    }
}

impl Element for CheckedPopup {
    type RequestLayoutState = ();
    type PrepaintState = bool;

    fn id(&self) -> Option<gpui::ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, ()) {
        (self.surface.request_layout(window, cx), ())
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) -> bool {
        match self.editor_prepaint.get() {
            Some(true) => {
                self.surface.prepaint(window, cx);
                true
            }
            Some(false) => {
                let owner = self.owner;
                window.defer(cx, move |_, cx| cx.notify(owner));
                false
            }
            None => false,
        }
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        _: &mut (),
        visible: &mut bool,
        window: &mut Window,
        cx: &mut App,
    ) {
        if *visible {
            self.surface.paint(window, cx);
        }
    }
}

pub(super) struct Active {
    ticket: Ticket,
    candidates: Vec<DescribedCandidate>,
    details: Option<Arc<[Option<String>]>>,
    config: Arc<ChoiceConfig>,
    popup: Rc<RefCell<choice_popup::State>>,
    viewport: Cell<Bounds<Pixels>>,
    placement: CompletionPlacement,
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
    ) -> Option<(String, choice_popup::OptionProbe)> {
        let popup = self.popup.borrow();
        let id = popup.navigation.active.as_ref()?;
        let row = *popup.option_probes.borrow().get(id)?;
        Some((id.clone(), row))
    }
}

impl View {
    pub(super) fn present_completion(
        &mut self,
        ticket: Ticket,
        candidates: Vec<DescribedCandidate>,
        placement: CompletionPlacement,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), Error> {
        let editor = self.editors.get(&ticket.node).ok_or(Error::StaleView)?;
        let described = candidates
            .iter()
            .any(|candidate| candidate.detail.is_some());
        let anchor = editor.completion_anchor(
            &ticket,
            Some(&candidates),
            choice_popup::minimum_row_viewport(ROW_HEIGHT, described),
            placement,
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
        popup.trigger.set(anchor.trigger);
        popup.open(&config);
        self.completion = Some(Active {
            ticket,
            candidates,
            details,
            config,
            popup: Rc::new(RefCell::new(popup)),
            viewport: Cell::new(anchor.viewport),
            placement,
        });
        cx.notify();
        Ok(())
    }

    pub(super) fn dismiss_completion(
        &mut self,
        ticket: &Ticket,
        cx: &mut Context<Self>,
    ) -> Result<(), Error> {
        let Some(active) = &self.completion else {
            return Err(Error::StaleRequest);
        };
        if &active.ticket != ticket {
            return Err(Error::StaleRequest);
        }
        self.completion = None;
        cx.notify();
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
                active.placement,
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
                let moved = popup.trigger.replace(anchor.trigger) != anchor.trigger;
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
        strip_owner: Option<NodeId>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let active = self.completion.as_ref()?;
        if strip_owner.is_some_and(|node| node != active.ticket.node) {
            return None;
        }
        let Some(anchor) = self.completion_position(active, window, cx) else {
            if strip_owner.is_none() {
                self.completion = None;
            }
            return None;
        };
        if (anchor.align == Align::End) != strip_owner.is_some() {
            return None;
        }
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
            popup.trigger.set(anchor.trigger);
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
        let surface = popup::Surface {
            trigger: active.popup.borrow().trigger.clone(),
            placement: Placement {
                align: anchor.align,
                offset: 3.,
                ..Placement::default()
            },
            geometry: None,
            fit_within: Some(anchor.viewport),
            content: content.into_any_element(),
        }
        .into_any_element();
        let (surface, priority) = if let Some(node) = strip_owner {
            // Defer from the owner so its editor prepaints first, even inside an overlay.
            active.popup.borrow().popup_bounds.set(Bounds::default());
            let checked = CheckedPopup {
                surface,
                editor_prepaint: self.editors[&node].watch_completion_prepaint(cx)?,
                owner: cx.entity_id(),
            };
            (
                checked.into_any(),
                25.max(self.focus.borrow().layer(node) + 2),
            )
        } else {
            (surface, 25)
        };
        Some(deferred(surface).with_priority(priority).into_any_element())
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
        if matches!(active.placement, CompletionPlacement::CaretOrEditorStrip)
            && active.popup.borrow().popup_bounds.get().size == gpui::Size::default()
        {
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
