//! Copy / cut / paste of clips in the grid: Ctrl+C / Ctrl+X / Ctrl+V and the
//! slot right-click menu. Paste overwrites, like dropping onto a slot.
//!
//! egui turns Ctrl+C/X/V into `Event::Copy/Cut/Paste`, and only emits
//! `Paste` when the system clipboard holds something. Copy therefore also
//! puts the clips' file paths on the system clipboard as text.

use eframe::egui;

use super::LavmfxApp;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum SlotAction {
    Copy,
    Cut,
    Paste,
    Eject,
    MakeStack,
    ResetDuration,
    ToBin(BinDest),
}

/// Where clips copied from the grid go: a Media Bin and its page.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct BinDest {
    bin: lavmfx_core::Id,
    /// `None`: a new page.
    page: Option<usize>,
}

/// The bins and their pages, for [`to_bin_menu`].
pub(super) type BinList = Vec<(lavmfx_core::Id, String, Vec<String>)>;

/// "Copy … to Media Bin" submenu: every page of every bin, and a new page.
pub(super) fn to_bin_menu(ui: &mut egui::Ui, title: &str, bins: &BinList) -> Option<BinDest> {
    let mut hit = None;
    ui.add_enabled_ui(!bins.is_empty(), |ui| {
        ui.menu_button(title, |ui| {
            for (i, (bin, name, pages)) in bins.iter().enumerate() {
                if bins.len() > 1 {
                    if i > 0 {
                        ui.separator();
                    }
                    ui.label(egui::RichText::new(name).weak());
                }
                for (p, page) in pages.iter().enumerate() {
                    if ui.button(page).clicked() {
                        hit = Some(BinDest {
                            bin: *bin,
                            page: Some(p),
                        });
                        ui.close();
                    }
                }
                if ui.button("New page").clicked() {
                    hit = Some(BinDest { bin: *bin, page: None });
                    ui.close();
                }
            }
        });
    });
    hit
}

/// The file `clip` would keep as a stack: a plain picture or video clip's.
pub(super) fn stackable(clip: &lavmfx_core::Clip) -> Option<String> {
    clip.video_path()
        .filter(|p| clip.source().is_none() && !lavmfx_media::is_audio_file(std::path::Path::new(p)))
        .map(str::to_owned)
}

pub(super) const MAKE_STACK_HOVER: &str = "Turn this clip into a stack: several files played in turn in this slot";

pub(super) const RESET_DURATION_HOVER: &str = "Set Duration back to the file's own length, so the clip plays at its normal \
     speed. Speed, BPM Sync, pictures and generators stay as they are.";

/// Whether `clip` plays a video or audio file: its Duration has a file length
/// to go back to (a picture's is free).
pub(super) fn timed_file(clip: &lavmfx_core::Clip) -> bool {
    clip.source().is_none()
        && clip
            .video_path()
            .is_some_and(|p| !lavmfx_media::is_image_file(std::path::Path::new(p)))
}

impl LavmfxApp {
    /// Reset the Duration of the clips `pick` takes, and say how many changed.
    pub(super) fn reset_durations(&mut self, pick: impl Fn(&lavmfx_core::Clip) -> bool) {
        let n = self.comp.reset_durations(|c| timed_file(c) && pick(c));
        self.status = match n {
            0 => "Every Duration is the file's length already".into(),
            1 => "Duration reset on 1 clip (Ctrl+Z: back)".into(),
            n => format!("Duration reset on {n} clips (Ctrl+Z: back)"),
        };
    }

    /// The same for the clips selected in the grid.
    pub(super) fn reset_selected_durations(&mut self) {
        let ids: std::collections::HashSet<_> = self
            .selection
            .iter()
            .filter_map(|&(l, c)| Some(self.comp.layers.get(l)?.clips.get(c)?.id))
            .collect();
        self.reset_durations(|c| ids.contains(&c.id));
    }

    /// Handle clipboard keys. Call only when no text field has focus.
    pub(super) fn clipboard_shortcuts(&mut self, ctx: &egui::Context) {
        let (copy, cut, paste) = ctx.input(|i| {
            i.events.iter().fold((false, false, false), |(c, x, v), e| match e {
                egui::Event::Copy => (true, x, v),
                egui::Event::Cut => (c, true, v),
                egui::Event::Paste(_) | egui::Event::PasteImage(_) => (c, x, true),
                _ => (c, x, v),
            })
        });
        // Clips were selected in a Media Bin last: the keys act there.
        if let Some((bin, ids)) = self.bin_keys.clone() {
            if copy || cut {
                self.copy_bin_clips(ctx, bin, &ids, cut);
            }
            if paste {
                self.paste_to_bin(bin, ids.last().copied());
            }
            return;
        }
        if cut {
            self.copy_selection(ctx, true);
        } else if copy {
            self.copy_selection(ctx, false);
        }
        if paste {
            self.paste_clips();
        }
    }

    /// Copy (or cut) the selected clips.
    pub(super) fn copy_selection(&mut self, ctx: &egui::Context, cut: bool) {
        let sel: Vec<_> = self.selection.iter().copied().collect();
        if !self.clipboard.copy(&self.comp, &sel) {
            self.status = "Nothing to copy: select clips by their name strip".into();
            return;
        }
        let text = self.clipboard.paths_text();
        ctx.copy_text(if text.is_empty() { "lavmfx clips".into() } else { text });
        let n = self.clipboard.len();
        if cut {
            self.eject_selection();
        }
        self.status = format!(
            "{} {n} clip{}",
            if cut { "Cut" } else { "Copied" },
            if n == 1 { "" } else { "s" }
        );
    }

    /// Copies of the grid's clips at `slots` go to a Media Bin page (a new one
    /// is named `page_name`).
    pub(super) fn copy_to_bin(&mut self, slots: &[(usize, usize)], to: BinDest, page_name: &str) {
        let mut clips = lavmfx_core::clipboard::ClipBoard::default();
        if !clips.copy(&self.comp, slots) {
            self.status = "No clips to copy".into();
            return;
        }
        let Some(page) = to.page.or_else(|| self.comp.add_bin_page(to.bin, page_name)) else {
            return;
        };
        let n = clips.paste_to_bin(&mut self.comp, to.bin, page, usize::MAX);
        if let Some(b) = self.comp.bin_mut(to.bin) {
            b.set_page(page);
            let page = b.pages.get(page).map_or("", |p| p.name.as_str());
            self.status = format!("{n} clip(s) copied to {} › {page}", b.name);
        }
    }

    /// The bins and pages clips can be copied to.
    pub(super) fn bin_list(&self) -> BinList {
        let pages = |b: &lavmfx_core::bin::MediaBin| b.pages.iter().map(|p| p.name.clone()).collect();
        self.comp
            .bins
            .iter()
            .map(|b| (b.id, b.name.clone(), pages(b)))
            .collect()
    }

    /// Paste at the focused slot (one copied clip: into every selected slot).
    pub(super) fn paste_clips(&mut self) {
        if self.clipboard.is_empty() {
            return;
        }
        let Some(anchor) = self.selected_clip else {
            self.status = "Select a slot to paste into".into();
            return;
        };
        let targets: Vec<_> = self.selection.iter().copied().collect();
        // Overwritten playing clips stop on the next tick (their id is gone).
        let written = self.clipboard.paste(&mut self.comp, anchor, &targets);
        let n = written.len();
        let skipped = self.clipboard.len().saturating_sub(n);
        if n > 0 {
            if !written.contains(&anchor) {
                self.selected_clip = written.first().copied();
            }
            self.selection = written.into_iter().collect();
        }
        self.status = format!(
            "Pasted {n} clip{}{}",
            if n == 1 { "" } else { "s" },
            if skipped > 0 && self.clipboard.len() > 1 {
                format!(" ({skipped} below layer 1 skipped)")
            } else {
                String::new()
            }
        );
    }

    /// Run a slot menu action. Copy/cut/paste act on the selection; a slot
    /// outside the selection becomes the selection first. Returns the slot
    /// to eject for `Eject` (handled by the grid's eject logic).
    pub(super) fn slot_menu_action(
        &mut self,
        slot: (usize, usize),
        action: SlotAction,
        ctx: &egui::Context,
    ) -> Option<(usize, usize)> {
        if !self.selection.contains(&slot) {
            self.select_only(slot);
        }
        match action {
            SlotAction::Copy => self.copy_selection(ctx, false),
            SlotAction::Cut => self.copy_selection(ctx, true),
            SlotAction::Paste => {
                self.selected_clip = Some(slot);
                self.paste_clips();
            }
            SlotAction::Eject => return Some(slot),
            SlotAction::ToBin(to) => {
                let slots: Vec<_> = self.selection.iter().copied().collect();
                self.copy_to_bin(&slots, to, "");
            }
            SlotAction::ResetDuration => self.reset_selected_durations(),
            SlotAction::MakeStack => {
                let c = &mut self.comp;
                if let Some(clip) = c.layers.get_mut(slot.0).and_then(|l| l.clips.get_mut(slot.1))
                    && let Some(file) = stackable(clip)
                {
                    clip.load_stack(&mut c.ids, vec![file]);
                    self.select_only(slot);
                }
            }
        }
        None
    }
}

/// Right-click menu of a slot.
pub(super) fn slot_menu(
    r: &egui::Response,
    clip: Option<&lavmfx_core::Clip>,
    can_paste: bool,
    bins: &BinList,
    target: &super::shortcuts::LearnTarget,
) -> Option<SlotAction> {
    let clip = clip.filter(|c| !c.is_empty());
    let filled = clip.is_some();
    let stack = clip.is_some_and(|c| stackable(c).is_some());
    let timed = clip.is_some_and(timed_file);
    let mut hit = None;
    let mut to_bin = None;
    r.context_menu(|ui| {
        let mut item = |ui: &mut egui::Ui, enabled: bool, label: &str, a: SlotAction| {
            if ui.add_enabled(enabled, egui::Button::new(label)).clicked() {
                hit = Some(a);
                ui.close();
            }
        };
        item(ui, filled, "Copy    Ctrl+C", SlotAction::Copy);
        item(ui, filled, "Cut    Ctrl+X", SlotAction::Cut);
        item(ui, can_paste, "Paste    Ctrl+V", SlotAction::Paste);
        if filled && let Some(to) = to_bin_menu(ui, "Copy to Media Bin", bins) {
            to_bin = Some(to);
        }
        ui.separator();
        if stack {
            item(ui, true, "Make Stack", SlotAction::MakeStack);
        }
        if timed {
            item(ui, true, "Reset Duration", SlotAction::ResetDuration);
        }
        item(ui, filled, "Clear    Del", SlotAction::Eject);
        super::signals_ui::unlink_items(ui, target);
    });
    hit.or(to_bin.map(SlotAction::ToBin))
}
