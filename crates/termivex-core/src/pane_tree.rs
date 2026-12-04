//! Pure, UI-agnostic binary split-pane layout tree and broadcast routing state.

use std::collections::HashSet;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SplitAxis {
    /// Side-by-side panes (left | right).
    Horizontal,
    /// Stacked panes (top / bottom).
    Vertical,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FocusStep {
    Next,
    Prev,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PaneNode {
    Leaf(String),
    Split {
        id: String,
        axis: SplitAxis,
        first: Box<PaneNode>,
        second: Box<PaneNode>,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RemoveLeafOutcome {
    /// Pane removed and tree collapsed cleanly; contains a suggested replacement pane to focus.
    Removed { next_focus: String },
    /// The removed pane was the only leaf left in the tree (tab should close).
    LastLeafRemoved,
    /// Target pane was not found in the tree.
    NotFound,
}

impl PaneNode {
    pub fn leaf(pane_id: impl Into<String>) -> Self {
        Self::Leaf(pane_id.into())
    }

    /// Split `target_pane_id` along `axis`, placing `new_pane_id` as the second child.
    pub fn split_leaf(
        &mut self,
        target_pane_id: &str,
        axis: SplitAxis,
        split_id: String,
        new_pane_id: String,
    ) -> bool {
        match self {
            PaneNode::Leaf(id) => {
                if id == target_pane_id {
                    let existing = id.clone();
                    *self = PaneNode::Split {
                        id: split_id,
                        axis,
                        first: Box::new(PaneNode::Leaf(existing)),
                        second: Box::new(PaneNode::Leaf(new_pane_id)),
                    };
                    true
                } else {
                    false
                }
            }
            PaneNode::Split { first, second, .. } => {
                if first.split_leaf(target_pane_id, axis, split_id.clone(), new_pane_id.clone()) {
                    true
                } else {
                    second.split_leaf(target_pane_id, axis, split_id, new_pane_id)
                }
            }
        }
    }

    /// Remove `target_pane_id`, collapsing its parent split into the remaining sibling.
    pub fn remove_leaf(&mut self, target_pane_id: &str) -> RemoveLeafOutcome {
        match self {
            PaneNode::Leaf(id) => {
                if id == target_pane_id {
                    RemoveLeafOutcome::LastLeafRemoved
                } else {
                    RemoveLeafOutcome::NotFound
                }
            }
            PaneNode::Split { first, second, .. } => {
                if matches!(first.as_ref(), PaneNode::Leaf(id) if id == target_pane_id) {
                    let replacement = (**second).clone();
                    let next_focus = replacement.first_leaf_id().to_string();
                    *self = replacement;
                    return RemoveLeafOutcome::Removed { next_focus };
                }
                if matches!(second.as_ref(), PaneNode::Leaf(id) if id == target_pane_id) {
                    let replacement = (**first).clone();
                    let next_focus = replacement.last_leaf_id().to_string();
                    *self = replacement;
                    return RemoveLeafOutcome::Removed { next_focus };
                }
                match first.remove_leaf(target_pane_id) {
                    RemoveLeafOutcome::NotFound => second.remove_leaf(target_pane_id),
                    other => other,
                }
            }
        }
    }

    /// Return all pane IDs in deterministic visual order (left-to-right, top-to-bottom).
    pub fn leaf_ids(&self) -> Vec<String> {
        let mut out = Vec::new();
        self.collect_leaves(&mut out);
        out
    }

    fn collect_leaves(&self, out: &mut Vec<String>) {
        match self {
            PaneNode::Leaf(id) => out.push(id.clone()),
            PaneNode::Split { first, second, .. } => {
                first.collect_leaves(out);
                second.collect_leaves(out);
            }
        }
    }

    pub fn leaf_count(&self) -> usize {
        match self {
            PaneNode::Leaf(_) => 1,
            PaneNode::Split { first, second, .. } => first.leaf_count() + second.leaf_count(),
        }
    }

    pub fn first_leaf_id(&self) -> &str {
        match self {
            PaneNode::Leaf(id) => id,
            PaneNode::Split { first, .. } => first.first_leaf_id(),
        }
    }

    pub fn last_leaf_id(&self) -> &str {
        match self {
            PaneNode::Leaf(id) => id,
            PaneNode::Split { second, .. } => second.last_leaf_id(),
        }
    }

    /// Cycle focus to the next or previous pane in visual order.
    pub fn cycle_focus(&self, current_pane_id: &str, step: FocusStep) -> Option<String> {
        let leaves = self.leaf_ids();
        if leaves.len() <= 1 {
            return None;
        }
        let idx = leaves
            .iter()
            .position(|id| id == current_pane_id)
            .unwrap_or(0);
        let next_idx = match step {
            FocusStep::Next => (idx + 1) % leaves.len(),
            FocusStep::Prev => (idx + leaves.len() - 1) % leaves.len(),
        };
        leaves.get(next_idx).cloned()
    }
}

/// Manages broadcast input membership and target resolution for a tab's panes.
#[derive(Debug, Clone, Default)]
pub struct BroadcastState {
    pub enabled: bool,
    pub selected_panes: HashSet<String>,
}

impl BroadcastState {
    /// Enable broadcast across the given pane IDs (defaults to all panes when `selected_panes` is empty).
    pub fn enable_for(&mut self, all_pane_ids: &[String]) {
        if self.selected_panes.is_empty() {
            for id in all_pane_ids {
                self.selected_panes.insert(id.clone());
            }
        }
        self.enabled = true;
    }

    pub fn disable(&mut self) {
        self.enabled = false;
    }

    pub fn toggle_pane(&mut self, pane_id: &str) {
        if !self.selected_panes.remove(pane_id) {
            self.selected_panes.insert(pane_id.to_string());
        }
        if self.selected_panes.is_empty() {
            self.enabled = false;
        }
    }

    pub fn remove_pane(&mut self, pane_id: &str, remaining_leaf_count: usize) {
        self.selected_panes.remove(pane_id);
        if remaining_leaf_count <= 1 || self.selected_panes.is_empty() {
            self.enabled = false;
        }
    }

    pub fn is_pane_broadcasting(&self, pane_id: &str) -> bool {
        self.enabled && self.selected_panes.contains(pane_id)
    }

    pub fn active_count(&self, all_pane_ids: &[String]) -> usize {
        if !self.enabled {
            return 0;
        }
        all_pane_ids
            .iter()
            .filter(|id| self.selected_panes.contains(*id))
            .count()
    }

    /// Resolve the exact pane IDs that should receive input typed/pasted into `source_pane_id`.
    /// When broadcast is active AND `source_pane_id` is in the broadcast group, returns all
    /// selected panes in visual order; otherwise returns only `[source_pane_id]`.
    pub fn resolve_targets(&self, source_pane_id: &str, all_pane_ids: &[String]) -> Vec<String> {
        if self.is_pane_broadcasting(source_pane_id) {
            let targets: Vec<String> = all_pane_ids
                .iter()
                .filter(|id| self.selected_panes.contains(*id))
                .cloned()
                .collect();
            if !targets.is_empty() {
                return targets;
            }
        }
        vec![source_pane_id.to_string()]
    }
}

/// Returns `true` if a host's tags include `production` (or shorthand `prod`), case-insensitively.
pub fn has_production_tag(tags: &[String]) -> bool {
    tags.iter().any(|t| {
        let lower = t.trim().to_ascii_lowercase();
        lower == "production" || lower == "prod"
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn splits_cycles_focus_and_collapses_on_close() {
        let mut tree = PaneNode::leaf("p1");
        assert!(tree.split_leaf("p1", SplitAxis::Horizontal, "s1".into(), "p2".into()));
        assert!(tree.split_leaf("p2", SplitAxis::Vertical, "s2".into(), "p3".into()));
        assert_eq!(tree.leaf_count(), 3);
        assert_eq!(tree.leaf_ids(), vec!["p1", "p2", "p3"]);

        assert_eq!(
            tree.cycle_focus("p1", FocusStep::Next).as_deref(),
            Some("p2")
        );
        assert_eq!(
            tree.cycle_focus("p3", FocusStep::Next).as_deref(),
            Some("p1")
        );
        assert_eq!(
            tree.cycle_focus("p1", FocusStep::Prev).as_deref(),
            Some("p3")
        );

        // Close middle pane p2 -> collapses s2 leaving p3 next to p1
        assert_eq!(
            tree.remove_leaf("p2"),
            RemoveLeafOutcome::Removed {
                next_focus: "p3".into()
            }
        );
        assert_eq!(tree.leaf_ids(), vec!["p1", "p3"]);

        assert_eq!(
            tree.remove_leaf("p3"),
            RemoveLeafOutcome::Removed {
                next_focus: "p1".into()
            }
        );
        assert_eq!(tree.remove_leaf("p1"), RemoveLeafOutcome::LastLeafRemoved);
    }

    #[test]
    fn broadcast_targets_exact_selected_panes_and_stops_cleanly() {
        let all = vec!["p1".into(), "p2".into(), "p3".into()];
        let mut b = BroadcastState::default();
        b.enable_for(&all);
        assert_eq!(b.active_count(&all), 3);

        // Exclude p2 from broadcast group
        b.toggle_pane("p2");
        assert_eq!(b.active_count(&all), 2);
        // Typing in p1 reaches ONLY p1 & p3
        assert_eq!(b.resolve_targets("p1", &all), vec!["p1", "p3"]);
        // Typing in excluded p2 reaches ONLY p2
        assert_eq!(b.resolve_targets("p2", &all), vec!["p2"]);

        // Turning broadcast off immediately isolates input
        b.disable();
        assert_eq!(b.active_count(&all), 0);
        assert_eq!(b.resolve_targets("p1", &all), vec!["p1"]);
    }

    #[test]
    fn detects_production_tags_case_insensitively() {
        assert!(has_production_tag(&["web".into(), "Production".into()]));
        assert!(has_production_tag(&["PROD".into()]));
        assert!(!has_production_tag(&["staging".into(), "dev".into()]));
    }
}
