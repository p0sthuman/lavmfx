//! Audio effects in the Audio sections (clip, layer, group, composition):
//! one band per effect like the video effects (handle · fold · Dry Wet
//! slider with the name on it · B · ✕), its params below, and "+ Audio Effect" with the six built-in ones.

use eframe::egui::{self, RichText, vec2};
use lavmfx_core::audiofx::AUDIO_EFFECTS;
use lavmfx_core::{AudioEffect, AudioTrack, IdGen, Param};

use super::shortcuts::LearnTarget;
use super::theme::ROW_H;
use super::widgets::{
    Icon, RowOpts, Wheel, band_right, bool_param_row, drag_grip, fold_arrow, icon_button, load_fold, param_row,
    reset_on_right_click, store_fold, toggle_box, wheel_slider,
};

/// What our 0..1 → sound mapping is (hover text).
fn hint(effect: &str, param: &str) -> &'static str {
    match (effect, param) {
        (_, "Dry Wet") => "Mix of the original (0) and the effect (1)",
        ("Bitcrusher", "Gain") => "Output level",
        ("Bitcrusher", "Sample Rate") => "1 = full rate … 0 = 200 Hz (held samples)",
        ("Bitcrusher", "Bit Depth") => "1 = 24 bits … 0 = 1 bit",
        ("Bitcrusher", "Dither") => "Adds a little noise before rounding (smoother at low bit depths)",
        ("Bitcrusher", "Jitter") => "Randomises the hold length",
        ("Distortion", "Pre Gain" | "Post Gain") => "0.1 = unchanged, 1 = ×10",
        ("Distortion", "Drive") => "0 = clean … 1 = hard saturation",
        ("Distortion", "Tone") => "1 = bright … 0 = dark (low-pass after the drive)",
        ("EQ-3", "Low") => "Below 250 Hz: 0 = off, 0.5 = 0 dB, 1 = +12 dB",
        ("EQ-3", "Mid") => "250 Hz – 2.5 kHz: 0 = off, 0.5 = 0 dB, 1 = +12 dB",
        ("EQ-3", "High") => "Above 2.5 kHz: 0 = off, 0.5 = 0 dB, 1 = +12 dB",
        ("Flanger", "Depth") => "How much of the swept delay is heard (0 = none)",
        ("Flanger", "Rate") => "Sweep speed, 0 … 10 Hz",
        ("Flanger", "Feedback") => "Resonance of the comb",
        ("Flanger", "Invert") => "Flips the delayed signal (hollow sound)",
        ("Flanger", "Width") => "Sweep range in seconds (default 0.0003; try 0.002–0.01)",
        (_, "Frequency") => "Cutoff, 20 Hz … 20 kHz",
        (_, "Resonance") => "Peak at the cutoff",
        _ => "",
    }
}

/// The band's handle and fold-arrow cells (as the video effects').
const HANDLE_W: f32 = 14.0;
const FOLD_W: f32 = 14.0;

/// The effects of `t` plus the add menu; true when something changed.
///
/// Each effect is one band like a video effect's: drag handle · fold arrow ·
/// Dry Wet slider with the name on it · B · ✕; unfolded, its params below.
pub fn audio_fx_rows(
    ui: &mut egui::Ui,
    t: &mut AudioTrack,
    ids: &mut IdGen,
    salt: impl std::hash::Hash + Copy + std::fmt::Debug,
) -> bool {
    let mut changed = false;
    let mut remove = None;
    let pal = super::theme::pal(ui);
    // Bands drawn (for dropping a dragged one), the one being dragged and
    // whether it was let go this frame.
    let mut bands = Vec::new();
    let mut dragged = None;
    let mut dropped = false;
    for (i, e) in t.effects.iter_mut().enumerate() {
        ui.push_id(("afx", salt, e.id), |ui| {
            let fold_salt = ("afx", salt, e.id);
            let id = ui.make_persistent_id(("section", fold_salt));
            let mut st = egui::collapsing_header::CollapsingState::load_with_default_open(ui.ctx(), id, true);
            load_fold(ui, &fold_salt, &mut st, true);
            let (row, _) = ui.allocate_exact_size(vec2(ui.available_width(), ROW_H), egui::Sense::hover());
            let band = egui::Rect::from_x_y_ranges(ui.max_rect().x_range(), row.y_range());
            ui.painter().rect_filled(band, 0.0, pal.accent_dim);
            bands.push(band);
            let cell_at =
                |l: f32, r: f32| egui::Rect::from_x_y_ranges(band.left() + l..=band.left() + r, band.y_range());

            // Handle: drag to reorder.
            let handle = ui.interact(cell_at(0.0, HANDLE_W), id.with("handle"), egui::Sense::drag());
            let lit = handle.hovered() || handle.dragged();
            drag_grip(
                ui.painter(),
                handle.rect.center(),
                if lit { pal.text_strong } else { pal.text_weak },
            );
            if handle.drag_stopped() {
                dragged = Some(i);
                dropped = true;
            }
            if handle.dragged() {
                dragged = Some(i);
                ui.ctx().set_cursor_icon(egui::CursorIcon::Grabbing);
            } else {
                handle
                    .on_hover_cursor(egui::CursorIcon::Grab)
                    .on_hover_text("Drag: move the effect up or down the list");
            }

            let fold = ui.interact(
                cell_at(HANDLE_W, HANDLE_W + FOLD_W),
                id.with("fold"),
                egui::Sense::click(),
            );
            let mut open = st.is_open();
            if fold.clicked() {
                open = !open;
            }
            st.set_open(open);
            st.store(ui.ctx());
            store_fold(ui, &fold_salt, open, true);
            fold_arrow(
                ui.painter(),
                fold.rect.center(),
                open,
                if fold.hovered() { pal.text_strong } else { pal.text_weak },
            );

            {
                let ui = &mut band_right(ui, band, band.width() - HANDLE_W - FOLD_W);
                ui.spacing_mut().item_spacing.x = 1.0;
                ui.spacing_mut().interact_size.y = 18.0;
                // From the right: ✕ · B; the Dry Wet slider gets the rest.
                let cell = vec2(22.0, band.height() - 2.0);
                if icon_button(ui, Icon::Close, false, cell, true)
                    .on_hover_text("Remove effect")
                    .clicked()
                {
                    remove = Some(i);
                }
                let r = toggle_box(ui, &mut e.bypassed.value, "B", "Bypass", cell);
                super::signals_ui::button_target(ui, &r, LearnTarget::Param(e.bypassed.id));
                changed |= r.changed();
                ui.add_space(2.0);
                let slot = ui.available_rect_before_wrap();
                if let Some(Param::Range(w)) = e.params.get_mut("Dry Wet") {
                    ui.spacing_mut().slider_width = slot.width().max(30.0);
                    let mut v = w.value;
                    let r = wheel_slider(ui, &mut v, w.min..=w.max, Wheel::Linear, false);
                    if r.changed() {
                        w.set(v);
                        changed = true;
                    }
                    changed |= reset_on_right_click(&r, w, None);
                    r.on_hover_text(format!(
                        "{}: Dry Wet {:.0} % (original … effect)",
                        e.name,
                        w.value * 100.0
                    ));
                }
                // The name on the slider (painted: the slider keeps the mouse).
                let mut job = egui::text::LayoutJob::simple_singleline(
                    e.name.clone(),
                    egui::FontId::proportional(13.0),
                    if e.bypassed.value {
                        pal.text_weak
                    } else {
                        pal.text_strong
                    },
                );
                job.wrap = egui::text::TextWrapping::truncate_at_width((slot.width() - 10.0).max(0.0));
                let galley = ui.fonts_mut(|f| f.layout_job(job));
                let at = egui::pos2(slot.left() + 6.0, slot.center().y - galley.size().y / 2.0);
                ui.painter().galley(at, galley, pal.text);
            }
            if !open {
                return;
            }
            let name = e.name.clone();
            for (pname, p) in e.params.iter_mut() {
                match p {
                    Param::Range(r) if pname != "Dry Wet" => {
                        changed |= param_row(
                            ui,
                            pname,
                            r,
                            RowOpts {
                                animate: true,
                                hover: hint(&name, pname),
                                ..Default::default()
                            },
                        )
                        .changed;
                    }
                    Param::Bool(b) => changed |= bool_param_row(ui, pname, b, hint(&name, pname)),
                    _ => {}
                }
            }
        });
    }
    // A dragged band: a line where it would land; let go there to move it.
    if let (Some(from), Some(p)) = (dragged, ui.ctx().pointer_latest_pos()) {
        let to = drop_index(&bands, from, p.y);
        if dropped {
            if to != from {
                let e = t.effects.remove(from);
                t.effects.insert(to, e);
                changed = true;
            }
        } else if let Some(y) = drop_line(&bands, from, to) {
            let x = bands[from].x_range();
            ui.painter().hline(x, y, egui::Stroke::new(3.0, pal.drop));
        }
    }
    if let Some(i) = remove {
        t.effects.remove(i);
        changed = true;
    }
    ui.menu_button(RichText::new("+ Audio Effect").small(), |ui| {
        for s in &AUDIO_EFFECTS {
            if ui.button(s.name).clicked() {
                if let Some(e) = AudioEffect::new(ids, s.name) {
                    t.effects.push(e);
                    changed = true;
                }
                ui.close();
            }
        }
    })
    .response
    .on_hover_text("Add an audio effect (applied in list order, before this track's volume)");
    changed
}

/// Where band `from`, dragged to height `y`, lands: its new index.
fn drop_index(bands: &[egui::Rect], from: usize, y: f32) -> usize {
    let above = bands
        .iter()
        .enumerate()
        .filter(|&(i, b)| i != from && b.center().y < y)
        .count();
    above.min(bands.len().saturating_sub(1))
}

/// Height of the insertion line for a move from `from` to `to` (None: no move).
fn drop_line(bands: &[egui::Rect], from: usize, to: usize) -> Option<f32> {
    if to == from {
        return None;
    }
    Some(if to < from { bands[to].top() } else { bands[to].bottom() })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dragged_band_lands_between_the_others() {
        let band = |i: usize| egui::Rect::from_min_size(egui::pos2(0.0, i as f32 * 20.0), vec2(100.0, 20.0));
        let bands: Vec<_> = (0..3).map(band).collect();
        // Band 0 dragged over band 1's lower half: after it.
        assert_eq!(drop_index(&bands, 0, 35.0), 1);
        assert_eq!(drop_index(&bands, 0, 5.0), 0, "where it was");
        assert_eq!(drop_index(&bands, 0, 500.0), 2, "past the end: last");
        assert_eq!(drop_index(&bands, 2, -10.0), 0, "above the top: first");
        assert_eq!(drop_line(&bands, 0, 0), None);
        assert_eq!(drop_line(&bands, 2, 0), Some(0.0));
        assert_eq!(drop_line(&bands, 0, 2), Some(60.0));
    }
}
