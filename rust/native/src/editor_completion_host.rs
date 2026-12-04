//! Window-local completion interaction. The retained editor owns source edits.
use super::{
    View, choice_popup,
    editor::{CompletionAnchor, CompletionPlacement},
    editor_assistance::Ticket,
    popup,
};
use gpui::{
    AnyElement, App, Bounds, Context, Element, EntityId, GlobalElementId, InspectorElementId,
    IntoElement, Keystroke, LayoutId, Pixels, Window, canvas, deferred, div, prelude::*, px,
};
use gpuio_protocol::{
    NodeId,
    editor_completion::{Appearance, DescribedCandidate},
    editor_document::Error,
    v1::{Align, ChoiceAppearance, ChoiceConfig, ChoiceItem, Placement},
};
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
    sync::Arc,
};

const ROW_HEIGHT: Pixels = px(26.);
const ICON_SIDE: f32 = 14.;

struct Chrome {
    layout: choice_popup::Layout,
    heading_style: gpui::StyleRefinement,
    detail_style: gpui::StyleRefinement,
    icon: Option<crate::image_host::Handle>,
}

fn heading_icon(icon: crate::image_host::Handle) -> AnyElement {
    div()
        .size(px(ICON_SIDE))
        .flex_shrink_0()
        .child(
            canvas(
                |_, _, _| (),
                move |bounds, (), window, cx| {
                    if let Ok(Some(pixels)) = crate::image_host::image_mask(&icon, window, cx) {
                        let _ = window.paint_image_mask(
                            bounds,
                            pixels,
                            0,
                            gpui::TransformationMatrix::unit(),
                            window.text_style().color,
                        );
                    }
                },
            )
            .size_full(),
        )
        .into_any_element()
}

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
    appearance: Arc<ChoiceAppearance>,
    chrome: Option<Chrome>,
}

impl Active {
    fn layout(&self) -> choice_popup::Layout {
        self.chrome
            .as_ref()
            .map_or(choice_popup::Layout::Choice, |chrome| chrome.layout)
    }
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
        appearance: Option<Appearance>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), Error> {
        let editor = self.editors.get(&ticket.node).ok_or(Error::StaleView)?;
        let described = candidates
            .iter()
            .any(|candidate| candidate.detail.is_some());
        let (choice, label, chrome) = match appearance {
            None => (
                ChoiceAppearance {
                    popup_width: if described { 330. } else { 272. },
                    row_height: ROW_HEIGHT.into(),
                    max_visible_rows: 6,
                    ..Default::default()
                },
                "Completions".to_string(),
                None,
            ),
            Some(appearance) => {
                crate::appearance::validate(&appearance.choice)
                    .map_err(|_| Error::NativeFailure)?;
                if !appearance.valid() {
                    return Err(Error::NativeFailure);
                }
                let layout = choice_popup::Layout::completion(&appearance);
                if px(appearance.choice.popup_width as f32) < layout.minimum_popup_width(described)
                {
                    return Err(Error::ViewHidden);
                }
                let chrome = Chrome {
                    layout,
                    heading_style: crate::appearance::refinement(&appearance.heading_style, 0),
                    detail_style: crate::appearance::refinement(&appearance.detail_style, 0),
                    icon: None,
                };
                (
                    appearance.choice,
                    appearance.label,
                    Some((chrome, appearance.heading_icon)),
                )
            }
        };
        let layout = chrome
            .as_ref()
            .map_or(choice_popup::Layout::Choice, |(chrome, _)| chrome.layout);
        let anchor = editor.completion_anchor(
            &ticket,
            Some(&candidates),
            layout.minimum_row_viewport(px(choice.row_height as f32), described),
            placement,
            window,
            cx,
        )?;
        let chrome = chrome.map(|(mut chrome, icon)| {
            chrome.icon = icon.and_then(|id| {
                let lease = self.session.borrow().acquire_image(id).ok()?;
                if lease.source().format() != gpuio_protocol::asset::Format::Svg {
                    return None;
                }
                let scale = window.scale_factor();
                let density = crate::asset_svg::Density::new(scale).ok()?;
                let side = (ICON_SIDE * scale).ceil() as u32;
                let pixels = crate::asset_svg::RasterSize::new(side, side).ok()?;
                let request = crate::asset_svg::Request {
                    size: crate::asset_svg::Size::Exact(pixels),
                    density,
                    ..Default::default()
                };
                crate::image_host::request_svg(lease, request, window, cx).ok()
            });
            chrome
        });
        let config = Arc::new(ChoiceConfig {
            label,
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
            appearance: Arc::new(choice),
            chrome,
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
                active.layout().minimum_row_viewport(
                    px(active.appearance.row_height as f32),
                    active.details.is_some(),
                ),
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
        let viewport = active.layout().fit_bounds(anchor.viewport);
        {
            let mut popup = active.popup.borrow_mut();
            popup.trigger.set(anchor.trigger);
            popup.reconcile(&active.config, &active.appearance, true, viewport.size);
        }
        active.viewport.set(anchor.viewport);
        let content = choice_popup::element_within(
            choice_popup::Render {
                config: &active.config,
                appearance: active.appearance.clone(),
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
                completion: active
                    .chrome
                    .as_ref()
                    .map(|chrome| choice_popup::CompletionChrome {
                        layout: chrome.layout,
                        heading_style: chrome.heading_style.clone(),
                        detail_style: chrome.detail_style.clone(),
                        icon: chrome.icon.clone().map(heading_icon),
                    }),
            },
            window,
            viewport.size,
        );
        let surface = popup::Surface {
            trigger: active.popup.borrow().trigger.clone(),
            placement: Placement {
                align: anchor.align,
                offset: 3.,
                ..Placement::default()
            },
            geometry: None,
            fit_within: Some(viewport),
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
