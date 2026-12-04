//! Bounded option popup shared by choice controls. The owning control supplies
//! activation; this module owns highlight, geometry, virtualized rows and semantics.
use super::choice;
use gpui::canvas;
use gpui::{
    App, Bounds, Div, EntityId, FocusHandle, Pixels, Size, Stateful, UniformListScrollHandle,
    Window, div, prelude::*, px, relative, rgba, size,
};
use gpuio_protocol::v1::*;
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
    sync::Arc,
};

const FIT_MARGINS: Pixels = px(16.);
const POPUP_BORDERS: Pixels = px(2.);
const HEADING_HEIGHT: Pixels = px(23.);
const OPTION_PADDING: Pixels = px(8.);
const DETAIL_GAP: Pixels = px(8.);
const DETAIL_FRACTION: f32 = 0.42;
const MINIMUM_LABEL_WIDTH: Pixels = px(32.);

#[derive(Clone, Copy, Default)]
pub(super) enum Layout {
    #[default]
    Choice,
    Completion {
        inset: Pixels,
        max_height: Pixels,
    },
}

impl Layout {
    pub(super) fn completion(appearance: &gpuio_protocol::editor_completion::Appearance) -> Self {
        Self::Completion {
            inset: px(appearance.inset as f32),
            max_height: px(appearance.max_height as f32),
        }
    }

    // Surface already reserves 8 logical pixels per edge. The styled
    // completion adds 4 more horizontally, while keeping the vertical room.
    fn horizontal_fit_inset(self) -> Pixels {
        match self {
            Self::Choice => px(0.),
            Self::Completion { .. } => px(4.),
        }
    }

    pub(super) fn fit_bounds(self, mut viewport: gpui::Bounds<Pixels>) -> gpui::Bounds<Pixels> {
        let inset = self.horizontal_fit_inset();
        viewport.origin.x += inset;
        viewport.size.width -= inset * 2.;
        viewport
    }

    fn panel_inset(self) -> Pixels {
        match self {
            Self::Choice => px(0.),
            Self::Completion { inset, .. } => inset,
        }
    }

    fn heading_height(self, described: bool) -> Pixels {
        match self {
            Self::Completion { .. } => {
                px(gpuio_protocol::editor_completion::Appearance::HEADING_HEIGHT)
            }
            Self::Choice if described => HEADING_HEIGHT,
            Self::Choice => px(0.),
        }
    }

    fn row_padding(self) -> Pixels {
        match self {
            Self::Choice => OPTION_PADDING,
            Self::Completion { .. } => px(6.),
        }
    }

    fn detail_gap(self) -> Pixels {
        match self {
            Self::Choice => DETAIL_GAP,
            Self::Completion { .. } => px(5.),
        }
    }

    fn detail_fraction(self) -> f32 {
        match self {
            Self::Choice => DETAIL_FRACTION,
            Self::Completion { .. } => 0.5,
        }
    }

    pub(super) fn minimum_popup_width(self, described: bool) -> Pixels {
        let option_content = if described {
            (MINIMUM_LABEL_WIDTH + self.detail_gap()) * (1. - self.detail_fraction()).recip()
        } else {
            MINIMUM_LABEL_WIDTH
        };
        POPUP_BORDERS + (self.panel_inset() + self.row_padding()) * 2. + option_content
    }

    pub(super) fn minimum_row_viewport(self, row_height: Pixels, described: bool) -> Size<Pixels> {
        size(
            FIT_MARGINS + self.horizontal_fit_inset() * 2. + self.minimum_popup_width(described),
            FIT_MARGINS
                + POPUP_BORDERS
                + self.panel_inset() * 2.
                + self.heading_height(described)
                + row_height,
        )
    }

    fn popup_height(self, viewport_height: Pixels) -> Pixels {
        let available = (viewport_height - FIT_MARGINS).max(px(1.));
        match self {
            Self::Choice => available,
            Self::Completion { max_height, .. } => available.min(max_height),
        }
    }

    fn list_height(
        self,
        viewport_height: Pixels,
        row: Pixels,
        count: usize,
        described: bool,
    ) -> Pixels {
        let available = (self.popup_height(viewport_height)
            - POPUP_BORDERS
            - self.panel_inset() * 2.
            - self.heading_height(described))
        .max(px(1.));
        match self {
            Self::Choice => (row * count as f32).min(available),
            Self::Completion { .. } => {
                // A hit row must be painted completely. The list scrolls to reveal more.
                let visible_rows = (f32::from(available) / f32::from(row)).floor() as usize;
                row * count.min(visible_rows) as f32
            }
        }
    }
}

#[cfg(feature = "native-tests")]
#[derive(Clone, Copy)]
pub(super) struct OptionProbe {
    pub(super) bounds: Bounds<Pixels>,
    #[cfg(all(test, feature = "native-image-tests"))]
    pub(super) paint_clip: Bounds<Pixels>,
    pub(super) color: gpui::Hsla,
}

#[derive(Default)]
pub(super) struct State {
    pub(super) open: bool,
    pub(super) navigation: choice::State,
    scroll: UniformListScrollHandle,
    active_index: Option<usize>,
    geometry: Option<(f64, i64, gpui::Size<Pixels>)>,
    #[cfg(feature = "native-tests")]
    pub(super) rendered_options: Rc<Cell<usize>>,
    pub(super) trigger: Rc<Cell<Bounds<Pixels>>>,
    pub(super) popup_bounds: Rc<Cell<Bounds<Pixels>>>,
    #[cfg(feature = "native-tests")]
    pub(super) option_probes: Rc<RefCell<std::collections::BTreeMap<String, OptionProbe>>>,
}
impl State {
    #[cfg(feature = "native-tests")]
    pub(super) fn scroll_offset(&self) -> gpui::Point<Pixels> {
        self.scroll.0.borrow().base_handle.offset()
    }
    pub(super) fn open(&mut self, config: &ChoiceConfig) {
        self.open = !config.disabled;
        self.navigation.reconcile(config, false);
        self.reveal(config);
    }
    pub(super) fn reveal(&mut self, config: &ChoiceConfig) {
        self.active_index = config
            .items
            .iter()
            .position(|item| Some(&item.id) == self.navigation.active.as_ref());
        if let Some(index) = self.active_index {
            self.scroll
                .scroll_to_item(index, gpui::ScrollStrategy::Nearest);
        }
    }
    pub(super) fn reconcile(
        &mut self,
        config: &ChoiceConfig,
        appearance: &ChoiceAppearance,
        focused: bool,
        viewport: gpui::Size<Pixels>,
    ) {
        if config.disabled || !focused {
            self.open = false;
        }
        let open = self.open;
        self.navigation.reconcile(config, open);
        let index = config
            .items
            .iter()
            .position(|item| Some(&item.id) == self.navigation.active.as_ref());
        let geometry = (appearance.row_height, appearance.max_visible_rows, viewport);
        if open && (index != self.active_index || self.geometry != Some(geometry)) {
            self.reveal(config);
        }
        self.geometry = Some(geometry);
    }
}

pub(super) type Decoration = Rc<dyn Fn(usize, &mut Window, &mut App) -> Option<gpui::AnyElement>>;

pub(super) type Choose = Rc<dyn Fn(&str, &mut Window, &mut App)>;

pub(super) struct CompletionChrome {
    pub layout: Layout,
    pub heading_style: gpui::StyleRefinement,
    pub detail_style: gpui::StyleRefinement,
    pub icon: Option<gpui::AnyElement>,
}

pub(super) struct Render<'a> {
    pub config: &'a Arc<ChoiceConfig>,
    pub appearance: Arc<ChoiceAppearance>,
    pub state: Rc<RefCell<State>>,
    pub choose: Choose,
    pub owner: EntityId,
    pub active_descendant_owner: Option<FocusHandle>,
    pub fill_rows: bool,
    pub pointer: bool,
    pub menu: bool,
    pub decoration: Option<Decoration>,
    pub details: Option<Arc<[Option<String>]>>,
    pub selected_style: Option<gpui::StyleRefinement>,
    pub completion: Option<CompletionChrome>,
}

pub(super) fn element(render: Render<'_>, window: &Window) -> Stateful<Div> {
    element_within(
        render,
        window,
        crate::window_frame::content_bounds(window).size,
    )
}

pub(super) fn element_within(
    render: Render<'_>,
    window: &Window,
    viewport: gpui::Size<gpui::Pixels>,
) -> Stateful<Div> {
    let Render {
        config,
        appearance,
        state,
        choose,
        owner,
        active_descendant_owner,
        fill_rows,
        pointer,
        menu,
        decoration,
        details,
        selected_style,
        completion,
    } = render;
    let dark = matches!(
        window.appearance(),
        gpui::WindowAppearance::Dark | gpui::WindowAppearance::VibrantDark
    );
    let background = rgba(if dark { 0x242424ff } else { 0xffffffff });
    let foreground = rgba(if dark { 0xf0f0f0ff } else { 0x202020ff });
    let active_color = rgba(if dark { 0x385477ff } else { 0xdbeaffff });
    let detail_color = rgba(if dark { 0xc1cad7ff } else { 0x475569ff });
    #[cfg(feature = "native-tests")]
    state.borrow().option_probes.borrow_mut().clear();
    let options = config.clone();
    let option_state = state.clone();
    let scroll = state.borrow().scroll.clone();
    let count = config.items.len();
    let described = details.is_some();
    let layout = completion
        .as_ref()
        .map_or(Layout::Choice, |chrome| chrome.layout);
    let heading_height = layout.heading_height(described);
    let detail_style = completion
        .as_ref()
        .map(|chrome| chrome.detail_style.clone());
    #[cfg(feature = "native-tests")]
    let rendered = state.borrow().rendered_options.clone();
    let option_appearance = appearance.clone();
    let list_height = layout.list_height(
        viewport.height,
        px(appearance.row_height as f32),
        count.clamp(1, appearance.max_visible_rows as usize),
        described,
    );
    let list = gpui::uniform_list("options", count, move |range, window, cx| {
        #[cfg(feature = "native-tests")]
        rendered.set(range.len());
        let active = option_state.borrow().navigation.active.clone();
        range
            .map(|index| {
                let item = &options.items[index];
                let selected = options.selected.as_ref() == Some(&item.id);
                let mut row = div()
                    .id(gpui::SharedString::from(item.id.clone()))
                    .h(px(option_appearance.row_height as f32))
                    .px(layout.row_padding())
                    .flex()
                    .items_center()
                    .overflow_hidden()
                    .role(if menu {
                        gpui::Role::MenuItemRadio
                    } else {
                        gpui::Role::ListBoxOption
                    })
                    .aria_label(item.label.clone());
                if let Layout::Completion { .. } = layout {
                    row = row.text_size(px(11.)).line_height(relative(1.2));
                }
                if fill_rows {
                    row = row.w_full();
                }
                row = if menu {
                    row.aria_toggled(if selected {
                        gpui::accesskit::Toggled::True
                    } else {
                        gpui::accesskit::Toggled::False
                    })
                    .gap(px(8.))
                    .child(
                        div()
                            .w(px(12.))
                            .flex_shrink_0()
                            .child(if selected { "✓" } else { "" }),
                    )
                } else {
                    row.aria_selected(selected)
                };
                if pointer && !item.disabled {
                    row = row.cursor_pointer();
                }
                gpui::Refineable::refine(
                    row.style(),
                    &crate::appearance::refinement(&option_appearance.option_style, 0),
                );
                if selected && let Some(style) = &selected_style {
                    gpui::Refineable::refine(row.style(), style);
                }
                if selected {
                    gpui::Refineable::refine(
                        row.style(),
                        &crate::appearance::refinement(&option_appearance.option_style, 7),
                    );
                }
                if active.as_ref() == Some(&item.id) && !item.disabled {
                    row = row.bg(active_color);
                    row = match &active_descendant_owner {
                        Some(owner) => row.aria_active_descendant_for(owner),
                        None => row.aria_active_descendant(),
                    };
                    gpui::Refineable::refine(
                        row.style(),
                        &crate::appearance::refinement(&option_appearance.option_style, 1),
                    );
                }
                if let Some(element) = decoration
                    .as_ref()
                    .and_then(|render| render(index, window, cx))
                {
                    row = row.child(element);
                }
                let label = gpui::SharedString::from(item.label.clone());
                let bounded_label = |label| {
                    div()
                        .flex_1()
                        .min_w_0()
                        .overflow_hidden()
                        .whitespace_nowrap()
                        .text_ellipsis()
                        .child(label)
                };
                let detail = details.as_ref().and_then(|rows| rows.get(index)?.as_ref());
                row = if let Some(detail) = detail {
                    let mut support = div()
                        .max_w(relative(layout.detail_fraction()))
                        .min_w_0()
                        .overflow_hidden()
                        .whitespace_nowrap()
                        .text_ellipsis()
                        .text_right()
                        .text_size(px(11.))
                        .text_color(detail_color)
                        .child(gpui::SharedString::from(detail.clone()));
                    if let Some(style) = &detail_style {
                        gpui::Refineable::refine(support.style(), style);
                    }
                    row.aria_description(detail.clone())
                        .gap(layout.detail_gap())
                        .child(bounded_label(label))
                        .child(support)
                } else if matches!(layout, Layout::Completion { .. }) {
                    row.child(bounded_label(label))
                } else {
                    row.child(label)
                };
                if item.disabled {
                    row = row.opacity(0.5);
                    gpui::Refineable::refine(
                        row.style(),
                        &crate::appearance::refinement(&option_appearance.option_style, 6),
                    );
                } else {
                    if pointer {
                        let hovered =
                            crate::appearance::refinement(&option_appearance.option_style, 2);
                        let pressed =
                            crate::appearance::refinement(&option_appearance.option_style, 3);
                        row = row.hover(move |_| hovered).active(move |_| pressed);
                    }
                    let state = option_state.clone();
                    let id = item.id.clone();
                    let choose = choose.clone();
                    let action_state = state.clone();
                    let action_id = id.clone();
                    let action_choose = choose.clone();
                    row =
                        row.on_a11y_action(gpui::AccessibleAction::Click, move |_, window, cx| {
                            action_choose(&action_id, window, cx);
                            action_state.borrow_mut().open = false;
                            cx.notify(owner);
                        });
                    if pointer {
                        row = row
                            .on_mouse_down(gpui::MouseButton::Left, |_, window, cx| {
                                window.prevent_default();
                                cx.stop_propagation();
                            })
                            .on_click(move |_, window, cx| {
                                choose(&id, window, cx);
                                state.borrow_mut().open = false;
                                cx.notify(owner);
                                cx.stop_propagation();
                            });
                    }
                }
                if !pointer || item.disabled {
                    row.style().mouse_cursor = None;
                }
                #[cfg(feature = "native-tests")]
                {
                    let probes = option_state.borrow().option_probes.clone();
                    let id = item.id.clone();
                    row = row.child(
                        canvas(
                            |_, _, _| (),
                            move |bounds, (), window, _| {
                                probes.borrow_mut().insert(
                                    id,
                                    OptionProbe {
                                        bounds,
                                        #[cfg(all(test, feature = "native-image-tests"))]
                                        paint_clip: window.content_mask().bounds,
                                        color: window.text_style().color,
                                    },
                                );
                            },
                        )
                        .absolute()
                        .top_0()
                        .left_0()
                        .size_full(),
                    );
                }
                crate::semantics::State {
                    identity: None,
                    busy: false,
                    hidden: false,
                    metadata: None,
                    live: None,
                    element: row,
                    disabled: item.disabled,
                    read_only: false,
                    modal: false,
                }
            })
            .collect::<Vec<_>>()
    })
    .track_scroll(&scroll)
    .w_full()
    .h(list_height);
    let outside_state = state.clone();
    let trigger = state.borrow().trigger.clone();
    let width = (viewport.width - FIT_MARGINS)
        .max(px(1.))
        .min(px(appearance.popup_width as f32));
    let height = layout.popup_height(viewport.height);
    let mut popup = div()
        .id("choice-popup")
        .role(if menu {
            gpui::Role::Menu
        } else {
            gpui::Role::ListBox
        })
        .aria_label(config.label.clone())
        .occlude()
        .bg(background)
        .text_color(foreground)
        .border_1()
        .border_color(active_color)
        .w(width)
        .max_h(height)
        .p(layout.panel_inset())
        .overflow_hidden()
        .on_mouse_down_out(move |event, _, cx| {
            if !trigger.get().contains(&event.position) {
                outside_state.borrow_mut().open = false;
                cx.notify(owner);
            }
        })
        .when(heading_height > px(0.), |popup| {
            let mut heading = div()
                .h(heading_height)
                .px(if completion.is_some() { px(4.) } else { px(8.) })
                .flex()
                .items_center()
                .text_size(px(11.))
                .font_weight(gpui::FontWeight::SEMIBOLD);
            let label = gpui::SharedString::from(config.label.clone());
            match completion {
                None => popup.child(heading.child(label)),
                Some(chrome) => {
                    gpui::Refineable::refine(heading.style(), &chrome.heading_style);
                    popup.child(
                        heading
                            .pt(px(5.))
                            .pb(px(8.))
                            .line_height(relative(1.2))
                            .gap(px(7.))
                            .children(chrome.icon)
                            .child(
                                div()
                                    .min_w_0()
                                    .overflow_hidden()
                                    .whitespace_nowrap()
                                    .text_ellipsis()
                                    .child(label),
                            ),
                    )
                }
            }
        })
        .child(if count == 0 {
            let mut empty = div()
                .id("choice-empty")
                .h(list_height)
                .px(px(8.))
                .flex()
                .items_center()
                .role(gpui::Role::Label)
                .aria_label(appearance.empty_label.clone())
                .child(gpui::SharedString::from(appearance.empty_label.clone()));
            gpui::Refineable::refine(
                empty.style(),
                &crate::appearance::refinement(&appearance.empty_style, 0),
            );
            empty.into_any_element()
        } else {
            list.into_any_element()
        });
    gpui::Refineable::refine(
        popup.style(),
        &crate::appearance::refinement(&appearance.popup_style, 0),
    );
    if pointer {
        let hovered = crate::appearance::refinement(&appearance.popup_style, 2);
        popup = popup.hover(move |_| hovered);
    } else {
        popup.style().mouse_cursor = None;
    }
    {
        let bounds = state.borrow().popup_bounds.clone();
        popup.child(
            canvas(move |value, _, _| bounds.set(value), |_, _, _, _| {})
                .absolute()
                .top_0()
                .left_0()
                .size_full(),
        )
    }
}
