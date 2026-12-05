//! Give point hit testing the same clip as prepaint, without changing the
//! exposed layout rectangles or making offscreen content undiscoverable.

use accesskit::{Affine, Node, NodeId, Role, TreeUpdate};
use collections::{FxHashMap, FxHashSet};
use std::hash::{DefaultHasher, Hash, Hasher};

use super::{NodeGeometry, ROOT_NODE_ID};

pub(super) fn wrap_clipped_nodes(
    update: &mut TreeUpdate,
    geometry: &FxHashMap<NodeId, NodeGeometry>,
    real_ids: &FxHashSet<NodeId>,
) {
    if !geometry
        .values()
        .any(|geometry| geometry.hit_clip.is_some())
    {
        return;
    }

    let transforms = world_transforms(update);
    let mut reparented = FxHashMap::default();
    let mut wrapper_ids = FxHashSet::default();
    let mut wrappers = Vec::new();
    for (parent, node) in &mut update.nodes {
        let inherited_clip = geometry.get(parent).and_then(|geometry| geometry.hit_clip);
        let clip_for = |child| {
            geometry
                .get(&child)
                .and_then(|geometry| geometry.hit_clip)
                .filter(|clip| Some(*clip) != inherited_clip)
        };
        if !node
            .children()
            .iter()
            .any(|child| clip_for(*child).is_some())
        {
            continue;
        }
        // GPUI measures in window space. If a custom semantic ancestor has a
        // transform, cancel it for the clip alone, then restore it for the child.
        let transformed_parent = transforms.get(parent).copied();
        let scope_transform = transformed_parent.map(Affine::inverse);
        if scope_transform.is_some_and(|inverse| !inverse.is_finite()) {
            continue;
        }
        let mut children = Vec::with_capacity(node.children().len());
        for siblings in node
            .children()
            .chunk_by(|left, right| clip_for(*left) == clip_for(*right))
        {
            let Some(clip) = clip_for(siblings[0]) else {
                children.extend_from_slice(siblings);
                continue;
            };
            let mut scope = Node::new(Role::GenericContainer);
            scope.set_clips_children();
            scope.set_bounds(clip);
            scope.set_children(siblings.to_vec());
            if let (Some(transform), Some(inverse)) = (transformed_parent, scope_transform) {
                scope.set_transform(inverse);
                reparented.extend(siblings.iter().map(|child| (*child, transform)));
            }
            let id = reserve_scope_id(siblings[0], real_ids, &mut wrapper_ids);
            wrappers.push((id, scope));
            children.push(id);
        }
        node.set_children(children);
    }
    if !reparented.is_empty() {
        for (id, node) in &mut update.nodes {
            if let Some(parent_transform) = reparented.get(id) {
                node.set_transform(
                    *parent_transform * node.transform().copied().unwrap_or(Affine::IDENTITY),
                );
            }
        }
    }
    update.nodes.extend(wrappers);
}

fn world_transforms(update: &TreeUpdate) -> FxHashMap<NodeId, Affine> {
    let mut result = FxHashMap::default();
    if update
        .nodes
        .iter()
        .any(|(_, node)| node.transform().is_some())
    {
        let nodes: FxHashMap<_, _> = update.nodes.iter().map(|(id, node)| (*id, node)).collect();
        let mut pending = vec![(ROOT_NODE_ID, Affine::IDENTITY)];
        let mut visited = FxHashSet::default();
        while let Some((id, parent_transform)) = pending.pop() {
            if !visited.insert(id) {
                continue;
            }
            let node = nodes[&id];
            let transform =
                parent_transform * node.transform().copied().unwrap_or(Affine::IDENTITY);
            if transform != Affine::IDENTITY {
                result.insert(id, transform);
            }
            pending.extend(node.children().iter().map(|child| (*child, transform)));
        }
    }
    result
}

fn reserve_scope_id(
    child: NodeId,
    real_ids: &FxHashSet<NodeId>,
    wrapper_ids: &mut FxHashSet<NodeId>,
) -> NodeId {
    // Reserve against every producer ID already recorded by this frame's
    // builder, plus the fixed window root. There is no reserved hash domain.
    let mut hasher = DefaultHasher::new();
    "gpui.hit-clip".hash(&mut hasher);
    child.hash(&mut hasher);
    let mut id = NodeId(hasher.finish());
    while id == ROOT_NODE_ID || real_ids.contains(&id) || !wrapper_ids.insert(id) {
        id.0 = id.0.wrapping_add(1);
    }
    id
}

#[cfg(test)]
mod tests {
    use super::*;
    use accesskit::{Rect, Tree, TreeId};

    #[test]
    fn clip_stays_in_window_space_under_custom_ancestor_transforms() {
        let outer = NodeId(1);
        let viewport = NodeId(2);
        let row = NodeId(3);
        let next_row = NodeId(4);
        let occupied = reserve_scope_id(row, &FxHashSet::default(), &mut FxHashSet::default());
        let outer_transform = Affine::new([0., 1., -1., 0., 200., 10.]);
        let viewport_transform = Affine::scale_non_uniform(2., 4.);
        let row_transform = Affine::translate((2., 8.));
        let row_bounds = Rect::new(1., 2., 5., 8.);
        let parent_transform = outer_transform * viewport_transform;
        let node = |role, children: Vec<NodeId>, transform| {
            let mut node = Node::new(role);
            node.set_children(children);
            if let Some(transform) = transform {
                node.set_transform(transform);
            }
            node
        };
        let mut row_node = node(Role::Label, vec![], Some(row_transform));
        row_node.set_bounds(row_bounds);
        let original = TreeUpdate {
            nodes: vec![
                (
                    ROOT_NODE_ID,
                    node(Role::Window, vec![occupied, outer], None),
                ),
                (occupied, node(Role::Button, vec![], None)),
                (
                    outer,
                    node(Role::Group, vec![viewport], Some(outer_transform)),
                ),
                (
                    viewport,
                    node(Role::Log, vec![row, next_row], Some(viewport_transform)),
                ),
                (row, row_node),
                (next_row, node(Role::Label, vec![], None)),
            ],
            tree: Some(Tree::new(ROOT_NODE_ID)),
            tree_id: TreeId::ROOT,
            focus: occupied,
        };
        let real_ids = original.nodes.iter().map(|(id, _)| *id).collect();
        let mut prior = None;
        for height in [64., 72.] {
            let clip = Rect::new(44., 56., 122., height);
            let geometry = [row, next_row]
                .into_iter()
                .map(|id| {
                    (
                        id,
                        NodeGeometry {
                            bounds: crate::Bounds::default(),
                            hit_clip: Some(clip),
                        },
                    )
                })
                .collect();
            let mut update = original.clone();
            wrap_clipped_nodes(&mut update, &geometry, &real_ids);
            let nodes: FxHashMap<_, _> =
                update.nodes.iter().map(|(id, node)| (*id, node)).collect();
            let [scope_id] = nodes[&viewport].children() else {
                panic!("expected one shared point-clip scope");
            };
            assert_ne!(*scope_id, occupied);
            assert_eq!(*prior.get_or_insert(*scope_id), *scope_id);
            assert_eq!(update.focus, occupied);
            assert_eq!(nodes[&occupied].role(), Role::Button);
            let scope = nodes[scope_id];
            assert!(scope.clips_children());
            assert_eq!(scope.bounds(), Some(clip));
            assert_eq!(scope.children(), &[row, next_row]);
            let scope_world = parent_transform * *scope.transform().unwrap();
            assert_eq!(scope_world, Affine::IDENTITY);
            assert_eq!(nodes[&row].bounds(), Some(row_bounds));
            assert_eq!(
                scope_world * *nodes[&row].transform().unwrap(),
                parent_transform * row_transform,
            );
            assert_eq!(
                scope_world * *nodes[&next_row].transform().unwrap(),
                parent_transform,
            );
        }
    }
}
