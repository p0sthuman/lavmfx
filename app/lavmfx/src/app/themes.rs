//! Named themes (Preferences › Appearance): the built-in ones (Dark, Light
//! and a few colour themes that ship with the app) and the user's own, saved app-wide in `~/.config/lavmfx/themes.json`. A theme
//! is a set of colours; the UI scale isn't part of it.

use std::cell::RefCell;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use super::theme::Appearance;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Theme {
    pub name: String,
    pub look: Appearance,
}

type Rgb = Option<[u8; 3]>;

/// Colour themes that ship with the app: (name, light, accent, ground,
/// panel, band, text); None keeps the base theme's colour.
const SHIPPED: &[(&str, bool, Rgb, Rgb, Rgb, Rgb, Rgb)] = {
    const DARK: Rgb = Some([15, 15, 15]);
    const GREY: Rgb = Some([172, 172, 172]);
    &[
        ("NeonDark", false, Some([98, 219, 226]), DARK, None, DARK, None),
        ("DeepPurple", false, Some([98, 110, 226]), DARK, None, DARK, None),
        ("CrimsonDark", false, Some([185, 48, 48]), DARK, None, DARK, None),
        ("MintDark", false, Some([124, 226, 98]), DARK, None, DARK, None),
        ("DarkFocus", false, Some([157, 116, 0]), DARK, None, DARK, GREY),
        ("MonoDark", false, Some([66, 66, 66]), DARK, None, DARK, GREY),
        (
            "LightMustard",
            true,
            Some([167, 120, 25]),
            Some([171, 171, 171]),
            Some([170, 170, 170]),
            Some([170, 170, 170]),
            Some([0, 0, 0]),
        ),
    ]
};

/// The themes every install has: Dark, Light and the shipped colour themes.
/// They can't be replaced or deleted.
pub fn builtin() -> Vec<Theme> {
    let base = [("Dark", false), ("Light", true)].map(|(name, light)| Theme {
        name: name.into(),
        look: Appearance {
            light,
            ..Default::default()
        },
    });
    let shipped = SHIPPED
        .iter()
        .map(|&(name, light, accent, ground, panel, band, text)| Theme {
            name: name.into(),
            look: Appearance {
                light,
                accent,
                ground,
                panel,
                band,
                text,
                scale: 1.0,
            },
        });
    base.into_iter().chain(shipped).collect()
}

fn is_builtin(name: &str) -> bool {
    builtin().iter().any(|t| t.name.eq_ignore_ascii_case(name))
}

/// The user's themes and the file they are kept in.
#[derive(Default)]
struct Store {
    path: PathBuf,
    themes: Vec<Theme>,
}

impl Store {
    /// A file that can't be read is an error, not an empty list: saving
    /// over it would lose the themes in it.
    fn open(path: &Path) -> Result<Self, String> {
        let themes = match std::fs::read_to_string(path) {
            Ok(t) => serde_json::from_str(&t).map_err(|e| format!("{}: {e}", path.display()))?,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Vec::new(),
            Err(e) => return Err(format!("{}: {e}", path.display())),
        };
        Ok(Self {
            path: path.to_owned(),
            themes,
        })
    }

    fn write(&self, themes: &[Theme]) -> Result<(), String> {
        let go = || -> std::io::Result<()> {
            if let Some(d) = self.path.parent() {
                std::fs::create_dir_all(d)?;
            }
            let tmp = self.path.with_extension("json.tmp");
            std::fs::write(&tmp, serde_json::to_string_pretty(themes)?)?;
            std::fs::rename(tmp, &self.path)
        };
        go().map_err(|e| format!("Can't save the theme: {e}"))
    }

    /// Save `look`'s colours as `name`; a theme of that name is replaced.
    fn save(&mut self, name: &str, look: &Appearance) -> Result<(), String> {
        let name = name.trim();
        if name.is_empty() {
            return Err("Type a name for the theme first".into());
        }
        if is_builtin(name) {
            return Err(format!("{name} is built in: pick another name"));
        }
        let theme = Theme {
            name: name.to_owned(),
            look: Appearance {
                scale: 1.0,
                ..look.clone()
            },
        };
        let mut themes = self.themes.clone();
        match themes.iter_mut().find(|t| t.name == name) {
            Some(t) => *t = theme,
            None => themes.push(theme),
        }
        self.write(&themes)?;
        self.themes = themes;
        Ok(())
    }

    fn delete(&mut self, name: &str) -> Result<(), String> {
        let mut themes = self.themes.clone();
        themes.retain(|t| t.name != name);
        self.write(&themes)?;
        self.themes = themes;
        Ok(())
    }
}

thread_local! {
    /// Read on first use (the UI runs on one thread).
    static STORE: RefCell<Option<Result<Store, String>>> = const { RefCell::new(None) };
}

fn with_store<R>(f: impl FnOnce(&mut Store) -> Result<R, String>) -> Result<R, String> {
    STORE.with(|s| {
        let mut s = s.borrow_mut();
        let store = s.get_or_insert_with(|| Store::open(&super::dock::config_dir().join("themes.json")));
        f(store.as_mut().map_err(|e| e.clone())?)
    })
}

/// The user's themes, in the order they were first saved. One that is a
/// built-in theme (same name and colours: saved before it shipped) is left out.
pub fn list() -> Result<Vec<Theme>, String> {
    with_store(|s| Ok(own(&s.themes)))
}

fn own(themes: &[Theme]) -> Vec<Theme> {
    let builtin = builtin();
    themes
        .iter()
        .filter(|t| {
            !builtin
                .iter()
                .any(|b| b.name.eq_ignore_ascii_case(&t.name) && b.look.same_colours(&t.look))
        })
        .cloned()
        .collect()
}

/// See [`Store::save`].
pub fn save(name: &str, look: &Appearance) -> Result<(), String> {
    with_store(|s| s.save(name, look))
}

pub fn delete(name: &str) -> Result<(), String> {
    with_store(|s| s.delete(name))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn themes_save_replace_and_delete() {
        let dir = std::env::temp_dir().join(format!("lavmfx-themes-{}", std::process::id()));
        let file = dir.join("themes.json");
        let mut s = Store::open(&file).unwrap();
        assert!(s.themes.is_empty(), "no file: no themes");
        let pink = Appearance {
            accent: Some([236, 72, 140]),
            scale: 1.4,
            ..Default::default()
        };
        s.save(" Pink ", &pink).unwrap();
        s.save("Sun", &builtin()[1].look).unwrap();
        assert!(s.save("light", &pink).is_err(), "built-in names are taken");
        assert!(s.save("  ", &pink).is_err());

        let back = Store::open(&file).unwrap();
        assert_eq!(back.themes, s.themes);
        assert_eq!(back.themes[0].name, "Pink");
        assert_eq!(back.themes[0].look.scale, 1.0, "the UI scale isn't part of a theme");

        s.save("Pink", &Appearance::default()).unwrap();
        assert_eq!(s.themes.len(), 2, "same name: replaced");
        s.delete("Pink").unwrap();
        assert_eq!(Store::open(&file).unwrap().themes.len(), 1);

        // A damaged file is reported and left alone.
        std::fs::write(&file, "{ not json").unwrap();
        assert!(Store::open(&file).is_err());
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "{ not json");
        std::fs::remove_file(&file).unwrap();
        std::fs::remove_dir(&dir).unwrap();
    }

    #[test]
    fn shipped_themes_are_built_in_and_hide_their_saved_copies() {
        let b = builtin();
        assert_eq!((b[0].name.as_str(), b[1].name.as_str()), ("Dark", "Light"));
        assert_eq!(b.len(), 2 + SHIPPED.len());
        let names: std::collections::HashSet<String> = b.iter().map(|t| t.name.to_lowercase()).collect();
        assert_eq!(names.len(), b.len(), "names are unique");
        assert!(is_builtin("neondark"));
        // A theme saved before it shipped is hidden; one changed since stays.
        let neon = b.iter().find(|t| t.name == "NeonDark").unwrap().clone();
        let mut changed = neon.clone();
        changed.look.accent = Some([1, 2, 3]);
        let mine = Theme {
            name: "Mine".into(),
            look: Appearance::default(),
        };
        assert_eq!(own(&[neon, changed.clone(), mine.clone()]), vec![changed, mine]);
    }
}
