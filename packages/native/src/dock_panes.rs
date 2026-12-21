//! Recursive split-pane & mixed-tab model for the session workspace.
//!
//! Each slot (`Slot::Panel` or `Slot::Below`) holds an optional binary/n-ary
//! `PaneNode` tree whose leaves (`DockPane`) each host any combination of
//! terminals, browser/mockup tabs, file previews, and docked tools in a single
//! shared tab strip. Dragging any tab or pane onto another pane's 5 drop zones
//! (Center = merge as tab, Left/Right/Top/Bottom = split) or onto the chat's
//! edges freely restructures the tree, and closing/removing the last tab of a
//! leaf automatically prunes it and collapses any single-child split.

use std::collections::HashSet;

use crate::dock::Slot;

/// One tab inside a `DockPane`. Any mix of kinds can share a pane's tab bar.
#[derive(Clone, PartialEq, Eq, Hash, Debug)]
pub(crate) enum PaneTab {
    Term(String),
    Browser(String),
    Preview,
    Tools,
    /// The session's notebook (notebook/).
    Notebook,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum SplitAxis {
    /// Children laid out left-to-right.
    Row,
    /// Children laid out top-to-bottom.
    Col,
}

/// Drop target within a pane: merge into its tab strip or split on an edge.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum DropEdge {
    Center,
    Left,
    Right,
    Top,
    Bottom,
}

impl DropEdge {
    pub(crate) fn split_spec(self) -> Option<(SplitAxis, bool)> {
        match self {
            DropEdge::Center => None,
            DropEdge::Left => Some((SplitAxis::Row, false)),
            DropEdge::Right => Some((SplitAxis::Row, true)),
            DropEdge::Top => Some((SplitAxis::Col, false)),
            DropEdge::Bottom => Some((SplitAxis::Col, true)),
        }
    }
}

#[derive(Clone, Debug)]
pub(crate) struct DockPane {
    pub id: u64,
    pub tabs: Vec<PaneTab>,
    pub active: usize,
}

impl DockPane {
    pub(crate) fn new(id: u64, tabs: Vec<PaneTab>) -> Self {
        Self { id, tabs, active: 0 }
    }

    pub(crate) fn active_tab(&self) -> Option<&PaneTab> {
        self.tabs.get(self.active).or_else(|| self.tabs.first())
    }

    pub(crate) fn clamp_active(&mut self) {
        if self.tabs.is_empty() {
            self.active = 0;
        } else if self.active >= self.tabs.len() {
            self.active = self.tabs.len() - 1;
        }
    }

    pub(crate) fn activate(&mut self, tab: &PaneTab) -> bool {
        if let Some(i) = self.tabs.iter().position(|t| t == tab) {
            self.active = i;
            true
        } else {
            false
        }
    }
}

#[derive(Clone, Debug)]
pub(crate) enum PaneNode {
    Leaf(DockPane),
    Split { axis: SplitAxis, children: Vec<PaneNode> },
}

impl PaneNode {
    pub(crate) fn collect_tabs(&self, out: &mut HashSet<PaneTab>) {
        match self {
            PaneNode::Leaf(p) => out.extend(p.tabs.iter().cloned()),
            PaneNode::Split { children, .. } => {
                for c in children {
                    c.collect_tabs(out);
                }
            }
        }
    }

    pub(crate) fn find_pane(&self, pane_id: u64) -> Option<&DockPane> {
        match self {
            PaneNode::Leaf(p) => (p.id == pane_id).then_some(p),
            PaneNode::Split { children, .. } => children.iter().find_map(|c| c.find_pane(pane_id)),
        }
    }

    pub(crate) fn find_pane_mut(&mut self, pane_id: u64) -> Option<&mut DockPane> {
        match self {
            PaneNode::Leaf(p) => (p.id == pane_id).then_some(p),
            PaneNode::Split { children, .. } => children.iter_mut().find_map(|c| c.find_pane_mut(pane_id)),
        }
    }

    pub(crate) fn find_tab_pane(&self, tab: &PaneTab) -> Option<u64> {
        match self {
            PaneNode::Leaf(p) => p.tabs.contains(tab).then_some(p.id),
            PaneNode::Split { children, .. } => children.iter().find_map(|c| c.find_tab_pane(tab)),
        }
    }

    pub(crate) fn is_tab_active(&self, tab: &PaneTab) -> bool {
        match self {
            PaneNode::Leaf(p) => p.active_tab() == Some(tab),
            PaneNode::Split { children, .. } => children.iter().any(|c| c.is_tab_active(tab)),
        }
    }

    /// First pane matching predicate `pred` (used to group newly created tabs
    /// into an existing pane of the same kind when available).
    pub(crate) fn find_first_matching_mut(&mut self, pred: &impl Fn(&DockPane) -> bool) -> Option<&mut DockPane> {
        match self {
            PaneNode::Leaf(p) => pred(p).then_some(p),
            PaneNode::Split { children, .. } => children.iter_mut().find_map(|c| c.find_first_matching_mut(pred)),
        }
    }

    /// Top-rightmost leaf id (so the floating layout-arrangement button only
    /// reserves space in that one pane's header bar).
    pub(crate) fn top_right_leaf_id(&self) -> Option<u64> {
        match self {
            PaneNode::Leaf(p) => Some(p.id),
            PaneNode::Split { axis, children } => match axis {
                SplitAxis::Row => children.last().and_then(PaneNode::top_right_leaf_id),
                SplitAxis::Col => children.first().and_then(PaneNode::top_right_leaf_id),
            },
        }
    }

    /// Removes `tab` from whichever leaf holds it. Returns `true` if removed.
    pub(crate) fn remove_tab(&mut self, tab: &PaneTab) -> bool {
        match self {
            PaneNode::Leaf(p) => {
                let Some(pos) = p.tabs.iter().position(|t| t == tab) else {
                    return false;
                };
                p.tabs.remove(pos);
                if p.active > pos {
                    p.active -= 1;
                }
                p.clamp_active();
                true
            }
            PaneNode::Split { children, .. } => children.iter_mut().any(|c| c.remove_tab(tab)),
        }
    }

    /// Removes all tabs from pane `pane_id` and returns them (preserving order + active index).
    pub(crate) fn take_pane_tabs(&mut self, pane_id: u64) -> Option<(Vec<PaneTab>, usize)> {
        match self {
            PaneNode::Leaf(p) if p.id == pane_id => {
                let active = p.active;
                let tabs = std::mem::take(&mut p.tabs);
                p.active = 0;
                Some((tabs, active))
            }
            PaneNode::Leaf(_) => None,
            PaneNode::Split { children, .. } => children.iter_mut().find_map(|c| c.take_pane_tabs(pane_id)),
        }
    }

    /// Retains only tabs present in `alive` across the entire tree.
    pub(crate) fn retain_tabs(&mut self, alive: &HashSet<PaneTab>) {
        match self {
            PaneNode::Leaf(p) => {
                let active_tab = p.active_tab().cloned();
                p.tabs.retain(|t| alive.contains(t));
                if let Some(at) = active_tab {
                    if !p.activate(&at) {
                        p.clamp_active();
                    }
                } else {
                    p.clamp_active();
                }
            }
            PaneNode::Split { children, .. } => {
                for c in children {
                    c.retain_tabs(alive);
                }
            }
        }
    }

    /// Drops empty leaves and collapses single-child splits + flattens nested same-axis splits.
    pub(crate) fn prune(self) -> Option<Self> {
        match self {
            PaneNode::Leaf(mut p) => {
                p.clamp_active();
                (!p.tabs.is_empty()).then_some(PaneNode::Leaf(p))
            }
            PaneNode::Split { axis, children } => {
                let mut flat = Vec::new();
                for c in children {
                    let Some(pruned) = c.prune() else { continue };
                    match pruned {
                        PaneNode::Split { axis: sub_axis, children: sub_children } if sub_axis == axis => {
                            flat.extend(sub_children);
                        }
                        other => flat.push(other),
                    }
                }
                match flat.len() {
                    0 => None,
                    1 => flat.into_iter().next(),
                    _ => Some(PaneNode::Split { axis, children: flat }),
                }
            }
        }
    }

    /// Splits leaf `target_pane` along `axis`, placing `new_pane` before (`after = false`)
    /// or after (`after = true`) it. Returns `true` if `target_pane` was found.
    pub(crate) fn split_leaf(&mut self, target_pane: u64, axis: SplitAxis, after: bool, new_pane: DockPane) -> bool {
        match self {
            PaneNode::Leaf(p) if p.id == target_pane => {
                let existing = PaneNode::Leaf(p.clone());
                let added = PaneNode::Leaf(new_pane);
                let children = if after { vec![existing, added] } else { vec![added, existing] };
                *self = PaneNode::Split { axis, children };
                true
            }
            PaneNode::Leaf(_) => false,
            PaneNode::Split { axis: my_axis, children } => {
                if *my_axis == axis {
                    if let Some(idx) = children.iter().position(|c| matches!(c, PaneNode::Leaf(p) if p.id == target_pane)) {
                        let insert_at = if after { idx + 1 } else { idx };
                        children.insert(insert_at, PaneNode::Leaf(new_pane));
                        return true;
                    }
                }
                children.iter_mut().any(|c| c.split_leaf(target_pane, axis, after, new_pane.clone()))
            }
        }
    }
}

/// Per-session pane trees for the two dock slots (`Panel` and `Below`).
#[derive(Default, Clone, Debug)]
pub(crate) struct SessionPanes {
    pub panel: Option<PaneNode>,
    pub below: Option<PaneNode>,
}

impl SessionPanes {
    #[allow(dead_code)]
    pub(crate) fn root(&self, slot: Slot) -> Option<&PaneNode> {
        match slot {
            Slot::Panel => self.panel.as_ref(),
            Slot::Below => self.below.as_ref(),
        }
    }

    pub(crate) fn root_mut(&mut self, slot: Slot) -> &mut Option<PaneNode> {
        match slot {
            Slot::Panel => &mut self.panel,
            Slot::Below => &mut self.below,
        }
    }

    pub(crate) fn prune_all(&mut self) {
        self.panel = self.panel.take().and_then(PaneNode::prune);
        self.below = self.below.take().and_then(PaneNode::prune);
    }

    pub(crate) fn find_pane(&self, pane_id: u64) -> Option<(Slot, &DockPane)> {
        if let Some(p) = self.panel.as_ref().and_then(|n| n.find_pane(pane_id)) {
            return Some((Slot::Panel, p));
        }
        if let Some(p) = self.below.as_ref().and_then(|n| n.find_pane(pane_id)) {
            return Some((Slot::Below, p));
        }
        None
    }

    pub(crate) fn find_pane_mut(&mut self, pane_id: u64) -> Option<&mut DockPane> {
        if let Some(p) = self.panel.as_mut().and_then(|n| n.find_pane_mut(pane_id)) {
            return Some(p);
        }
        self.below.as_mut().and_then(|n| n.find_pane_mut(pane_id))
    }

    pub(crate) fn find_tab_slot(&self, tab: &PaneTab) -> Option<(Slot, u64)> {
        if let Some(id) = self.panel.as_ref().and_then(|n| n.find_tab_pane(tab)) {
            return Some((Slot::Panel, id));
        }
        if let Some(id) = self.below.as_ref().and_then(|n| n.find_tab_pane(tab)) {
            return Some((Slot::Below, id));
        }
        None
    }

    pub(crate) fn remove_tab(&mut self, tab: &PaneTab) -> bool {
        let a = self.panel.as_mut().is_some_and(|n| n.remove_tab(tab));
        let b = self.below.as_mut().is_some_and(|n| n.remove_tab(tab));
        self.prune_all();
        a || b
    }

    /// Appends `new_pane` as a sibling in `slot` (vertical stack in `Panel`,
    /// horizontal row in `Below`), or makes it the root if `slot` was empty.
    pub(crate) fn append_pane(&mut self, slot: Slot, new_pane: DockPane, front: bool) {
        let default_axis = match slot {
            Slot::Panel => SplitAxis::Col,
            Slot::Below => SplitAxis::Row,
        };
        let target = self.root_mut(slot);
        match target.take() {
            None => *target = Some(PaneNode::Leaf(new_pane)),
            Some(PaneNode::Split { axis, mut children }) if axis == default_axis => {
                if front {
                    children.insert(0, PaneNode::Leaf(new_pane));
                } else {
                    children.push(PaneNode::Leaf(new_pane));
                }
                *target = Some(PaneNode::Split { axis, children });
            }
            Some(existing) => {
                let children = if front {
                    vec![PaneNode::Leaf(new_pane), existing]
                } else {
                    vec![existing, PaneNode::Leaf(new_pane)]
                };
                *target = Some(PaneNode::Split { axis: default_axis, children });
            }
        }
    }

    /// Moves `tab` into `target_pane` (either merged into its tab strip before
    /// `before_tab`, or split off onto `edge` with a new pane id from `alloc_id`).
    pub(crate) fn drop_tab(
        &mut self,
        tab: PaneTab,
        target_pane: u64,
        edge: DropEdge,
        before_tab: Option<&PaneTab>,
        alloc_id: &mut impl FnMut() -> u64,
    ) -> bool {
        // Prevent splitting a 1-tab pane against itself.
        if let Some((_, p)) = self.find_pane(target_pane) {
            if p.tabs.len() == 1 && p.tabs[0] == tab {
                return false;
            }
        } else {
            return false;
        }
        // Remove from current location WITHOUT pruning away target_pane (we already
        // ensured target_pane either differs or has >= 2 tabs).
        let _ = self.panel.as_mut().is_some_and(|n| n.remove_tab(&tab));
        let _ = self.below.as_mut().is_some_and(|n| n.remove_tab(&tab));

        match edge.split_spec() {
            None => {
                if let Some(p) = self.find_pane_mut(target_pane) {
                    let at = before_tab
                        .and_then(|b| p.tabs.iter().position(|t| t == b))
                        .unwrap_or(p.tabs.len());
                    p.tabs.insert(at, tab);
                    p.active = at;
                }
            }
            Some((axis, after)) => {
                let new_pane = DockPane::new(alloc_id(), vec![tab]);
                let split_ok = self.panel.as_mut().is_some_and(|n| n.split_leaf(target_pane, axis, after, new_pane.clone()))
                    || self.below.as_mut().is_some_and(|n| n.split_leaf(target_pane, axis, after, new_pane));
                if !split_ok {
                    return false;
                }
            }
        }
        self.prune_all();
        true
    }

    /// Moves all tabs of `from_pane` into `target_pane` (Center = merge all tabs,
    /// Left/Right/Top/Bottom = split `target_pane` and place `from_pane` there).
    pub(crate) fn drop_pane(
        &mut self,
        from_pane: u64,
        target_pane: u64,
        edge: DropEdge,
        alloc_id: &mut impl FnMut() -> u64,
    ) -> bool {
        if from_pane == target_pane || self.find_pane(target_pane).is_none() {
            return false;
        }
        let taken = self
            .panel
            .as_mut()
            .and_then(|n| n.take_pane_tabs(from_pane))
            .or_else(|| self.below.as_mut().and_then(|n| n.take_pane_tabs(from_pane)));
        let Some((tabs, active)) = taken else { return false };
        if tabs.is_empty() {
            self.prune_all();
            return false;
        }
        match edge.split_spec() {
            None => {
                if let Some(p) = self.find_pane_mut(target_pane) {
                    let base = p.tabs.len();
                    for t in tabs {
                        if !p.tabs.contains(&t) {
                            p.tabs.push(t);
                        }
                    }
                    p.active = (base + active).min(p.tabs.len().saturating_sub(1));
                }
            }
            Some((axis, after)) => {
                let mut new_pane = DockPane::new(alloc_id(), tabs);
                new_pane.active = active;
                new_pane.clamp_active();
                let _ = self.panel.as_mut().is_some_and(|n| n.split_leaf(target_pane, axis, after, new_pane.clone()))
                    || self.below.as_mut().is_some_and(|n| n.split_leaf(target_pane, axis, after, new_pane));
            }
        }
        self.prune_all();
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn merges_terminal_and_browser_tabs_into_one_pane_and_splits_side_by_side() {
        let mut next = 10u64;
        let mut alloc = || {
            let id = next;
            next += 1;
            id
        };
        let mut sp = SessionPanes::default();
        sp.append_pane(Slot::Panel, DockPane::new(1, vec![PaneTab::Term("t1".into())]), false);
        sp.append_pane(Slot::Below, DockPane::new(2, vec![PaneTab::Term("t2".into())]), false);
        sp.append_pane(Slot::Panel, DockPane::new(3, vec![PaneTab::Browser("web".into())]), false);

        // 1. Split the bottom terminal pane horizontally by dropping t1 onto its Right edge.
        assert!(sp.drop_tab(PaneTab::Term("t1".into()), 2, DropEdge::Right, None, &mut alloc));
        match sp.below.as_ref().unwrap() {
            PaneNode::Split { axis, children } => {
                assert_eq!(*axis, SplitAxis::Row);
                assert_eq!(children.len(), 2);
                assert_eq!(children[0].find_pane(2).unwrap().tabs, vec![PaneTab::Term("t2".into())]);
                assert_eq!(children[1].find_pane(10).unwrap().tabs, vec![PaneTab::Term("t1".into())]);
            }
            other => panic!("expected horizontal split in Below, got {other:?}"),
        }

        // 2. Combine a Browser tab directly into the Terminal pane (pane 2).
        assert!(sp.drop_tab(PaneTab::Browser("web".into()), 2, DropEdge::Center, None, &mut alloc));
        assert!(sp.panel.is_none()); // panel pruned cleanly once empty
        let p2 = sp.find_pane(2).unwrap().1;
        assert_eq!(p2.tabs, vec![PaneTab::Term("t2".into()), PaneTab::Browser("web".into())]);
        assert_eq!(p2.active_tab(), Some(&PaneTab::Browser("web".into())));

        // 3. Split a 2-tab pane against itself by dragging its browser tab to its Bottom edge.
        assert!(sp.drop_tab(PaneTab::Browser("web".into()), 2, DropEdge::Bottom, None, &mut alloc));
        assert_eq!(sp.find_pane(2).unwrap().1.tabs, vec![PaneTab::Term("t2".into())]);
        assert!(sp.find_tab_slot(&PaneTab::Browser("web".into())).is_some());

        // 4. Removing all tabs collapses the split tree back to None.
        sp.remove_tab(&PaneTab::Term("t1".into()));
        sp.remove_tab(&PaneTab::Term("t2".into()));
        sp.remove_tab(&PaneTab::Browser("web".into()));
        assert!(sp.below.is_none());
    }
}
