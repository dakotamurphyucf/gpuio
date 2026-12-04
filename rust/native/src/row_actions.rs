use super::focus;
use crate::tree::Tree;
use gpui::{App, Div, HoverListenerMode, Stateful, StatefulInteractiveElement, Window};
use gpuio_protocol::NodeId;
use gpuio_protocol::row_actions::{Reveal, Role};
use std::cell::Cell;
use std::collections::{BTreeMap, BTreeSet};
use std::rc::Rc;

#[derive(Default)]
pub(super) struct State {
    hover: BTreeMap<NodeId, Rc<Cell<bool>>>,
    focused_ancestors: Option<BTreeSet<NodeId>>,
}

impl State {
    pub(super) fn begin_frame(&mut self) {
        self.focused_ancestors = None;
    }

    pub(super) fn finish_frame(&mut self, visited: &BTreeSet<NodeId>) {
        self.hover.retain(|node, _| visited.contains(node));
    }

    pub(super) fn observe(&mut self, row: NodeId, element: Stateful<Div>) -> Stateful<Div> {
        let hovered = self.hover.entry(row).or_default().clone();
        element
            .hover_listener_mode(HoverListenerMode::InputModalityIndependent)
            .on_hover(move |inside, window, _| {
                if hovered.replace(*inside) != *inside {
                    window.refresh();
                }
            })
    }

    pub(super) fn hidden(
        &mut self,
        tree: &Tree,
        strip: NodeId,
        focus: &focus::Manager,
        window: &Window,
        cx: &App,
    ) -> bool {
        if !window.observed_hover_pointer() {
            return false;
        }
        let Some((row, Reveal::HoverOrFocus)) = Self::owner(tree, strip) else {
            return false;
        };
        if self.hover.get(&row).is_some_and(|hovered| hovered.get()) {
            return false;
        }
        let focused = self.focused_ancestors.get_or_insert_with(|| {
            let mut rows = BTreeSet::new();
            let mut cursor = focus.focused_node(window, cx);
            while let Some(node) = cursor.and_then(|id| tree.get(id)) {
                if matches!(node.row_actions, Some(Role::Row(_))) {
                    rows.insert(node.id);
                }
                cursor = node.parent;
            }
            rows
        });
        !focused.contains(&row)
    }

    fn owner(tree: &Tree, strip: NodeId) -> Option<(NodeId, Reveal)> {
        let mut cursor = tree.get(strip)?.parent;
        while let Some(node) = cursor.and_then(|id| tree.get(id)) {
            if let Some(Role::Row(reveal)) = node.row_actions {
                return Some((node.id, reveal));
            }
            cursor = node.parent;
        }
        None
    }
}
