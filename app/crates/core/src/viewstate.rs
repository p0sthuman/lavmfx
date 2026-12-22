//! How the panels looked when the composition was saved: folded sections,
//! the selection, the timeline's zoom. Saved with the composition so a
//! reopened show looks as it was left, but not an edit: undo and the
//! "unsaved changes" check ignore it, and it isn't part of the REST schema.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::id::Id;

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ViewState {
    /// Panel sections whose open / folded state differs from their default:
    /// key (panel / section) → open.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub folds: BTreeMap<String, bool>,
    /// Panel sections the user put in another order: panel → section
    /// titles, top first.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub orders: BTreeMap<String, Vec<String>>,
    /// Selected clip, layer and group, by id (active deck).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub selected_clip: Option<Id>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub selected_layer: Option<Id>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub selected_group: Option<Id>,
    /// Timeline panel: zoom (pixels per second), scroll (show seconds at the
    /// left edge) and snap ("Off", "Bars", "Beats", "Half", "Quarter").
    #[serde(skip_serializing_if = "Option::is_none")]
    pub timeline: Option<TimelineView>,
    /// The layer each Layer panel is pinned to (0: the Layer panel, then
    /// Layer Panel 2…), by id; None follows the selected layer.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub layer_pins: Vec<Option<Id>>,
    /// The same for the Group panels.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub group_pins: Vec<Option<Id>>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TimelineView {
    pub px_per_sec: f32,
    pub scroll: f64,
    pub snap: String,
}

impl ViewState {
    pub fn is_empty(&self) -> bool {
        *self == Self::default()
    }

    /// Remember a section's state: stored only while it differs from the default.
    pub fn set_fold(&mut self, key: &str, open: bool, default_open: bool) {
        if open == default_open {
            self.folds.remove(key);
        } else if self.folds.get(key) != Some(&open) {
            self.folds.insert(key.to_owned(), open);
        }
    }

    /// A section's state (its default when not stored).
    pub fn fold(&self, key: &str, default_open: bool) -> bool {
        self.folds.get(key).copied().unwrap_or(default_open)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn folds_store_only_changes() {
        let mut v = ViewState::default();
        assert!(v.is_empty());
        v.set_fold("Layer/\"Video\"", false, true);
        assert!(!v.fold("Layer/\"Video\"", true));
        assert_eq!(v.folds.len(), 1);
        v.set_fold("Layer/\"Video\"", true, true);
        assert!(v.is_empty(), "back to its default: forgotten");
        assert!(v.fold("x", true) && !v.fold("x", false));
    }

    #[test]
    fn panel_pins_are_saved_by_id_and_older_files_have_none() {
        let v = ViewState {
            layer_pins: vec![None, Some(42)],
            group_pins: vec![Some(7)],
            ..Default::default()
        };
        let json = serde_json::to_string(&v).unwrap();
        assert_eq!(serde_json::from_str::<ViewState>(&json).unwrap(), v);
        // No pins: nothing written; a file from before pins reads as none.
        assert_eq!(serde_json::to_string(&ViewState::default()).unwrap(), "{}");
        let old: ViewState = serde_json::from_str(r#"{"selected_layer":3}"#).unwrap();
        assert!(old.layer_pins.is_empty() && old.group_pins.is_empty());
    }
}
