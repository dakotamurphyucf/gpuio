//! Native-owned editing sessions. The retained tree stores configuration and
//! initial text; commands are the only bridge operation that replaces live text.
use super::SharedSession;
use crate::editor_document_store::{compact_highlights, highlight_error};
use crate::transport::Transport;
use gpui::{
    App, AppContext, Context, Entity, EntityInputHandler, FocusHandle, Focusable,
    InteractiveElement, IntoElement, StatefulInteractiveElement, Subscription, Window,
};
use gpui_base::input::{
    BridgeSubmission, EditorState, InputBaseState, InputEvent, InputModeKind, InputState,
    SourceHighlightLayer, TextareaState,
};
use gpuio_protocol::{
    NodeId, WindowId, editor_assistance as assistance, editor_document as document, v1::*,
};
use std::{cell::RefCell, rc::Rc, sync::Arc};

#[cfg(all(test, feature = "native-image-tests"))]
#[path = "editor_escape_test.rs"]
mod escape_tests;

#[cfg(all(test, feature = "native-image-tests"))]
#[path = "editor_range_test.rs"]
mod range_tests;
#[cfg(all(test, feature = "native-image-tests"))]
#[path = "editor_viewport_test.rs"]
mod viewport_tests;

#[cfg(all(test, feature = "native-image-tests"))]
#[path = "editor_search_test.rs"]
mod search_tests;

#[cfg(all(test, feature = "native-image-tests"))]
#[path = "editor_search_command_test.rs"]
mod search_command_tests;

#[cfg(all(test, feature = "native-image-tests"))]
#[path = "editor_replacement_test.rs"]
mod replacement_tests;

#[path = "editor_search.rs"]
mod search;

#[path = "editor_viewport.rs"]
mod viewport;

#[path = "editor_document_edit.rs"]
mod document_edit;

#[path = "editor_layout.rs"]
mod layout;

#[path = "editor_diagnostic_host.rs"]
mod diagnostics;

#[path = "editor_anchor_host.rs"]
mod anchor;
#[path = "editor_completion_editor.rs"]
mod completion;
pub(super) use completion::{CompletionAnchor, CompletionPlacement};
#[path = "editor_information_editor.rs"]
pub(super) mod information;

#[cfg(all(test, feature = "native-image-tests"))]
#[path = "editor_layout_test.rs"]
mod layout_tests;

#[cfg(all(test, feature = "native-image-tests"))]
#[path = "editor_anchor_test.rs"]
mod anchor_tests;

#[cfg(all(test, feature = "native-image-tests"))]
#[path = "editor_format_test.rs"]
mod format_tests;

#[cfg(all(test, feature = "native-image-tests"))]
#[path = "editor_format_view_test.rs"]
mod format_view_tests;

struct Route {
    window: WindowId,
    node: NodeId,
    session: SharedSession,
    gate: super::focus::Shared,
    transport: Arc<Transport>,
    document: Option<Arc<gpuio_protocol::editor_document::Handle>>,
    last: RefCell<Option<EditorSnapshot>>,
    anchor_waiting: RefCell<Option<anchor::Pending>>,
    last_search: RefCell<Option<gpuio_protocol::editor_search::Snapshot>>,
}
impl Route {
    fn publish_search<M: InputModeKind>(&self, state: &InputBaseState<M>) {
        if self.document.is_some() {
            return;
        }
        use gpuio_protocol::editor_search::Mode;
        let event = {
            let session = self.session.borrow();
            let Some(tree) = session.tree(self.window) else {
                return;
            };
            let Some(node) = tree.get(self.node) else {
                return;
            };
            let Some(handler) = node.handler else {
                return;
            };
            if !matches!(node.kind, Kind::Textarea | Kind::SourceEditor) {
                return;
            }
            let mut last = self.last_search.borrow_mut();
            if !node.editor_searchable && last.is_none() {
                return;
            }
            let search = state.search_session();
            let can_replace = node.editor_searchable
                && search.open
                && state.is_replaceable()
                && state.bridge_composition().is_none();
            let closed = !node.editor_searchable || !search.open;
            // Blink/layout notifications must not clone a query or enqueue metadata.
            if last.as_ref().is_some_and(|old| {
                old.stamp.editor_revision == state.bridge_revision()
                    && old.stamp.search_revision == search.revision()
                    && old.activation_revision == state.search_activation_revision() as i64
                    && old.can_replace == can_replace
                    && (old.mode == Mode::Closed) == closed
            }) {
                return;
            }
            let mut value = search::capture(state);
            if !node.editor_searchable {
                value.mode = Mode::Closed;
                value.can_replace = false;
            }
            *last = Some(value.clone());
            Event::EditorSearchObserved(self.window, self.node, handler, tree.revision(), value)
        };
        if !self.transport.input(event) && self.session.borrow_mut().overload(self.window) {
            self.transport.fault(self.window);
        }
    }

    fn picker_owner<'a>(&self, tree: &'a crate::tree::Tree) -> Option<&'a crate::tree::Node> {
        let child = tree.get(self.node)?;
        let wrapper = tree.get(child.parent?)?;
        let owner = tree.get(wrapper.parent?)?;
        let presentation = owner.choice_picker.as_ref()?;
        owner
            .children
            .iter()
            .zip(&presentation.slots)
            .any(|(id, slot)| {
                *id == wrapper.id && matches!(slot, gpuio_protocol::choice_picker::Slot::Query)
            })
            .then_some(owner)
    }
    fn attachment(&self) -> document::Attachment {
        document::Attachment {
            window: self.window,
            node: self.node,
        }
    }

    fn assistance_context<M: InputModeKind>(
        &self,
        state: &InputBaseState<M>,
        window: &Window,
        cx: &App,
    ) -> assistance::Context {
        let (anchor, head) = state.bridge_selection();
        assistance::Context {
            revision: state.bridge_revision(),
            selection: EditorSelection {
                anchor: anchor as i64,
                head: head as i64,
            },
            composition: state.bridge_composition().map(|range| EditorSelection {
                anchor: range.start as i64,
                head: range.end as i64,
            }),
            focused: window.is_window_active() && state.focus_handle(cx).is_focused(window),
            available: self.gate.borrow().eligible(self.node),
        }
    }

    fn publish_assistance<M: InputModeKind>(
        &self,
        state: &InputBaseState<M>,
        window: &Window,
        cx: &App,
    ) {
        let Some(handle) = &self.document else {
            return;
        };
        let attachment = self.attachment();
        let enabled = self
            .session
            .borrow_mut()
            .editor_documents
            .assistance(handle, attachment)
            .is_ok_and(|state| state.enabled());
        if !enabled {
            return;
        }
        let context = self.assistance_context(state, window, cx);
        let progress = self
            .session
            .borrow_mut()
            .editor_documents
            .assistance(handle, attachment)
            .ok()
            .and_then(|state| state.observe(context));
        self.transport.editor_document_change(progress);
    }

    fn record_revision(&self, revision: i64) {
        if let Some(document) = &self.document {
            let progress = self.session.borrow_mut().editor_documents.observe(
                document,
                gpuio_protocol::editor_document::Attachment {
                    window: self.window,
                    node: self.node,
                },
                revision,
            );
            self.transport.editor_document_change(progress);
        }
    }

    fn publish_changed<M: InputModeKind>(
        &self,
        state: &InputBaseState<M>,
        window: &Window,
        cx: &App,
    ) {
        if self.document.is_some() {
            self.record_revision(state.bridge_revision());
            self.publish_assistance(state, window, cx);
            self.publish_anchor(state, window, cx, anchor::Paint::Pending);
            return;
        }
        self.publish(snapshot(state, window, cx), EditorEventKind::Changed);
    }

    fn publish(&self, snapshot: EditorSnapshot, kind: EditorEventKind) {
        if self.document.is_some() {
            self.record_revision(snapshot.revision);
            return;
        }
        let event = {
            let session = self.session.borrow();
            let Some(tree) = session.tree(self.window) else {
                return;
            };
            let Some(node) = tree.get(self.node) else {
                return;
            };
            let Some(handler) = node.handler else {
                return;
            };
            if kind == EditorEventKind::Changed {
                if self.last.borrow().as_ref() == Some(&snapshot) {
                    return;
                }
                *self.last.borrow_mut() = Some(snapshot.clone());
            }
            if let Some(owner) = self.picker_owner(tree) {
                if kind != EditorEventKind::Changed {
                    return;
                }
                let event = gpuio_protocol::choice_picker::Event::QueryChanged(
                    gpuio_protocol::choice_picker::Query {
                        node: self.node,
                        snapshot,
                    },
                );
                let Some(event) = session.choice_picker_event(
                    self.window,
                    owner.id,
                    owner.handler.expect("admitted picker observer"),
                    tree.revision(),
                    event,
                ) else {
                    return;
                };
                event
            } else {
                Event::EditorEvent(
                    self.window,
                    self.node,
                    handler,
                    tree.revision(),
                    kind,
                    snapshot,
                )
            }
        };
        if !self.transport.input(event) && self.session.borrow_mut().overload(self.window) {
            self.transport.fault(self.window);
        }
    }
}

pub(super) fn snapshot<M: InputModeKind>(
    state: &InputBaseState<M>,
    window: &Window,
    cx: &App,
) -> EditorSnapshot {
    let (anchor, head) = state.bridge_selection();
    EditorSnapshot {
        revision: state.bridge_revision(),
        text: state.value().to_string(),
        selection: EditorSelection {
            anchor: anchor as i64,
            head: head as i64,
        },
        composition: state.bridge_composition().map(|range| EditorSelection {
            anchor: range.start as i64,
            head: range.end as i64,
        }),
        focused: state.focus_handle(cx).is_focused(window),
    }
}

fn subscribe<T: 'static, M: InputModeKind>(
    state: &Entity<InputBaseState<M>>,
    route: Rc<Route>,
    window: &mut Window,
    cx: &mut Context<T>,
) -> Vec<Subscription> {
    let changed = route.clone();
    let mut subscriptions = Vec::new();
    if route.document.is_some() {
        let activation = route.clone();
        let activated = state.clone();
        subscriptions.push(cx.observe_window_activation(window, move |_, window, cx| {
            activation.publish_assistance(activated.read(cx), window, cx);
            activation.publish_anchor(activated.read(cx), window, cx, anchor::Paint::Pending);
        }));
        let focus = route.clone();
        subscriptions.push(cx.subscribe_in(
            state,
            window,
            move |_, state, event: &InputEvent, window, cx| {
                if matches!(event, InputEvent::Focus | InputEvent::Blur) {
                    focus.publish_assistance(state.read(cx), window, cx);
                    focus.publish_anchor(state.read(cx), window, cx, anchor::Paint::Pending);
                }
            },
        ));
    }
    subscriptions.extend([
        cx.observe_in(state, window, move |_, state, window, cx| {
            changed.publish_changed(state.read(cx), window, cx);
            changed.publish_search(state.read(cx));
            cx.notify();
        }),
        cx.subscribe_in(
            state,
            window,
            move |_, _, event: &BridgeSubmission, _, _| {
                if route.document.is_some() {
                    return;
                }
                route.publish(
                    EditorSnapshot {
                        revision: event.revision,
                        text: event.text.to_string(),
                        selection: EditorSelection {
                            anchor: event.selection.0 as i64,
                            head: event.selection.1 as i64,
                        },
                        composition: None,
                        focused: event.focused,
                    },
                    EditorEventKind::Submitted,
                );
            },
        ),
    ]);
    subscriptions
}

fn configure<M: InputModeKind>(
    state: &mut InputBaseState<M>,
    config: &EditorConfig,
    privacy: EditorPrivacy,
    combobox: Option<Rc<RefCell<super::combobox::State>>>,
    route: Rc<Route>,
    window: &mut Window,
    cx: &mut Context<InputBaseState<M>>,
) {
    if config.disabled && state.focus_handle(cx).is_focused(window) {
        window.blur(cx);
    }
    state.set_placeholder(config.placeholder.clone(), window, cx);
    state.set_readonly(config.read_only, cx);
    state.set_disabled(config.disabled, cx);
    state.set_submit_on_enter(config.submit_on_enter, cx);
    let hint = route
        .session
        .borrow()
        .tree(route.window)
        .and_then(|tree| tree.get(route.node))
        .and_then(|node| node.editor_content_hint);
    let format = route
        .session
        .borrow()
        .tree(route.window)
        .and_then(|tree| tree.get(route.node))
        .and_then(|node| node.editor_format.clone());
    let validation = route
        .session
        .borrow()
        .tree(route.window)
        .and_then(|tree| tree.get(route.node))
        .and_then(|node| node.editor_validation.clone());
    state.set_bridge_input_format(crate::input_format::editing_policy(format, validation));
    let config = config.clone();
    state.set_bridge_decorator(Rc::new(move |element, state, _, cx| {
        let mut element = element
            .role(if privacy != EditorPrivacy::Plain {
                gpui::Role::PasswordInput
            } else if combobox.is_some() {
                gpui::Role::EditableComboBox
            } else if state.is_single_line() {
                use gpuio_protocol::input_content_hint::Hint;
                match hint {
                    Some(Hint::TelephoneNumber) => gpui::Role::PhoneNumberInput,
                    Some(Hint::EmailAddress) => gpui::Role::EmailInput,
                    Some(Hint::Url) => gpui::Role::UrlInput,
                    Some(Hint::DateTime) => gpui::Role::DateTimeInput,
                    Some(Hint::Birthdate) => gpui::Role::DateInput,
                    _ => gpui::Role::TextInput,
                }
            } else {
                gpui::Role::MultilineTextInput
            })
            .aria_label(config.label.clone())
            .aria_placeholder(config.placeholder.clone());
        if let Some(description) = route
            .session
            .borrow()
            .tree(route.window)
            .and_then(|tree| tree.tooltip_description(route.node))
        {
            element = element.aria_description(description.to_owned());
        }
        let escape_route = route.clone();
        let composing_editor = cx.entity();
        element = element.capture_action(move |_: &gpui_base::input::Escape, window, cx| {
            if composing_editor.read(cx).bridge_composition().is_some() {
                composing_editor.update(cx, |state, cx| {
                    state.unmark_text(window, cx);
                    cx.notify();
                });
                cx.stop_propagation();
                return;
            }
            let allowed = escape_route
                .session
                .borrow()
                .tree(escape_route.window)
                .and_then(|tree| tree.get(escape_route.node))
                .is_some_and(|node| {
                    node.editor_clear_on_escape
                        && node
                            .editor
                            .as_ref()
                            .is_some_and(|config| !config.disabled && !config.read_only)
                });
            if !allowed || !escape_route.gate.borrow().allows(escape_route.node) {
                return;
            }
            let consumed = composing_editor.update(cx, |state, cx| {
                if !state.is_editable()
                    || state.text().len() == 0
                    || !state.focus_handle(cx).is_focused(window)
                {
                    return false;
                }
                // An enabled clear attempt belongs to this field even when the
                // current filter rejects empty text. Do not dismiss its parent.
                let command = EditorCommand::Replace(
                    String::new(),
                    EditorSelectionPolicy::Start,
                    EditorUndoPolicy::Record,
                    Some(state.bridge_revision()),
                );
                let _ = apply(state, &command, state.is_single_line(), window, cx);
                true
            });
            if consumed {
                cx.stop_propagation();
            }
        });
        if let Some(combo) = &combobox {
            element = element.aria_expanded(combo.borrow().popup.borrow().open);
        }
        // Revealing glyphs does not publish password values or text runs.
        if privacy == EditorPrivacy::Plain {
            let selection_route = route.clone();
            element = crate::editor_accessibility::attach(element, state, cx, move |_| {
                selection_route.gate.borrow().allows(selection_route.node)
                    && selection_route
                        .session
                        .borrow()
                        .tree(selection_route.window)
                        .and_then(|tree| tree.get(selection_route.node))
                        .filter(|node| node.editor_privacy == EditorPrivacy::Plain)
                        .and_then(|node| node.editor.as_ref())
                        .is_some_and(|config| !config.disabled)
            });
        }
        if !config.disabled {
            let focus = state.focus_handle(cx);
            let gate = route.gate.clone();
            let node = route.node;
            element =
                element.on_a11y_action(gpui::AccessibleAction::Focus, move |_, window, cx| {
                    if gate.borrow().allows(node) {
                        window.focus(&focus, cx);
                    }
                });
            if !config.read_only {
                let entity = cx.weak_entity();
                let gate = route.gate.clone();
                let node = route.node;
                element = element.on_a11y_action(
                    gpui::AccessibleAction::SetValue,
                    move |data, window, cx| {
                        if !gate.borrow().allows(node) {
                            return;
                        }
                        if let Some(gpui::accesskit::ActionData::Value(value)) = data {
                            let _ = entity.update(cx, |state, cx| {
                                let command = EditorCommand::Replace(
                                    value.clone().into(),
                                    EditorSelectionPolicy::End,
                                    EditorUndoPolicy::Record,
                                    None,
                                );
                                let _ = apply(state, &command, state.is_single_line(), window, cx);
                            });
                        }
                    },
                );
            }
        }
        crate::semantics::State {
            identity: None,
            busy: route
                .session
                .borrow()
                .tree(route.window)
                .and_then(|tree| tree.get(route.node))
                .and_then(|node| node.editor_frame.as_ref())
                .is_some_and(|frame| frame.loading),
            hidden: false,
            metadata: route
                .session
                .borrow()
                .tree(route.window)
                .and_then(|tree| tree.get(route.node))
                .and_then(|node| node.accessibility.clone()),
            live: None,
            element,
            disabled: config.disabled,
            read_only: config.read_only,
            modal: false,
        }
        .into_any_element()
    }));
}

fn valid_selection(selection: &EditorSelection, text: &str) -> Option<(usize, usize)> {
    usize::try_from(selection.anchor)
        .ok()
        .filter(|offset| text.is_char_boundary(*offset))
        .zip(
            usize::try_from(selection.head)
                .ok()
                .filter(|offset| text.is_char_boundary(*offset)),
        )
}

fn replace<M: InputModeKind>(
    state: &mut InputBaseState<M>,
    replacement: (&str, &EditorSelectionPolicy, EditorUndoPolicy),
    single_line: bool,
    window: &mut Window,
    cx: &mut Context<InputBaseState<M>>,
) -> Result<(), EditorError> {
    let (text, selection, undo) = replacement;
    if text.len() > MAX_TEXT_BYTES || state.bridge_revision() == i64::MAX {
        return Err(EditorError::LimitExceeded);
    }
    if text.contains('\0') || (single_line && text.contains(['\n', '\r'])) {
        return Err(EditorError::InvalidText);
    }
    if !state.bridge_accepts_exact_text(text) {
        return Err(EditorError::InvalidText);
    }
    let (anchor, head) = match selection {
        EditorSelectionPolicy::Start => (0, 0),
        EditorSelectionPolicy::End => (text.len(), text.len()),
        EditorSelectionPolicy::Preserve => {
            let (anchor, head) = state.bridge_selection();
            let clip = |offset: usize| {
                let mut offset = offset.min(text.len());
                while !text.is_char_boundary(offset) {
                    offset -= 1;
                }
                offset
            };
            (clip(anchor), clip(head))
        }
        EditorSelectionPolicy::Select(selection) => {
            valid_selection(selection, text).ok_or(EditorError::InvalidSelection)?
        }
    };
    state.bridge_replace_all(
        text.to_owned().into(),
        (anchor, head),
        matches!(undo, EditorUndoPolicy::Record),
        window,
        cx,
    );
    Ok(())
}

fn validate_observed_selection<M: InputModeKind>(
    state: &InputBaseState<M>,
    expected: &EditorObservedSelection,
    window: &Window,
    cx: &App,
) -> Result<(), EditorError> {
    if expected.require_focus
        && (!window.is_window_active() || !state.focus_handle(cx).is_focused(window))
    {
        return Err(EditorError::FocusBlocked);
    }
    if expected.revision != state.bridge_revision() {
        return Err(EditorError::StaleRevision);
    }
    let (anchor, head) = state.bridge_selection();
    if (anchor as i64, head as i64) != (expected.selection.anchor, expected.selection.head) {
        return Err(EditorError::StaleSelection);
    }
    Ok(())
}

fn apply_selection<M: InputModeKind>(
    state: &mut InputBaseState<M>,
    selection: &EditorSelection,
    cx: &mut Context<InputBaseState<M>>,
) -> Result<(), EditorError> {
    let text = state.value();
    let (anchor, head) = valid_selection(selection, &text).ok_or(EditorError::InvalidSelection)?;
    assert!(state.bridge_select(anchor, head, cx));
    Ok(())
}

pub(super) fn apply<M: InputModeKind>(
    state: &mut InputBaseState<M>,
    command: &EditorCommand,
    single_line: bool,
    window: &mut Window,
    cx: &mut Context<InputBaseState<M>>,
) -> Result<EditorSnapshot, EditorError> {
    if state.bridge_composition().is_some()
        && !matches!(command, EditorCommand::Focus | EditorCommand::ReadSnapshot)
    {
        return Err(EditorError::Composing);
    }
    match command {
        EditorCommand::Replace(text, selection, undo, expected) => {
            if expected.is_some_and(|expected| expected != state.bridge_revision()) {
                return Err(EditorError::StaleRevision);
            }
            replace(state, (text, selection, *undo), single_line, window, cx)?;
        }
        EditorCommand::ReplaceAtSelection(text, selection, undo, expected) => {
            validate_observed_selection(state, expected, window, cx)?;
            replace(state, (text, selection, *undo), single_line, window, cx)?;
        }
        EditorCommand::SelectAtSelection(selection, expected) => {
            validate_observed_selection(state, expected, window, cx)?;
            apply_selection(state, selection, cx)?;
        }
        EditorCommand::Select(selection) => {
            apply_selection(state, selection, cx)?;
        }
        EditorCommand::Focus => state.focus(window, cx),
        EditorCommand::Undo => {
            if !state.bridge_undo(window, cx) {
                return Err(EditorError::LimitExceeded);
            }
        }
        EditorCommand::Redo => {
            if !state.bridge_redo(window, cx) {
                return Err(EditorError::LimitExceeded);
            }
        }
        EditorCommand::Submit | EditorCommand::ReadSnapshot => (),
        EditorCommand::ReadContentHintStatus
        | EditorCommand::ReadViewport
        | EditorCommand::ScrollViewport(_)
        | EditorCommand::Search(_)
        | EditorCommand::ReadRangeBounds(..) => return Err(EditorError::NativeFailure),
    }
    Ok(snapshot(state, window, cx))
}

enum State {
    Input(Entity<InputState>),
    Textarea(Entity<TextareaState>),
    SourceEditor(Entity<EditorState>),
}
pub(super) struct Instance {
    state: State,
    config: EditorConfig,
    privacy: EditorPrivacy,
    content_hint: Option<gpuio_protocol::input_content_hint::Hint>,
    format: Option<Arc<gpuio_protocol::input_format::Config>>,
    validation: Option<Arc<crate::input_validation::Policy>>,
    layout: Option<gpuio_protocol::text_area_layout::Config>,
    searchable: bool,
    frame: Option<Arc<gpuio_protocol::editor_frame::Config>>,
    accessibility: Option<Arc<gpuio_protocol::accessibility::Config>>,
    route: Rc<Route>,
    document: Option<Arc<gpuio_protocol::editor_document::Handle>>,
    initial_document_viewport: Option<(i64, gpui::Point<gpui::Pixels>)>,
    _subscriptions: Vec<Subscription>,
    combobox: Option<Rc<RefCell<super::combobox::State>>>,
}
impl Instance {
    #[cfg(feature = "native-tests")]
    pub(super) fn input_bounds(&self, cx: &App) -> gpui::Bounds<gpui::Pixels> {
        match &self.state {
            State::Input(state) => state.read(cx).input_bounds(),
            State::Textarea(state) => state.read(cx).input_bounds(),
            State::SourceEditor(state) => state.read(cx).input_bounds(),
        }
    }

    #[cfg(feature = "native-tests")]
    pub(super) fn liveness_probe(&self) -> Box<dyn Fn() -> bool> {
        match &self.state {
            State::Input(state) => {
                let weak = state.downgrade();
                Box::new(move || weak.upgrade().is_some())
            }
            State::Textarea(state) => {
                let weak = state.downgrade();
                Box::new(move || weak.upgrade().is_some())
            }
            State::SourceEditor(state) => {
                let weak = state.downgrade();
                Box::new(move || weak.upgrade().is_some())
            }
        }
    }
    pub(super) fn new<T: 'static>(
        id: WindowId,
        node: &crate::tree::Node,
        session: SharedSession,
        gate: super::focus::Shared,
        transport: Arc<Transport>,
        window: &mut Window,
        cx: &mut Context<T>,
    ) -> Self {
        let config = node
            .editor
            .as_ref()
            .expect("validated editor")
            .as_ref()
            .clone();
        let route = Rc::new(Route {
            window: id,
            node: node.id,
            session,
            gate,
            transport,
            document: node.editor_document.clone(),
            last: RefCell::new(None),
            anchor_waiting: RefCell::new(None),
            last_search: RefCell::new(None),
        });
        let combobox = (node.kind == Kind::Combobox)
            .then(|| Rc::new(RefCell::new(super::combobox::State::default())));
        let mut initial_document_viewport = None;
        let (state, subscriptions) = if matches!(node.kind, Kind::Input | Kind::Combobox) {
            let entity = cx.new(|cx| {
                InputState::new(window, cx)
                    .default_value(node.text.to_string())
                    .bridge_max_bytes(MAX_TEXT_BYTES)
                    .bridge_history_budget(EDITOR_HISTORY_BYTES)
            });
            let subscriptions = subscribe(&entity, route.clone(), window, cx);
            entity.update(cx, |state, cx| {
                state.set_masked(
                    node.editor_privacy == EditorPrivacy::PasswordHidden,
                    window,
                    cx,
                );
                configure(
                    state,
                    &config,
                    node.editor_privacy,
                    combobox.clone(),
                    route.clone(),
                    window,
                    cx,
                )
            });
            (State::Input(entity), subscriptions)
        } else if node.kind == Kind::SourceEditor {
            let mut seed = node.editor_document.as_ref().map(|handle| {
                route
                    .session
                    .borrow_mut()
                    .editor_documents
                    .attach(
                        handle,
                        gpuio_protocol::editor_document::Attachment {
                            window: id,
                            node: node.id,
                        },
                    )
                    .expect("validated retained editor attachment")
            });
            initial_document_viewport = seed
                .as_ref()
                .and_then(|seed| seed.viewport.map(|offset| (seed.revision, offset)));
            let entity = cx.new(|cx| {
                let mut state = EditorState::new(window, cx)
                    .soft_wrap(false)
                    .folding(false)
                    .auto_close(false)
                    .line_number(true)
                    .bridge_single_selection()
                    .default_value(
                        seed.as_ref()
                            .map_or_else(|| node.text.to_string(), |seed| seed.text.to_string()),
                    )
                    .bridge_max_bytes(MAX_TEXT_BYTES)
                    .bridge_history_budget(EDITOR_HISTORY_BYTES);
                if let Some(seed) = &mut seed {
                    state = state.bridge_report_unmark();
                    state.bridge_restore_revision(seed.revision);
                    assert!(state.bridge_select(
                        seed.selection.anchor as usize,
                        seed.selection.head as usize,
                        cx
                    ));
                    state
                        .set_source_highlights(
                            SourceHighlightLayer::Lexical,
                            std::mem::take(&mut seed.lexical),
                        )
                        .expect("lexical ranges validated against the source draft");
                    if let Some(offset) = seed.viewport {
                        state.set_scroll_offset(offset, cx);
                    }
                }
                state
            });
            let subscriptions = subscribe(&entity, route.clone(), window, cx);
            entity.update(cx, |state, cx| {
                state.set_searchable(node.editor_searchable, cx);
                configure(
                    state,
                    &config,
                    EditorPrivacy::Plain,
                    None,
                    route.clone(),
                    window,
                    cx,
                );
            });
            (State::SourceEditor(entity), subscriptions)
        } else {
            let entity = cx.new(|cx| {
                TextareaState::new(window, cx)
                    .default_value(node.text.to_string())
                    .bridge_max_bytes(MAX_TEXT_BYTES)
                    .bridge_history_budget(EDITOR_HISTORY_BYTES)
                    .auto_grow(config.min_rows as usize, config.max_rows as usize)
            });
            let subscriptions = subscribe(&entity, route.clone(), window, cx);
            entity.update(cx, |state, cx| {
                state.set_searchable(node.editor_searchable, cx);
                layout::configure(state, None, node.textarea_layout, window, cx);
                configure(
                    state,
                    &config,
                    node.editor_privacy,
                    combobox.clone(),
                    route.clone(),
                    window,
                    cx,
                )
            });
            (State::Textarea(entity), subscriptions)
        };
        let instance = Self {
            state,
            config,
            privacy: node.editor_privacy,
            content_hint: node.editor_content_hint,
            format: node.editor_format.clone(),
            validation: node.editor_validation.clone(),
            layout: node.textarea_layout,
            searchable: node.editor_searchable,
            frame: node.editor_frame.clone(),
            accessibility: node.accessibility.clone(),
            route,
            document: node.editor_document.clone(),
            initial_document_viewport,
            _subscriptions: subscriptions,
            combobox,
        };
        if instance.config.auto_focus
            && !instance.config.disabled
            && instance.route.gate.borrow().allows(node.id)
        {
            window.focus(&instance.focus_handle(cx), cx);
        }
        // Picker mount observations must follow the owner's visibility snapshot.
        let picker_query = instance
            .route
            .session
            .borrow()
            .tree(id)
            .is_some_and(|tree| instance.route.picker_owner(tree).is_some());
        // Retained placement is acknowledged by the tree transaction.
        // Its source is read only through a correlated request.
        if instance.document.is_none() && !picker_query {
            instance
                .route
                .publish(instance.snapshot(window, cx), EditorEventKind::Changed);
        }
        instance.publish_search(cx);
        instance
    }

    fn publish_search(&self, cx: &App) {
        match &self.state {
            State::Input(_) => (),
            State::Textarea(entity) => self.route.publish_search(entity.read(cx)),
            State::SourceEditor(entity) => self.route.publish_search(entity.read(cx)),
        }
    }

    pub(super) fn configure(
        &mut self,
        node: &crate::tree::Node,
        window: &mut Window,
        cx: &mut App,
    ) {
        let config = node.editor.as_deref().expect("admitted editor");
        let accessibility = &node.accessibility;
        let privacy = node.editor_privacy;
        if self.accessibility != *accessibility || self.frame != node.editor_frame {
            self.accessibility = accessibility.clone();
            self.frame = node.editor_frame.clone();
            match &self.state {
                State::Input(entity) => entity.update(cx, |_, cx| cx.notify()),
                State::Textarea(entity) => entity.update(cx, |_, cx| cx.notify()),
                State::SourceEditor(entity) => entity.update(cx, |_, cx| cx.notify()),
            }
        }
        if &self.config == config
            && self.privacy == privacy
            && self.content_hint == node.editor_content_hint
            && self.format == node.editor_format
            && self.validation == node.editor_validation
            && self.layout == node.textarea_layout
            && self.searchable == node.editor_searchable
        {
            return;
        }
        match &self.state {
            State::Input(entity) => entity.update(cx, |state, cx| {
                state.set_masked(privacy == EditorPrivacy::PasswordHidden, window, cx);
                configure(
                    state,
                    config,
                    privacy,
                    self.combobox.clone(),
                    self.route.clone(),
                    window,
                    cx,
                )
            }),
            State::Textarea(entity) => entity.update(cx, |state, cx| {
                state.set_searchable(node.editor_searchable, cx);
                layout::configure(state, self.layout, node.textarea_layout, window, cx);
                configure(
                    state,
                    config,
                    privacy,
                    self.combobox.clone(),
                    self.route.clone(),
                    window,
                    cx,
                );
                state.set_auto_grow(config.min_rows as usize, config.max_rows as usize, cx);
            }),
            State::SourceEditor(entity) => entity.update(cx, |state, cx| {
                state.set_searchable(node.editor_searchable, cx);
                configure(
                    state,
                    config,
                    EditorPrivacy::Plain,
                    None,
                    self.route.clone(),
                    window,
                    cx,
                );
            }),
        }
        self.config = config.clone();
        self.privacy = privacy;
        self.content_hint = node.editor_content_hint;
        self.format = node.editor_format.clone();
        self.validation = node.editor_validation.clone();
        self.layout = node.textarea_layout;
        self.searchable = node.editor_searchable;
    }
    pub(super) fn publish_picker_snapshot(&self, window: &Window, cx: &App) {
        *self.route.last.borrow_mut() = None;
        self.route
            .publish(self.snapshot(window, cx), EditorEventKind::Changed);
    }
    pub(super) fn snapshot(&self, window: &Window, cx: &App) -> EditorSnapshot {
        match &self.state {
            State::Input(entity) => snapshot(entity.read(cx), window, cx),
            State::Textarea(entity) => snapshot(entity.read(cx), window, cx),
            State::SourceEditor(entity) => snapshot(entity.read(cx), window, cx),
        }
    }

    pub(super) fn refresh_document_observations(&self, window: &Window, cx: &App) {
        if let State::SourceEditor(entity) = &self.state {
            self.route.publish_assistance(entity.read(cx), window, cx);
            self.route
                .publish_anchor(entity.read(cx), window, cx, anchor::Paint::Pending);
        }
    }

    pub(super) fn assistance_request(
        &self,
        request: assistance::Request,
        correlation: i64,
        window: &Window,
        cx: &mut App,
    ) -> Result<Option<document::Response>, document::Error> {
        use assistance::Request;
        use document::{Error, Response};
        let State::SourceEditor(entity) = &self.state else {
            return Err(Error::StaleView);
        };
        let handle = self.document.as_ref().ok_or(Error::StaleView)?;
        let editor = entity.read(cx);
        let context = self.route.assistance_context(editor, window, cx);
        let mut session = self.route.session.borrow_mut();
        let state = session
            .editor_documents
            .assistance(handle, self.route.attachment())?;
        if matches!(
            request,
            Request::Await
                | Request::Cancel(..)
                | Request::Resolve(..)
                | Request::PublishDiagnostics(..)
        ) {
            self.route
                .transport
                .editor_document_change(state.observe(context.clone()));
        }
        let mut replacement = None;
        let progress = match request {
            Request::Configure(mode) => {
                let reset_layer = state.mode() != mode;
                let progress = state.configure(mode, context)?;
                if reset_layer {
                    replacement = Some((0, Vec::new()));
                }
                progress
            }
            Request::Trigger => state.emit(assistance::Trigger::Explicit, context)?,
            Request::TriggerAtPointer => {
                if context.composition.is_some() {
                    return Err(Error::Composing);
                }
                if !context.available || !context.focused {
                    return Err(Error::ViewHidden);
                }
                let byte = editor
                    .bridge_pointer_byte(window.mouse_position(), window)
                    .ok_or(Error::ViewHidden)?;
                state.emit(assistance::Trigger::AtPointer(byte as i64), context)?
            }
            Request::CancelWait => {
                self.route
                    .transport
                    .editor_document_change(state.cancel_wait(correlation));
                return Ok(None);
            }
            Request::Await => return state.await_trigger(correlation),
            Request::Cancel(generation, id) => {
                state.with_current(generation, id, |_| Ok(()))?;
                None
            }
            Request::Resolve(generation, id, reply) => {
                state.with_current(generation, id, |current| {
                    if !current.available {
                        return Err(Error::ViewHidden);
                    }
                    if current.composition.is_some() {
                        return Err(Error::Composing);
                    }
                    if !reply.ranges.is_empty() {
                        let text = editor.value();
                        document_edit::validate_assistance_ranges(&text, &reply.ranges)?;
                    }
                    Ok(())
                })?;
                None
            }
            Request::PresentCompletion(..)
            | Request::PresentDescribedCompletion(..)
            | Request::PresentCompletionWithEditorStrip(..)
            | Request::PresentStyledCompletion(..)
            | Request::DismissCompletion(..)
            | Request::PresentInformation(..)
            | Request::DismissInformation(..) => {
                unreachable!("assistance surfaces are dispatched by the window owner")
            }
            Request::PublishDiagnostics(generation, id, entries) => {
                let entries = diagnostics::admit(state, editor, generation, id, &entries)?;
                replacement = Some((id, entries));
                None
            }
        };
        drop(session);
        if let Some((id, entries)) = replacement {
            entity.update(cx, |editor, cx| {
                editor.set_source_diagnostics(id, entries, cx)
            });
        }
        self.route.transport.editor_document_change(progress);
        Ok(Some(Response::Assistance(assistance::Response::Ack)))
    }

    pub(super) fn move_assistance_pointer(
        &self,
        handle: &document::Handle,
        position: Option<gpui::Point<gpui::Pixels>>,
        window: &Window,
        cx: &App,
    ) -> bool {
        let State::SourceEditor(entity) = &self.state else {
            return false;
        };
        if self.document.as_deref() != Some(handle) {
            return false;
        }
        let editor = entity.read(cx);
        let context = self.route.assistance_context(editor, window, cx);
        let current = position
            .filter(|_| context.focused && context.available)
            .and_then(|position| editor.bridge_pointer_byte(position, window))
            .map(|byte| byte as i64);
        let mut session = self.route.session.borrow_mut();
        let Ok(state) = session
            .editor_documents
            .assistance(handle, self.route.attachment())
        else {
            return false;
        };
        self.route
            .transport
            .editor_document_change(state.observe(context.clone()));
        let Some(before) = state.pointer_byte() else {
            return false;
        };
        if current == Some(before) {
            return true;
        }
        let trigger = current.map_or(
            assistance::Trigger::PointerLeft,
            assistance::Trigger::AtPointer,
        );
        let progress = state
            .emit(trigger, context)
            .unwrap_or_else(|error| state.close(error));
        self.route.transport.editor_document_change(progress);
        current.is_some()
    }

    pub(super) fn document_draft(&self, cx: &App) -> crate::editor_document_store::Draft {
        let State::SourceEditor(entity) = &self.state else {
            unreachable!("a retained document requires a source editor")
        };
        let state = entity.read(cx);
        let (anchor, head) = state.bridge_selection();
        crate::editor_document_store::Draft {
            revision: state.bridge_revision(),
            text: state.value().to_string().into(),
            selection: EditorSelection {
                anchor: anchor as i64,
                head: head as i64,
            },
            composition: state.bridge_composition().map(|range| EditorSelection {
                anchor: range.start as i64,
                head: range.end as i64,
            }),
            lexical: Vec::new(),
            viewport: None,
        }
    }

    pub(super) fn document_edit(
        &self,
        expected: i64,
        edits: Vec<gpuio_protocol::editor_document::Edit>,
        selection: EditorSelection,
        window: &mut Window,
        cx: &mut App,
    ) -> Result<(), gpuio_protocol::editor_document::Error> {
        use gpuio_protocol::editor_document::Error;
        self.update_document_at(expected, cx, |state, cx| {
            if self.config.read_only || self.document_disabled() {
                return Err(Error::NotEditable);
            }
            let edit = document_edit::prepare(&state.value(), edits, &selection)?;
            if edit.edits.is_empty() {
                state.bridge_navigate_source(edit.selection, false, cx);
            } else {
                if state.bridge_revision() == i64::MAX {
                    return Err(Error::RevisionExhausted);
                }
                assert!(state.bridge_edit_source(&edit.edits, edit.selection, window, cx));
            }
            Ok(())
        })?;
        self.publish_document_progress(window, cx);
        self.publish_search(cx);
        Ok(())
    }

    pub(super) fn document_navigate(
        &self,
        expected: i64,
        navigation: gpuio_protocol::editor_document::Navigation,
        selection: EditorSelection,
        window: &Window,
        cx: &mut App,
    ) -> Result<(), gpuio_protocol::editor_document::Error> {
        use gpuio_protocol::editor_document::{Error, Navigation};
        self.update_document_at(expected, cx, |state, cx| {
            if self.document_disabled() {
                return Err(Error::NotEditable);
            }
            let reveal = navigation == Navigation::Reveal;
            if reveal && !self.route.gate.borrow().allows(self.route.node) {
                return Err(Error::ViewHidden);
            }
            let selection = document_edit::selection(&selection, &state.value())?;
            state.bridge_navigate_source(selection, reveal, cx);
            Ok(())
        })?;
        self.publish_document_progress(window, cx);
        Ok(())
    }

    pub(super) fn document_set_highlights(
        &self,
        expected: i64,
        layer: gpuio_protocol::editor_document::HighlightLayer,
        spans: Vec<gpuio_protocol::editor_document::HighlightSpan>,
        window: &mut Window,
        cx: &mut App,
    ) -> Result<(), gpuio_protocol::editor_document::Error> {
        use gpuio_protocol::editor_document::HighlightLayer;

        self.update_document_at(expected, cx, |state, _| {
            let layer = match layer {
                HighlightLayer::Lexical => SourceHighlightLayer::Lexical,
                HighlightLayer::Semantic => SourceHighlightLayer::Semantic,
            };
            state
                .set_source_highlights(layer, compact_highlights(spans)?)
                .map_err(highlight_error)
        })?;
        // A repaint need not notify the source or search observers.
        window.refresh();
        Ok(())
    }

    fn document_disabled(&self) -> bool {
        self.config.disabled || self.route.gate.borrow().disabled(self.route.node)
    }

    fn update_document_at(
        &self,
        expected: i64,
        cx: &mut App,
        update: impl FnOnce(
            &mut EditorState,
            &mut Context<EditorState>,
        ) -> Result<(), gpuio_protocol::editor_document::Error>,
    ) -> Result<(), gpuio_protocol::editor_document::Error> {
        use gpuio_protocol::editor_document::Error;
        let State::SourceEditor(entity) = &self.state else {
            return Err(Error::StaleView);
        };
        if self.document.is_none() {
            return Err(Error::StaleView);
        }
        entity.update(cx, |state, cx| {
            if state.bridge_composition().is_some() {
                return Err(Error::Composing);
            }
            if state.bridge_revision() != expected {
                return Err(Error::StaleRevision);
            }
            update(state, cx)
        })
    }

    fn publish_document_progress(&self, window: &Window, cx: &App) {
        let State::SourceEditor(entity) = &self.state else {
            unreachable!("a retained document requires a source editor")
        };
        self.route.publish_changed(entity.read(cx), window, cx);
    }

    pub(super) fn retire_document(&self, cx: &App) {
        let Some(document) = &self.document else {
            return;
        };
        let State::SourceEditor(entity) = &self.state else {
            unreachable!("a retained document requires a source editor")
        };
        let state = entity.read(cx);
        let (revision, text, (anchor, head)) = state.bridge_committed_draft();
        let lexical = if state.bridge_revision() == revision {
            state.source_lexical_highlights().to_vec()
        } else {
            Vec::new()
        };
        // A view can detach again before its first paint. Retain its seed when
        // the committed source revision is still the one that supplied it.
        let viewport = state.layout_scroll_offset().or_else(|| {
            self.initial_document_viewport
                .filter(|(initial_revision, _)| *initial_revision == revision)
                .map(|(_, offset)| offset)
        });
        let committed = crate::editor_document_store::Draft {
            revision,
            text: text.into(),
            selection: EditorSelection {
                anchor: anchor as i64,
                head: head as i64,
            },
            composition: None,
            lexical,
            viewport,
        };
        let (progress, assistance) = self
            .route
            .session
            .borrow_mut()
            .editor_documents
            .detach(
                document,
                gpuio_protocol::editor_document::Attachment {
                    window: self.route.window,
                    node: self.route.node,
                },
                committed,
            )
            .expect("the mounted editor owns its exact attachment");
        self.route.transport.editor_document_change(progress);
        self.route.transport.editor_document_change(assistance);
        self.route.close_anchor();
    }

    pub(super) fn reload_document(
        &self,
        draft: &crate::editor_document_store::Draft,
        window: &mut Window,
        cx: &mut App,
    ) {
        let State::SourceEditor(entity) = &self.state else {
            unreachable!("a retained document requires a source editor")
        };
        entity.update(cx, |state, cx| {
            state.bridge_reload(draft.text.to_string().into(), draft.revision, window, cx);
        });
        self.publish_document_progress(window, cx);
        self.publish_search(cx);
    }
    #[cfg(feature = "native-tests")]
    pub(super) fn mark_test_text(&self, text: &str, window: &mut Window, cx: &mut App) {
        fn mark<M: InputModeKind>(
            entity: &Entity<InputBaseState<M>>,
            text: &str,
            window: &mut Window,
            cx: &mut App,
        ) {
            entity.update(cx, |state, cx| {
                state.replace_and_mark_text_in_range(
                    None,
                    text,
                    Some(0..text.encode_utf16().count()),
                    window,
                    cx,
                );
            });
        }
        match &self.state {
            State::Input(entity) => mark(entity, text, window, cx),
            State::Textarea(entity) => mark(entity, text, window, cx),
            State::SourceEditor(entity) => mark(entity, text, window, cx),
        }
    }
    #[cfg(feature = "native-tests")]
    pub(super) fn commit_test_source_text(&self, text: &str, window: &mut Window, cx: &mut App) {
        let State::SourceEditor(entity) = &self.state else {
            panic!("retained document tests require a source editor");
        };
        entity.update(cx, |state, cx| {
            state.replace_text_in_range(None, text, window, cx);
        });
    }
    #[cfg(feature = "native-tests")]
    pub(super) fn unmark_test_source_text(&self, window: &mut Window, cx: &mut App) {
        let State::SourceEditor(entity) = &self.state else {
            panic!("retained document tests require a source editor");
        };
        entity.update(cx, |state, cx| {
            state.unmark_text(window, cx);
        });
    }
    #[cfg(all(target_os = "macos", feature = "native-image-tests"))]
    pub(super) fn test_source_entity(&self) -> &Entity<EditorState> {
        let State::SourceEditor(entity) = &self.state else {
            panic!("retained document tests require a source editor");
        };
        entity
    }

    pub(super) fn is_composing(&self, cx: &App) -> bool {
        match &self.state {
            State::Input(entity) => entity.read(cx).bridge_composition().is_some(),
            State::Textarea(entity) => entity.read(cx).bridge_composition().is_some(),
            State::SourceEditor(entity) => entity.read(cx).bridge_composition().is_some(),
        }
    }
    #[cfg(feature = "native-tests")]
    pub(super) fn scroll_offset(&self, cx: &App) -> gpui::Point<gpui::Pixels> {
        match &self.state {
            State::Input(entity) => entity.read(cx).scroll_offset(),
            State::Textarea(entity) => entity.read(cx).scroll_offset(),
            State::SourceEditor(entity) => entity.read(cx).scroll_offset(),
        }
    }
    pub(super) fn content_hint(&self) -> Option<gpuio_protocol::input_content_hint::Hint> {
        (!self.config.disabled && !self.config.read_only)
            .then_some(self.content_hint)
            .flatten()
    }
    pub(super) fn clear_revision(&self, cx: &App) -> Option<i64> {
        let State::Input(entity) = &self.state else {
            return None;
        };
        let state = entity.read(cx);
        (state.is_editable() && state.text().len() > 0 && state.bridge_composition().is_none())
            .then(|| state.bridge_revision())
    }
    pub(super) fn clear(&self, revision: i64, window: &mut Window, cx: &mut App) {
        if self.clear_revision(cx) != Some(revision) {
            return;
        }
        let State::Input(entity) = &self.state else {
            return;
        };
        entity.update(cx, |state, cx| {
            let command = EditorCommand::Replace(
                String::new(),
                EditorSelectionPolicy::Start,
                EditorUndoPolicy::Record,
                Some(revision),
            );
            if apply(state, &command, true, window, cx).is_ok() {
                window.focus(&state.focus_handle(cx), cx);
                cx.notify();
            }
        });
    }

    pub(super) fn command_available(&self, action: NativeCommand, cx: &App) -> bool {
        if self.config.disabled {
            return false;
        }
        fn available<M: InputModeKind>(
            state: &InputBaseState<M>,
            action: NativeCommand,
            read_only: bool,
        ) -> bool {
            match action {
                NativeCommand::Copy => state.is_copyable(),
                NativeCommand::Cut => state.is_copyable() && !read_only,
                NativeCommand::Paste | NativeCommand::Undo | NativeCommand::Redo => !read_only,
                NativeCommand::SelectAll => state.text().len() > 0,
            }
        }
        match &self.state {
            State::Input(entity) => available(entity.read(cx), action, self.config.read_only),
            State::Textarea(entity) => available(entity.read(cx), action, self.config.read_only),
            State::SourceEditor(entity) => {
                available(entity.read(cx), action, self.config.read_only)
            }
        }
    }
    pub(super) fn focus_handle(&self, cx: &App) -> FocusHandle {
        match &self.state {
            State::Input(entity) => entity.read(cx).focus_handle(cx),
            State::Textarea(entity) => entity.read(cx).focus_handle(cx),
            State::SourceEditor(entity) => entity.read(cx).focus_handle(cx),
        }
    }
    pub(super) fn combobox(
        &self,
    ) -> Option<(Entity<InputState>, Rc<RefCell<super::combobox::State>>)> {
        match (&self.state, &self.combobox) {
            (State::Input(entity), Some(state)) => Some((entity.clone(), state.clone())),
            _ => None,
        }
    }
    pub(super) fn project_retained_gutter(&self, style: &gpui::StyleRefinement, cx: &mut App) {
        if self.document.is_some()
            && let State::SourceEditor(entity) = &self.state
        {
            // A translucent or patterned background would be painted twice
            // and cannot substitute for the opaque gutter covering the text.
            let background = style
                .background
                .as_ref()
                .and_then(gpui::Fill::color)
                .and_then(|background| background.as_solid())
                .filter(|color| color.a == 1.);
            let foreground = style.text.color;
            entity.update(cx, |state, cx| {
                state.set_source_gutter_colors(background, foreground, cx)
            });
        }
    }

    pub(super) fn element(&self) -> gpui::AnyElement {
        match &self.state {
            State::Input(entity) => entity.clone().into_any_element(),
            State::Textarea(entity) => entity.clone().into_any_element(),
            State::SourceEditor(entity) => entity.clone().into_any_element(),
        }
    }
    pub(super) fn command(
        &mut self,
        command: &EditorCommand,
        window: &mut Window,
        cx: &mut App,
    ) -> EditorResult {
        // Check retained identity even if an old native entity survived until this turn.
        if !self
            .route
            .session
            .borrow()
            .tree(self.route.window)
            .is_some_and(|tree| tree.get(self.route.node).is_some())
        {
            return EditorResult::Failed(EditorError::StaleEditor);
        }
        let replacing = matches!(
            command,
            EditorCommand::Replace(..) | EditorCommand::ReplaceAtSelection(..)
        );
        if self.document.is_some() && replacing {
            return EditorResult::Failed(EditorError::NotEditable);
        }
        let observed_selection = match command {
            EditorCommand::ReplaceAtSelection(_, _, _, expected)
            | EditorCommand::SelectAtSelection(_, expected) => Some(expected),
            _ => None,
        };
        if observed_selection.is_some_and(|expected| expected.require_focus)
            && !self.route.gate.borrow().eligible(self.route.node)
        {
            return EditorResult::Failed(EditorError::FocusBlocked);
        }
        if matches!(command, EditorCommand::Focus | EditorCommand::Submit)
            && (!self.route.gate.borrow().allows(self.route.node)
                || (matches!(command, EditorCommand::Submit) && self.config.disabled))
        {
            return EditorResult::Failed(EditorError::FocusBlocked);
        }
        if matches!(
            command,
            EditorCommand::ReadViewport
                | EditorCommand::ScrollViewport(_)
                | EditorCommand::ReadRangeBounds(..)
        ) {
            return match &self.state {
                State::Input(entity) => {
                    entity.update(cx, |state, cx| viewport::command(state, command, cx))
                }
                State::Textarea(entity) => {
                    entity.update(cx, |state, cx| viewport::command(state, command, cx))
                }
                State::SourceEditor(entity) => {
                    entity.update(cx, |state, cx| viewport::command(state, command, cx))
                }
            };
        }
        if let EditorCommand::Search(command) = command {
            use gpuio_protocol::editor_search::Command;
            if !self.searchable {
                return EditorResult::Failed(EditorError::SearchUnavailable);
            }
            if !matches!(
                command,
                Command::Read | Command::Close | Command::CloseAndFocus(_)
            ) && !self.route.gate.borrow().allows(self.route.node)
            {
                return EditorResult::Failed(EditorError::FocusBlocked);
            }
            let focus_allowed =
                !self.config.disabled && self.route.gate.borrow().allows(self.route.node);
            let result = match &self.state {
                State::Textarea(entity) => entity.update(cx, |state, cx| {
                    search::command(
                        state,
                        command,
                        self.config.disabled,
                        focus_allowed,
                        window,
                        cx,
                    )
                }),
                State::SourceEditor(entity) => entity.update(cx, |state, cx| {
                    search::command(
                        state,
                        command,
                        self.config.disabled,
                        focus_allowed,
                        window,
                        cx,
                    )
                }),
                State::Input(_) => EditorResult::Failed(EditorError::SearchUnavailable),
            };
            if let EditorResult::SearchReplaced(snapshot, _, count) = &result
                && *count > 0
            {
                self.route
                    .publish(snapshot.clone(), EditorEventKind::Changed);
            }
            self.publish_search(cx);
            return result;
        }
        let result = match &self.state {
            State::Input(entity) => {
                entity.update(cx, |state, cx| apply(state, command, true, window, cx))
            }
            State::Textarea(entity) => {
                entity.update(cx, |state, cx| apply(state, command, false, window, cx))
            }
            State::SourceEditor(entity) => {
                entity.update(cx, |state, cx| apply(state, command, false, window, cx))
            }
        };
        match result {
            Ok(snapshot) => {
                if replacing && let Some(combo) = &self.combobox {
                    combo.borrow_mut().replaced(&snapshot.text);
                }
                self.route
                    .publish(snapshot.clone(), EditorEventKind::Changed);
                EditorResult::Applied(snapshot)
            }
            Err(error) => EditorResult::Failed(error),
        }
    }
}
