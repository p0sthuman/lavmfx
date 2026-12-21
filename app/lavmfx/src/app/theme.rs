//! The app's look in one place (M4b): palette, spacing, radii, text sizes,
//! applied to egui and egui_dock. Panels and widgets take colours from
//! [`pal`] — no colour literals elsewhere (group colours are data).
//!
//! Dark: near-black ground, grey section bands, one mint
//! accent for everything active (selection, playing, animated, on).

use eframe::egui::{self, Color32, CornerRadius, FontId, Stroke, TextStyle};

/// Named colours of one theme.
#[derive(Debug, Clone, Copy)]
pub struct Palette {
    /// Behind panels (dock ground, tab bar, grid background).
    pub ground: Color32,
    /// Panel body.
    pub panel: Color32,
    /// Section header band ("▼ Transport").
    pub band: Color32,
    /// Inputs, slider rails, empty slots.
    pub field: Color32,
    pub button: Color32,
    pub button_hover: Color32,
    pub button_active: Color32,
    pub border: Color32,
    pub text: Color32,
    pub text_weak: Color32,
    pub text_strong: Color32,
    /// The accent (mint): selected, playing, animated, toggled on.
    pub accent: Color32,
    /// Quieter accent (playing slot strip, container fill).
    pub accent_dim: Color32,
    /// Text/icons on the accent.
    pub on_accent: Color32,
    /// Opening / pending (amber).
    pub pending: Color32,
    /// Audio (the pink A fader knob).
    pub audio: Color32,
    /// Bypassed / missing / errors.
    pub danger: Color32,
    /// Drop targets and insert lines.
    pub drop: Color32,
    /// Overlay boxes over video (labels on monitors, drag hints).
    pub overlay: Color32,
    pub overlay_text: Color32,
    /// Video area with nothing to show.
    pub video_empty: Color32,
}

pub const DARK: Palette = Palette {
    ground: Color32::from_gray(8),
    panel: Color32::from_gray(17),
    band: Color32::from_gray(38),
    field: Color32::from_gray(27),
    button: Color32::from_gray(46),
    button_hover: Color32::from_gray(62),
    button_active: Color32::from_gray(78),
    border: Color32::from_gray(34),
    text: Color32::from_gray(200),
    text_weak: Color32::from_gray(118),
    text_strong: Color32::from_gray(240),
    accent: Color32::from_rgb(98, 226, 186),
    accent_dim: Color32::from_rgb(28, 70, 60),
    on_accent: Color32::from_gray(10),
    pending: Color32::from_rgb(232, 176, 52),
    audio: Color32::from_rgb(214, 98, 150),
    danger: Color32::from_rgb(206, 78, 62),
    drop: Color32::from_rgb(96, 170, 255),
    overlay: Color32::from_black_alpha(190),
    overlay_text: Color32::from_gray(230),
    video_empty: Color32::from_gray(10),
};

/// Cool light grey, dark text, a deep green accent: every text colour keeps
/// a contrast of 4.5 or more on the panel.
pub const LIGHT: Palette = Palette {
    ground: Color32::from_rgb(190, 194, 200),
    panel: Color32::from_rgb(226, 229, 233),
    band: Color32::from_rgb(206, 208, 212),
    field: Color32::from_rgb(249, 250, 251),
    button: Color32::from_rgb(201, 204, 207),
    button_hover: Color32::from_rgb(188, 190, 193),
    button_active: Color32::from_rgb(170, 172, 175),
    border: Color32::from_rgb(181, 183, 186),
    text: Color32::from_rgb(32, 36, 43),
    text_weak: Color32::from_rgb(82, 89, 100),
    text_strong: Color32::from_rgb(8, 10, 14),
    accent: Color32::from_rgb(0, 116, 92),
    accent_dim: Color32::from_rgb(172, 214, 202),
    on_accent: Color32::WHITE,
    pending: Color32::from_rgb(176, 108, 0),
    audio: Color32::from_rgb(190, 52, 116),
    danger: Color32::from_rgb(196, 44, 36),
    drop: Color32::from_rgb(24, 100, 214),
    overlay: Color32::from_black_alpha(180),
    overlay_text: Color32::from_gray(245),
    video_empty: Color32::from_gray(24),
};

thread_local! {
    /// Palette set by the last [`apply`] (the UI runs on one thread).
    static CURRENT: std::cell::Cell<Palette> = const { std::cell::Cell::new(DARK) };
}

/// Palette of the current theme, where no `Ui` is at hand (painters).
pub fn cur() -> Palette {
    CURRENT.with(|c| c.get())
}

/// Palette of the current theme, with the user's Appearance colours.
pub fn pal(ui: &egui::Ui) -> Palette {
    pal_ctx(ui.ctx())
}

/// The palette [`apply`] set last. It used to be the built-in Dark / Light
/// palette, so panels ignored the user's colours (the Appearance header and
/// fader handles stayed mint under another accent).
pub fn pal_ctx(_ctx: &egui::Context) -> Palette {
    cur()
}

/// Corner radius of buttons, fields and boxes (nearly square).
pub const RADIUS: u8 = 2;
/// Height of one param row / button.
pub const ROW_H: f32 = 22.0;

/// User look (Preferences › Appearance): base theme, colour overrides, UI scale.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct Appearance {
    pub light: bool,
    pub accent: Option<[u8; 3]>,
    pub ground: Option<[u8; 3]>,
    pub panel: Option<[u8; 3]>,
    pub band: Option<[u8; 3]>,
    pub text: Option<[u8; 3]>,
    /// UI zoom (1 = 100 %).
    pub scale: f32,
}

impl Default for Appearance {
    fn default() -> Self {
        Self {
            light: false,
            accent: None,
            ground: None,
            panel: None,
            band: None,
            text: None,
            scale: 1.0,
        }
    }
}

impl Appearance {
    /// Same colours (the UI scale may differ).
    pub fn same_colours(&self, o: &Appearance) -> bool {
        Self {
            scale: o.scale,
            ..self.clone()
        } == *o
    }

    /// Take the colours of `o`, keep the UI scale.
    pub fn set_colours(&mut self, o: &Appearance) {
        *self = Self {
            scale: self.scale,
            ..o.clone()
        };
    }

    /// Base palette with the overrides applied.
    ///
    /// A Panels colour also sets the surfaces drawn on panels (fields,
    /// borders, the three button states and, unless set too, the section
    /// bands) as shades of it, so one colour tints the whole panel instead of
    /// leaving grey boxes on it. The shade steps match the built-in palettes.
    pub fn palette(&self) -> Palette {
        let mut p = if self.light { LIGHT } else { DARK };
        let c = |v: [u8; 3]| Color32::from_rgb(v[0], v[1], v[2]);
        if let Some(v) = self.ground {
            p.ground = c(v);
        }
        if let Some(v) = self.panel {
            let panel = c(v);
            p.panel = panel;
            if self.light {
                // Light: fields are lighter than the panel, buttons darker.
                let dk = |t: f32| panel.lerp_to_gamma(Color32::BLACK, t);
                p.field = panel.lerp_to_gamma(Color32::WHITE, 0.8);
                p.band = dk(0.09);
                p.border = dk(0.2);
                p.button = dk(0.11);
                p.button_hover = dk(0.17);
                p.button_active = dk(0.25);
            } else {
                let lt = |t: f32| panel.lerp_to_gamma(Color32::WHITE, t);
                p.field = lt(0.04);
                p.border = lt(0.07);
                p.band = lt(0.09);
                p.button = lt(0.12);
                p.button_hover = lt(0.19);
                p.button_active = lt(0.26);
            }
        }
        if let Some(v) = self.band {
            p.band = c(v);
        }
        // After the panel: the dim accent is mixed from the panel in use.
        if let Some(a) = self.accent {
            p.accent = c(a);
            p.accent_dim = p.panel.lerp_to_gamma(p.accent, 0.28);
        }
        if let Some(v) = self.text {
            p.text = c(v);
            p.text_strong = c(v).lerp_to_gamma(if self.light { Color32::BLACK } else { Color32::WHITE }, 0.4);
        }
        p
    }
}

/// Apply the theme to every egui style.
/// egui's fonts with Hack (its bundled monospace font) added as the last
/// fallback of the normal text font: Ubuntu and the emoji fonts have no
/// arrows (→ ←) or ●, which then showed as empty boxes.
pub fn fonts() -> egui::FontDefinitions {
    let mut f = egui::FontDefinitions::default();
    if let Some(prop) = f.families.get_mut(&egui::FontFamily::Proportional)
        && !prop.iter().any(|n| n == "Hack")
    {
        prop.push("Hack".into());
    }
    f
}

pub fn apply(ctx: &egui::Context, look: &Appearance) {
    let p = look.palette();
    let dark = !look.light;
    ctx.set_zoom_factor(look.scale.clamp(0.6, 2.0));
    CURRENT.with(|c| c.set(p));
    ctx.all_styles_mut(|s| {
        let mut v = if dark {
            egui::Visuals::dark()
        } else {
            egui::Visuals::light()
        };
        let r = CornerRadius::same(RADIUS);
        v.panel_fill = p.panel;
        v.window_fill = p.panel;
        v.window_stroke = Stroke::new(1.0, p.border);
        v.window_corner_radius = CornerRadius::same(3);
        v.menu_corner_radius = CornerRadius::same(3);
        v.extreme_bg_color = p.field;
        v.text_edit_bg_color = Some(p.field);
        v.faint_bg_color = p.band;
        v.code_bg_color = p.field;
        v.hyperlink_color = p.accent;
        v.warn_fg_color = p.pending;
        v.error_fg_color = p.danger;
        v.selection.bg_fill = p.accent;
        v.selection.stroke = Stroke::new(1.0, p.on_accent);
        v.handle_shape = egui::style::HandleShape::Rect { aspect_ratio: 0.3 };
        v.slider_trailing_fill = false;
        v.striped = false;

        let w = &mut v.widgets;
        w.noninteractive.bg_fill = p.panel;
        w.noninteractive.weak_bg_fill = p.panel;
        w.noninteractive.bg_stroke = Stroke::new(1.0, p.border);
        w.noninteractive.fg_stroke = Stroke::new(1.0, p.text);
        w.noninteractive.corner_radius = r;
        for (st, fill) in [
            (&mut w.inactive, p.button),
            (&mut w.hovered, p.button_hover),
            (&mut w.active, p.button_active),
            (&mut w.open, p.button_hover),
        ] {
            st.weak_bg_fill = fill;
            st.corner_radius = r;
            st.expansion = 0.0;
        }
        // `bg_fill` of inactive widgets = slider rails and checkbox boxes.
        w.inactive.bg_fill = p.field;
        w.inactive.bg_stroke = Stroke::NONE;
        w.inactive.fg_stroke = Stroke::new(1.0, p.text);
        w.hovered.bg_fill = p.button_hover;
        w.hovered.bg_stroke = Stroke::new(1.0, p.button_active);
        w.hovered.fg_stroke = Stroke::new(1.5, p.text_strong);
        w.active.bg_fill = p.button_active;
        w.active.bg_stroke = Stroke::new(1.0, p.accent);
        w.active.fg_stroke = Stroke::new(1.5, p.text_strong);
        w.open.bg_fill = p.button_hover;
        w.open.fg_stroke = Stroke::new(1.0, p.text_strong);
        s.visuals = v;
        // Text never spills: it ends in "…" (paragraphs opt in to wrapping).
        s.wrap_mode = Some(egui::TextWrapMode::Truncate);

        let sp = &mut s.spacing;
        sp.item_spacing = egui::vec2(4.0, 3.0);
        sp.button_padding = egui::vec2(5.0, 1.0);
        sp.interact_size.y = ROW_H;
        sp.slider_rail_height = 12.0;
        sp.combo_height = 300.0;
        sp.menu_margin = egui::Margin::same(4);
        sp.indent = 14.0;
        // Solid bars whose handle uses the text colour (the button colour was
        // almost the panel's: the grid's scroll bar was invisible, user).
        let mut sc = egui::style::ScrollStyle::solid();
        sc.bar_width = 10.0;
        sc.handle_min_length = 48.0; // grabbable even with 1000+ columns
        sc.foreground_color = true;
        sc.dormant_handle_opacity = 0.45;
        sc.active_handle_opacity = 0.7;
        sc.interact_handle_opacity = 0.95;
        sc.dormant_background_opacity = 1.0;
        sc.active_background_opacity = 1.0;
        sc.interact_background_opacity = 1.0;
        sp.scroll = sc;

        use egui::FontFamily::{Monospace, Proportional};
        s.text_styles = [
            (TextStyle::Heading, FontId::new(16.0, Proportional)),
            (TextStyle::Body, FontId::new(13.0, Proportional)),
            (TextStyle::Button, FontId::new(12.5, Proportional)),
            (TextStyle::Small, FontId::new(10.5, Proportional)),
            (TextStyle::Monospace, FontId::new(12.0, Monospace)),
        ]
        .into();
    });
}

/// egui_dock look: tabs on the ground colour, active tab = panel, centred
/// panel titles, thin separators.
pub fn dock_style(ui: &egui::Ui) -> egui_dock::Style {
    let p = pal(ui);
    let mut st = egui_dock::Style::from_egui(ui.style());
    st.tab_bar.height = 22.0;
    st.tab_bar.bg_fill = p.ground;
    st.tab_bar.hline_color = p.ground;
    st.tab_bar.corner_radius = CornerRadius::ZERO;
    st.main_surface_border_stroke = Stroke::NONE;
    st.separator.width = 3.0;
    st.separator.color_idle = p.ground;
    st.separator.color_hovered = p.button_active;
    st.separator.color_dragged = p.accent;
    let tab = |bg: Color32, text: Color32| egui_dock::TabInteractionStyle {
        outline_color: Color32::TRANSPARENT,
        corner_radius: CornerRadius::ZERO,
        bg_fill: bg,
        text_color: text,
    };
    st.tab.active = tab(p.panel, p.text_strong);
    st.tab.focused = tab(p.panel, p.text_strong);
    st.tab.hovered = tab(p.band, p.text);
    st.tab.inactive = tab(p.ground, p.text_weak);
    st.tab.active_with_kb_focus = st.tab.active.clone();
    st.tab.focused_with_kb_focus = st.tab.focused.clone();
    st.tab.inactive_with_kb_focus = st.tab.inactive.clone();
    st.tab.hline_below_active_tab_name = false;
    st.tab.tab_body.bg_fill = p.panel;
    st.tab.tab_body.stroke = Stroke::NONE;
    st.tab.tab_body.corner_radius = CornerRadius::ZERO;
    // The add-button slot is our tab menu (`dock::show` draws a chevron on it).
    st.buttons.add_tab_color = Color32::TRANSPARENT;
    st.buttons.add_tab_active_color = Color32::TRANSPARENT;
    st.buttons.add_tab_bg_fill = p.button_hover;
    st.buttons.add_tab_border_color = Color32::TRANSPARENT;
    st.buttons.close_tab_color = p.text_weak;
    st.buttons.close_tab_active_color = p.text_strong;
    st.buttons.close_tab_bg_fill = p.button_hover;
    st.overlay.selection_color = p.accent.gamma_multiply(0.4);
    st
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rgb(c: Color32) -> [u8; 3] {
        [c.r(), c.g(), c.b()]
    }

    /// No overrides: the built-in palettes as they are.
    #[test]
    fn default_look_is_the_builtin_palette() {
        let p = Appearance::default().palette();
        for (a, b) in [
            (p.panel, DARK.panel),
            (p.field, DARK.field),
            (p.button, DARK.button),
            (p.band, DARK.band),
        ] {
            assert_eq!(rgb(a), rgb(b));
        }
    }

    /// The shade steps rebuild the built-in greys from the built-in panel
    /// colour (within rounding), so a tinted panel keeps the same contrast.
    #[test]
    fn panel_shades_match_the_builtin_steps() {
        for (light, base) in [(false, DARK), (true, LIGHT)] {
            let look = Appearance {
                light,
                panel: Some(rgb(base.panel)),
                ..Default::default()
            };
            let p = look.palette();
            for (name, got, want) in [
                ("field", p.field, base.field),
                ("border", p.border, base.border),
                ("band", p.band, base.band),
                ("button", p.button, base.button),
                ("button_hover", p.button_hover, base.button_hover),
                ("button_active", p.button_active, base.button_active),
            ] {
                let d = (got.r() as i32 - want.r() as i32).abs();
                assert!(d <= 2, "{name} (light {light}): {:?} vs {:?}", rgb(got), rgb(want));
            }
        }
    }

    /// Text is readable on the light theme's surfaces (WCAG contrast).
    #[test]
    fn light_theme_contrast() {
        let lum = |c: Color32| {
            let f = |v: u8| {
                let v = v as f32 / 255.0;
                if v <= 0.04045 {
                    v / 12.92
                } else {
                    ((v + 0.055) / 1.055).powf(2.4)
                }
            };
            0.2126 * f(c.r()) + 0.7152 * f(c.g()) + 0.0722 * f(c.b())
        };
        let contrast = |a: Color32, b: Color32| {
            let (a, b) = (lum(a), lum(b));
            (a.max(b) + 0.05) / (a.min(b) + 0.05)
        };
        let p = LIGHT;
        for (name, fg, bg) in [
            ("text on panel", p.text, p.panel),
            ("text on button", p.text, p.button),
            ("weak text on panel", p.text_weak, p.panel),
            ("title on an effect band", p.text_strong, p.accent_dim),
            ("text on accent", p.on_accent, p.accent),
            ("text on danger", p.overlay_text, p.danger),
        ] {
            let c = contrast(fg, bg);
            assert!(c >= 4.5, "{name}: {c:.2}");
        }
    }

    /// Loading a theme keeps the UI scale.
    #[test]
    fn colours_without_the_scale() {
        let mut a = Appearance {
            scale: 1.25,
            accent: Some([1, 2, 3]),
            ..Default::default()
        };
        assert!(!a.same_colours(&Appearance::default()));
        a.set_colours(&Appearance::default());
        assert!(a.same_colours(&Appearance::default()));
        assert_eq!(a.scale, 1.25);
    }

    /// A tinted panel tints its fields and buttons; an explicit band wins.
    #[test]
    fn panel_colour_tints_surfaces() {
        let look = Appearance {
            panel: Some([28, 20, 36]),
            band: Some([60, 30, 70]),
            accent: Some([236, 72, 140]),
            ..Default::default()
        };
        let p = look.palette();
        for c in [p.field, p.button, p.button_hover, p.button_active, p.border] {
            assert!(c.b() > c.g(), "not tinted like the panel: {:?}", rgb(c));
        }
        assert!(p.field.r() < p.button.r() && p.button.r() < p.button_active.r());
        assert_eq!(rgb(p.band), [60, 30, 70]);
        // The dim accent is mixed from the user's panel, not the default one.
        assert_eq!(
            rgb(p.accent_dim),
            rgb(Color32::from_rgb(28, 20, 36).lerp_to_gamma(p.accent, 0.28))
        );
    }

    /// Panels get the applied palette, user colours included.
    #[test]
    fn pal_returns_the_applied_look() {
        let ctx = egui::Context::default();
        let look = Appearance {
            accent: Some([236, 72, 140]),
            ..Default::default()
        };
        apply(&ctx, &look);
        assert_eq!(rgb(pal_ctx(&ctx).accent), [236, 72, 140]);
        apply(&ctx, &Appearance::default());
        assert_eq!(rgb(pal_ctx(&ctx).accent), rgb(DARK.accent));
    }

    /// Symbols the UI uses are drawn by the normal text font, not as boxes.
    #[test]
    fn ui_symbols_have_glyphs() {
        let ctx = egui::Context::default();
        ctx.set_fonts(fonts());
        let font = FontId::proportional(14.0);
        let mut out = ctx.run_pass(Default::default(), |ctx| {
            for ch in ['→', '←', '↑', '↓', '↔', '●', '…', '×', '›', '▼', '–'] {
                assert!(ctx.fonts_mut(|f| f.has_glyph(&font, ch)), "no glyph for {ch}");
            }
        });
        // Font atlas uploads nobody draws in a test.
        out.textures_delta.clear();
    }
}
