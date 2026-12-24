//! Layer groups: a named run of layers with its own master, bypass and solo.
//!
//! Membership lives on the layer ([`Layer::group`]); groups are kept in
//! `Composition::layergroups`. Groups with no layers left are dropped by
//! [`Composition::prune_groups`].

use crate::id::Id;
use crate::model::*;

impl Composition {
    /// Index (into `layergroups`) of layer `li`'s group.
    pub fn group_of(&self, li: usize) -> Option<usize> {
        let id = self.layers.get(li)?.group?;
        self.layergroups.iter().position(|g| g.id == id)
    }

    /// Layers (indices, bottom first) of group `gi`.
    pub fn group_members(&self, gi: usize) -> Vec<usize> {
        let Some(id) = self.layergroups.get(gi).map(|g| g.id) else {
            return Vec::new();
        };
        (0..self.layers.len())
            .filter(|&l| self.layers[l].group == Some(id))
            .collect()
    }

    /// New group named `name` holding `layers`. Returns its index.
    pub fn new_group(&mut self, layers: &[usize], name: &str) -> usize {
        let g = LayerGroup::new(&mut self.ids, name);
        let id = g.id;
        self.layergroups.push(g);
        for &l in layers {
            if let Some(layer) = self.layers.get_mut(l) {
                layer.group = Some(id);
            }
        }
        self.prune_groups();
        self.layergroups.iter().position(|g| g.id == id).unwrap_or(0)
    }

    /// Put layer `li` into group `gi`.
    pub fn add_to_group(&mut self, li: usize, gi: usize) {
        let Some(id) = self.layergroups.get(gi).map(|g| g.id) else {
            return;
        };
        if let Some(l) = self.layers.get_mut(li) {
            l.group = Some(id);
        }
        self.prune_groups();
    }

    /// Take layer `li` out of its group.
    pub fn ungroup_layer(&mut self, li: usize) {
        if let Some(l) = self.layers.get_mut(li) {
            l.group = None;
        }
        self.prune_groups();
    }

    /// Dissolve group `gi`; its layers stay, ungrouped.
    pub fn remove_group(&mut self, gi: usize) {
        let Some(id) = self.layergroups.get(gi).map(|g| g.id) else {
            return;
        };
        for l in &mut self.layers {
            if l.group == Some(id) {
                l.group = None;
            }
        }
        self.prune_groups();
    }

    /// Lowest and highest layer index of group `gi` (bottom, top).
    pub fn group_span(&self, gi: usize) -> Option<(usize, usize)> {
        let m = self.group_members(gi);
        Some((*m.first()?, *m.last()?))
    }

    /// Where layer `li` moves to join group `gi` next to it: right below
    /// the group when it comes from below, right above when from above
    /// (`Vec` remove + insert index). `None`: no move (already beside or
    /// inside the group's span).
    pub fn join_index(&self, li: usize, gi: usize) -> Option<usize> {
        let (lo, top) = self.group_span(gi)?;
        if li + 1 < lo {
            Some(lo - 1)
        } else if li > top + 1 {
            Some(top + 1)
        } else {
            None
        }
    }

    /// Where layer `li` moves to leave its group without splitting it: a
    /// middle member goes right above the group; the top and bottom ones
    /// stay where they are (`None`).
    pub fn leave_index(&self, li: usize) -> Option<usize> {
        let (lo, top) = self.group_span(self.group_of(li)?)?;
        (li > lo && li < top).then_some(top)
    }

    /// Where layer `li` goes one step up (`up`) or down: inside its group
    /// (`None` at the group's edge); a layer in no group passes a whole
    /// group in one step, so it never lands inside one.
    pub fn step_index(&self, li: usize, up: bool) -> Option<usize> {
        let next = if up { li.checked_add(1)? } else { li.checked_sub(1)? };
        let group = self.layers.get(li)?.group;
        let beside = self.layers.get(next)?.group;
        match (group, beside) {
            (Some(g), Some(b)) if g == b => Some(next),
            (Some(_), _) => None,
            (None, None) => Some(next),
            (None, Some(_)) => {
                let (lo, top) = self.group_span(self.group_of(next)?)?;
                Some(if up { top } else { lo })
            }
        }
    }

    /// The block group `gi` steps over to move one up (`up`) or down: the
    /// group or the single layer right beside it, as (bottom, top) layer
    /// indices. `None` at the top or bottom of the grid.
    pub fn group_step(&self, gi: usize, up: bool) -> Option<(usize, usize)> {
        let (lo, top) = self.group_span(gi)?;
        let next = if up { top.checked_add(1)? } else { lo.checked_sub(1)? };
        let layer = self.layers.get(next)?;
        match layer.group {
            Some(_) => self.group_span(self.group_of(next)?),
            None => Some((next, next)),
        }
    }

    /// The layer moves (`Vec` remove + insert, in order) that take group
    /// `gi` one step up or down: the block beside it ([`Self::group_step`])
    /// goes to its other side, keeping its own order. Empty: no step.
    pub fn group_move(&self, gi: usize, up: bool) -> Vec<(usize, usize)> {
        let (Some((lo, top)), Some((blo, btop))) = (self.group_span(gi), self.group_step(gi, up)) else {
            return Vec::new();
        };
        let n = btop - blo + 1;
        if up {
            // The block above goes under the group.
            (0..n).map(|k| (blo + k, lo + k)).collect()
        } else {
            // The block below goes over it, its bottom layer first.
            vec![(blo, top); n]
        }
    }

    /// The groups in the grid's order, top first (as the grid shows them).
    pub fn groups_top_first(&self) -> Vec<usize> {
        let mut g: Vec<(usize, usize)> = (0..self.layergroups.len())
            .filter_map(|gi| Some((gi, self.group_span(gi)?.1)))
            .collect();
        g.sort_by_key(|&(_, top)| std::cmp::Reverse(top));
        g.into_iter().map(|(gi, _)| gi).collect()
    }

    /// Drop groups without layers and memberships of groups that don't exist.
    pub fn prune_groups(&mut self) {
        let used: Vec<Id> = self.layers.iter().filter_map(|l| l.group).collect();
        self.layergroups.retain(|g| used.contains(&g.id));
        let ids: Vec<Id> = self.layergroups.iter().map(|g| g.id).collect();
        for l in &mut self.layers {
            if l.group.is_some_and(|g| !ids.contains(&g)) {
                l.group = None;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn group_steps_and_order() {
        let mut c = Composition::new("t", 5, 1);
        let a = c.new_group(&[0, 1], "A");
        let b = c.new_group(&[3, 4], "B");
        // A steps up over layer 2 (no group), B down over it too.
        assert_eq!(c.group_step(a, true), Some((2, 2)));
        assert_eq!(c.group_step(a, false), None, "at the bottom");
        assert_eq!(c.group_step(b, true), None, "at the top");
        assert_eq!(c.group_step(b, false), Some((2, 2)));
        assert_eq!(c.groups_top_first(), [b, a]);
        c.layers[2].group = c.layers[3].group;
        assert_eq!(c.group_step(a, true), Some((2, 4)), "a whole group in one step");
    }

    #[test]
    fn group_moves_keep_blocks_whole() {
        // Layers named by their start place: A = 0, 1; B = 2, 3; layer 4 free.
        let mut c = Composition::new("t", 5, 1);
        for (i, l) in c.layers.iter_mut().enumerate() {
            l.name.value = i.to_string();
        }
        let a = c.new_group(&[0, 1], "A");
        let b = c.new_group(&[2, 3], "B");
        let names = |c: &Composition| {
            c.layers
                .iter()
                .map(|l| l.name.value.clone())
                .collect::<Vec<_>>()
                .join("")
        };
        let run = |c: &mut Composition, g, up| {
            for (from, to) in c.group_move(g, up) {
                assert!(c.move_layer(from, to));
            }
        };
        run(&mut c, a, true);
        assert_eq!(names(&c), "23014", "A over B, each in its order");
        assert_eq!(c.group_span(a), Some((2, 3)));
        run(&mut c, a, true);
        assert_eq!(names(&c), "23401", "A over the free layer");
        assert!(c.group_move(a, true).is_empty(), "at the top");
        run(&mut c, b, false);
        assert!(c.group_move(b, false).is_empty(), "at the bottom");
        run(&mut c, a, false);
        assert_eq!(names(&c), "23014");
        run(&mut c, a, false);
        assert_eq!(names(&c), "01234", "back where it began");
        assert_eq!((c.group_span(a), c.group_span(b)), (Some((0, 1)), Some((2, 3))));
    }

    #[test]
    fn group_lifecycle() {
        let mut c = Composition::new("t", 4, 1);
        let g = c.new_group(&[1, 2], "Lines");
        assert_eq!(c.layergroups[g].name.value, "Lines");
        assert_eq!(c.group_members(g), [1, 2]);
        assert_eq!(c.group_of(2), Some(g));
        assert_eq!(c.group_of(0), None);
        c.add_to_group(3, g);
        assert_eq!(c.group_members(g), [1, 2, 3]);
        c.ungroup_layer(1);
        assert_eq!(c.group_members(g), [2, 3]);
        // Removing its last layers drops the group.
        assert!(c.remove_layer(3));
        assert!(c.remove_layer(2));
        c.prune_groups();
        assert!(c.layergroups.is_empty());
        let g = c.new_group(&[0], "A");
        c.remove_group(g);
        assert!(c.layergroups.is_empty() && c.layers.iter().all(|l| l.group.is_none()));
    }

    #[test]
    fn join_and_leave_keep_a_group_together() {
        let mut c = Composition::new("t", 7, 1);
        let g = c.new_group(&[2, 3, 4], "G");
        assert_eq!(c.group_span(g), Some((2, 4)));
        // Beside it already: no move. Further away: to the near edge.
        assert_eq!(c.join_index(1, g), None);
        assert_eq!(c.join_index(5, g), None);
        assert_eq!(c.join_index(0, g), Some(1), "from below: right under the group");
        assert_eq!(c.join_index(6, g), Some(5), "from above: right over it");
        // Leaving: edges stay, the middle goes over the top.
        assert_eq!(c.leave_index(2), None);
        assert_eq!(c.leave_index(4), None);
        assert_eq!(c.leave_index(3), Some(4));
        assert_eq!(c.leave_index(0), None, "not in a group");
        // Steps: inside the group, or over it from outside.
        assert_eq!(c.step_index(3, true), Some(4));
        assert_eq!(c.step_index(4, true), None, "top of its group");
        assert_eq!(c.step_index(2, false), None, "bottom of its group");
        assert_eq!(c.step_index(1, true), Some(4), "over the group");
        assert_eq!(c.step_index(5, false), Some(2), "under it");
        assert_eq!(c.step_index(0, true), Some(1));
        assert_eq!(c.step_index(6, true), None, "top of the stack");
        assert_eq!(c.step_index(0, false), None);
        // Moved there, the rest stays one block.
        assert!(c.move_layer(3, 4));
        c.ungroup_layer(4);
        assert_eq!(c.group_members(g), [2, 3]);
    }

    #[test]
    fn groups_survive_json() {
        let mut c = Composition::new("t", 2, 1);
        let g = c.new_group(&[0, 1], "G");
        c.layergroups[g].folded = true;
        let back: Composition = serde_json::from_str(&serde_json::to_string(&c).unwrap()).unwrap();
        assert_eq!(back.group_members(0), [0, 1]);
        assert!(back.layergroups[0].folded);
    }
}
