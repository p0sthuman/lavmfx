//! Folder clips: one slot that plays the media files of a folder in turn.
//!
//! The clip stores the folder path ([`crate::sources::ClipSource::Folder`]) and
//! two params in `video.sourceparams`: the order and how many beats an image
//! stays. Videos move on at their end. Scanning takes a filter, so the app
//! decides what counts as media (the media crate's extension lists).

use std::cmp::Ordering;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use crate::id::IdGen;
use crate::param::{ChoiceParam, Param, ParameterCollection, RangeParam};

/// Options of the order param.
pub const ORDERS: &[&str] = &["Name", "Date", "Random"];
/// Orders of a stack clip (its files as listed, or shuffled).
pub const STACK_ORDERS: &[&str] = &["List", "Random"];
/// Param names in `sourceparams`.
pub const ORDER: &str = "Order";
pub const IMAGE_BEATS: &str = "Image Beats";
/// Beats an image stays by default (a bar).
pub const DEFAULT_IMAGE_BEATS: f64 = 4.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Order {
    /// By file name, numbers compared by value (`2` before `10`).
    Name,
    /// Oldest change first.
    Date,
    /// Shuffled, a new shuffle each pass.
    Random,
    /// As listed (stack clips).
    List,
}

impl Order {
    pub fn from_option(s: &str) -> Self {
        match s {
            "Date" => Self::Date,
            "Random" => Self::Random,
            "List" => Self::List,
            _ => Self::Name,
        }
    }
}

/// The params of a new folder clip.
pub fn params(ids: &mut IdGen) -> ParameterCollection {
    let mut p = ParameterCollection::new();
    p.insert(ORDER.into(), Param::Choice(ChoiceParam::new(ids.alloc(), ORDERS, 0)));
    p.insert(
        IMAGE_BEATS.into(),
        Param::Range(RangeParam::new(ids.alloc(), 0.25, 64.0, DEFAULT_IMAGE_BEATS)),
    );
    p
}

/// The params of a new stack clip (order List / Random, image beats).
pub fn stack_params(ids: &mut IdGen) -> ParameterCollection {
    let mut p = params(ids);
    p.insert(
        ORDER.into(),
        Param::Choice(ChoiceParam::new(ids.alloc(), STACK_ORDERS, 0)),
    );
    p
}

/// A stack clip's files as playlist items (in list order; missing files are
/// left out, the next look at the list finds them again).
pub fn items_of(files: &[PathBuf], keep: impl Fn(&Path) -> bool) -> Vec<Item> {
    files
        .iter()
        .filter(|f| keep(f))
        .filter_map(|f| {
            let m = std::fs::metadata(f).ok()?;
            Some(Item {
                path: f.clone(),
                modified: m.modified().ok(),
            })
        })
        .collect()
}

/// (order, image beats) from a folder clip's params (defaults when missing).
pub fn settings(p: Option<&ParameterCollection>) -> (Order, f64) {
    let order = match p.and_then(|p| p.get(ORDER)) {
        Some(Param::Choice(c)) => Order::from_option(&c.value),
        _ => Order::Name,
    };
    let beats = match p.and_then(|p| p.get(IMAGE_BEATS)) {
        Some(Param::Range(r)) if r.value > 0.0 => r.value,
        _ => DEFAULT_IMAGE_BEATS,
    };
    (order, beats)
}

/// One file of the folder.
#[derive(Debug, Clone, PartialEq)]
pub struct Item {
    pub path: PathBuf,
    pub modified: Option<SystemTime>,
}

/// The files directly in `dir` that `keep` accepts (no subfolders, no
/// hidden files), in name order.
pub fn scan(dir: &Path, keep: impl Fn(&Path) -> bool) -> std::io::Result<Vec<Item>> {
    let mut items = Vec::new();
    for entry in std::fs::read_dir(dir)? {
        let Ok(entry) = entry else { continue };
        let path = entry.path();
        let hidden = path
            .file_name()
            .and_then(|n| n.to_str())
            .is_some_and(|n| n.starts_with('.'));
        // Follows symlinks: a linked media file counts like the file.
        let Ok(meta) = std::fs::metadata(&path) else { continue };
        if hidden || !meta.is_file() || !keep(&path) {
            continue;
        }
        items.push(Item {
            path,
            modified: meta.modified().ok(),
        });
    }
    sort(&mut items, Order::Name, 0);
    Ok(items)
}

/// Put `items` in `order`; `seed` picks the shuffle for [`Order::Random`].
pub fn sort(items: &mut [Item], order: Order, seed: u64) {
    match order {
        Order::List => {}
        Order::Name => items.sort_by(|a, b| natural_cmp(&name_of(&a.path), &name_of(&b.path))),
        Order::Date => items.sort_by(|a, b| {
            a.modified
                .cmp(&b.modified)
                .then_with(|| natural_cmp(&name_of(&a.path), &name_of(&b.path)))
        }),
        Order::Random => {
            items.sort_by(|a, b| natural_cmp(&name_of(&a.path), &name_of(&b.path)));
            // Fisher–Yates with xorshift64*: the same seed gives the same order.
            let mut x = seed ^ 0x9E37_79B9_7F4A_7C15;
            for i in (1..items.len()).rev() {
                x ^= x >> 12;
                x ^= x << 25;
                x ^= x >> 27;
                let r = x.wrapping_mul(0x2545_F491_4F6C_DD1D);
                items.swap(i, (r % (i as u64 + 1)) as usize);
            }
        }
    }
}

fn name_of(p: &Path) -> String {
    p.file_name()
        .map(|n| n.to_string_lossy().to_lowercase())
        .unwrap_or_default()
}

/// Compare names with runs of digits compared as numbers: `img2` < `img10`.
pub fn natural_cmp(a: &str, b: &str) -> Ordering {
    let (mut a, mut b) = (a.chars().peekable(), b.chars().peekable());
    loop {
        match (a.peek().copied(), b.peek().copied()) {
            (None, None) => return Ordering::Equal,
            (None, Some(_)) => return Ordering::Less,
            (Some(_), None) => return Ordering::Greater,
            (Some(x), Some(y)) if x.is_ascii_digit() && y.is_ascii_digit() => {
                let take = |it: &mut std::iter::Peekable<std::str::Chars>| {
                    let mut s = String::new();
                    while let Some(c) = it.peek().copied().filter(char::is_ascii_digit) {
                        s.push(c);
                        it.next();
                    }
                    s
                };
                let (na, nb) = (take(&mut a), take(&mut b));
                let (ta, tb) = (na.trim_start_matches('0'), nb.trim_start_matches('0'));
                let o = ta
                    .len()
                    .cmp(&tb.len())
                    .then_with(|| ta.cmp(tb))
                    .then_with(|| na.len().cmp(&nb.len()));
                if o != Ordering::Equal {
                    return o;
                }
            }
            (Some(x), Some(y)) => {
                if x != y {
                    return x.cmp(&y);
                }
                a.next();
                b.next();
            }
        }
    }
}

/// How long one item plays: an image `beats` beats at `bpm`, a video its
/// file length (at least a frame, so an empty file can't stall the list).
pub fn item_secs(still: bool, file_secs: f64, beats: f64, bpm: f64) -> f64 {
    if still {
        beats.max(0.0) * 60.0 / bpm.max(1.0)
    } else {
        file_secs.max(0.04)
    }
}

/// Where a folder clip is in its list. A new pass (and a reshuffle in
/// Random order) starts after the last item.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Playlist {
    pub items: Vec<Item>,
    /// Index of the item playing.
    pub index: usize,
    /// Passes completed (seeds Random's next shuffle).
    pub pass: u64,
}

impl Playlist {
    pub fn new(mut items: Vec<Item>, order: Order) -> Self {
        sort(&mut items, order, 0);
        Self {
            items,
            index: 0,
            pass: 0,
        }
    }

    pub fn current(&self) -> Option<&Item> {
        self.items.get(self.index)
    }

    /// Move to the next item (wrapping); returns it.
    pub fn advance(&mut self, order: Order) -> Option<&Item> {
        if self.items.is_empty() {
            return None;
        }
        self.index += 1;
        if self.index >= self.items.len() {
            self.index = 0;
            self.pass += 1;
            if order == Order::Random {
                let last = self.items.last().map(|i| i.path.clone());
                sort(&mut self.items, order, self.pass);
                // Don't play the same file twice in a row across passes.
                if self.items.len() > 1 && self.items.first().map(|i| &i.path) == last.as_ref() {
                    self.items.swap(0, 1);
                }
            }
        }
        self.current()
    }

    /// Take a fresh scan of the folder (watch folder): keeps playing the
    /// current file where it now sits; new files join in order.
    pub fn refresh(&mut self, items: Vec<Item>, order: Order) {
        let current = self.current().map(|i| i.path.clone());
        let mut items = items;
        sort(&mut items, order, self.pass);
        self.index = current
            .and_then(|c| items.iter().position(|i| i.path == c))
            .unwrap_or(0)
            .min(items.len().saturating_sub(1));
        self.items = items;
    }

    /// Take a changed list while `playing` shows. If it's still listed, the
    /// index points at it, so the next [`advance`](Self::advance) follows the
    /// new order. If it was removed, the index points at the item that
    /// followed it (now in its place) and `false` comes back: the caller
    /// shows that item now, or calls [`step_back`](Self::step_back) first to let
    /// the removed file finish and continue with that item.
    pub fn refresh_playing(&mut self, items: Vec<Item>, order: Order, playing: Option<&Path>) -> bool {
        let old_pos = playing.and_then(|p| self.items.iter().position(|i| i.path == p));
        let mut items = items;
        sort(&mut items, order, self.pass);
        let found = playing.and_then(|p| items.iter().position(|i| i.path == p));
        self.items = items;
        match found {
            Some(i) => {
                self.index = i;
                true
            }
            None => {
                let at = old_pos.unwrap_or(self.index);
                self.index = if at < self.items.len() { at } else { 0 };
                playing.is_none()
            }
        }
    }

    /// Move to the previous item (wrapping, no reshuffle); returns it.
    pub fn step_back(&mut self) -> Option<&Item> {
        if self.items.is_empty() {
            return None;
        }
        self.index = self.index.checked_sub(1).unwrap_or(self.items.len() - 1);
        self.current()
    }

    /// Same files as `items` (paths only, any order)?
    pub fn same_files(&self, items: &[Item]) -> bool {
        let mut a: Vec<&Path> = self.items.iter().map(|i| i.path.as_path()).collect();
        let mut b: Vec<&Path> = items.iter().map(|i| i.path.as_path()).collect();
        a.sort();
        b.sort();
        a == b
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stack_items_keep_list_order() {
        let dir = std::env::temp_dir().join(format!("lavmfx-stack-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let files: Vec<PathBuf> = ["b.mp4", "a.mp4", "notes.txt"].iter().map(|n| dir.join(n)).collect();
        for f in &files {
            std::fs::write(f, b"x").unwrap();
        }
        let mut list = files.clone();
        list.push(dir.join("gone.mp4"));
        let mut items = items_of(&list, |p| p.extension().is_some_and(|e| e == "mp4"));
        let names = |v: &[Item]| v.iter().map(|i| name_of(&i.path)).collect::<Vec<_>>();
        assert_eq!(
            names(&items),
            ["b.mp4", "a.mp4"],
            "as listed; text and missing files left out"
        );
        sort(&mut items, Order::List, 7);
        assert_eq!(names(&items), ["b.mp4", "a.mp4"], "List keeps the order");
        assert_eq!(Order::from_option("List"), Order::List);
        let _ = std::fs::remove_dir_all(&dir);
    }
    use std::time::Duration;

    fn item(name: &str, secs: u64) -> Item {
        Item {
            path: PathBuf::from(name),
            modified: Some(SystemTime::UNIX_EPOCH + Duration::from_secs(secs)),
        }
    }

    fn names(items: &[Item]) -> Vec<String> {
        items.iter().map(|i| i.path.to_string_lossy().into_owned()).collect()
    }

    #[test]
    fn removing_the_playing_item_points_at_its_follower() {
        let mut p = Playlist::new(vec![item("a", 0), item("b", 0), item("c", 0)], Order::List);
        p.index = 0;
        // "a" playing, then removed: "b" (which followed it) is next, not "c".
        assert!(!p.refresh_playing(vec![item("b", 0), item("c", 0)], Order::List, Some(Path::new("a"))));
        assert_eq!(p.current().unwrap().path, PathBuf::from("b"));
        // The last item removed while playing: wraps to the first.
        let mut p = Playlist::new(vec![item("a", 0), item("b", 0)], Order::List);
        p.index = 1;
        assert!(!p.refresh_playing(vec![item("a", 0)], Order::List, Some(Path::new("b"))));
        assert_eq!(p.current().unwrap().path, PathBuf::from("a"));
    }

    #[test]
    fn reorder_keeps_the_playing_item_and_follows_the_new_order() {
        let mut p = Playlist::new(vec![item("a", 0), item("b", 0), item("c", 0)], Order::List);
        // The playlist already stepped to "b" (pre-opened) while "a" still shows.
        p.index = 1;
        let kept = p.refresh_playing(
            vec![item("c", 0), item("a", 0), item("b", 0)],
            Order::List,
            Some(Path::new("a")),
        );
        assert!(kept);
        assert_eq!(p.current().unwrap().path, PathBuf::from("a"));
        assert_eq!(p.advance(Order::List).unwrap().path, PathBuf::from("b"));
    }

    #[test]
    fn step_back_wraps() {
        let mut p = Playlist::new(vec![item("a", 0), item("b", 0)], Order::List);
        assert_eq!(p.step_back().unwrap().path, PathBuf::from("b"));
        assert_eq!(p.step_back().unwrap().path, PathBuf::from("a"));
        assert!(Playlist::default().step_back().is_none());
    }

    #[test]
    fn natural_name_order() {
        let mut v = vec![
            item("img10.png", 0),
            item("img2.png", 0),
            item("Img1.png", 0),
            item("a.mov", 0),
        ];
        sort(&mut v, Order::Name, 0);
        assert_eq!(names(&v), ["a.mov", "Img1.png", "img2.png", "img10.png"]);
        assert_eq!(natural_cmp("x007", "x7"), Ordering::Greater);
        assert_eq!(natural_cmp("x7", "x7"), Ordering::Equal);
        assert_eq!(natural_cmp("b", "a10"), Ordering::Greater);
    }

    #[test]
    fn date_and_random_order() {
        let mut v = vec![item("c", 30), item("a", 20), item("b", 10)];
        sort(&mut v, Order::Date, 0);
        assert_eq!(names(&v), ["b", "a", "c"]);
        let all: Vec<Item> = (0..20).map(|i| item(&format!("f{i}"), 0)).collect();
        let (mut x, mut y, mut z) = (all.clone(), all.clone(), all.clone());
        sort(&mut x, Order::Random, 1);
        sort(&mut y, Order::Random, 1);
        sort(&mut z, Order::Random, 2);
        assert_eq!(x, y, "same seed, same order");
        assert_ne!(x, z, "another seed, another order");
        assert_ne!(names(&x), names(&all), "shuffled");
        let mut sorted = names(&x);
        sorted.sort();
        let mut want = names(&all);
        want.sort();
        assert_eq!(sorted, want, "every file once");
    }

    #[test]
    fn scan_filters_and_skips() {
        let dir = std::env::temp_dir().join(format!("lavmfx-folder-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("sub")).unwrap();
        for f in ["b2.png", "b10.png", "a.mov", "notes.txt", ".hidden.png"] {
            std::fs::write(dir.join(f), b"x").unwrap();
        }
        std::fs::write(dir.join("sub/inner.png"), b"x").unwrap();
        // A linked file counts (Unix only: Windows links need rights).
        #[cfg(unix)]
        std::os::unix::fs::symlink(dir.join("a.mov"), dir.join("c-link.mov")).unwrap();
        let keep = |p: &Path| p.extension().is_some_and(|e| e == "png" || e == "mov");
        let items = scan(&dir, keep).unwrap();
        let got: Vec<_> = items
            .iter()
            .map(|i| i.path.file_name().unwrap().to_string_lossy().into_owned())
            .collect();
        #[cfg(unix)]
        assert_eq!(got, ["a.mov", "b2.png", "b10.png", "c-link.mov"]);
        #[cfg(not(unix))]
        assert_eq!(got, ["a.mov", "b2.png", "b10.png"]);
        assert!(items.iter().all(|i| i.modified.is_some()));
        assert!(scan(&dir.join("missing"), keep).is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn timing_and_playlist() {
        // An image: 4 beats at 120 BPM = 2 s; a video: its length.
        assert_eq!(item_secs(true, 0.04, 4.0, 120.0), 2.0);
        assert_eq!(item_secs(false, 7.5, 4.0, 120.0), 7.5);
        assert_eq!(item_secs(false, 0.0, 4.0, 120.0), 0.04);

        let mut pl = Playlist::new(vec![item("b", 0), item("a", 0), item("c", 0)], Order::Name);
        assert_eq!(pl.current().unwrap().path, PathBuf::from("a"));
        pl.advance(Order::Name);
        pl.advance(Order::Name);
        assert_eq!(pl.current().unwrap().path, PathBuf::from("c"));
        assert_eq!(pl.advance(Order::Name).unwrap().path, PathBuf::from("a"));
        assert_eq!(pl.pass, 1);
        assert!(Playlist::default().advance(Order::Name).is_none());

        // Random: a new pass reshuffles, never the same file twice in a row.
        let all: Vec<Item> = (0..6).map(|i| item(&format!("f{i}"), 0)).collect();
        let mut pl = Playlist::new(all, Order::Random);
        let mut prev = pl.current().unwrap().path.clone();
        for _ in 0..60 {
            let next = pl.advance(Order::Random).unwrap().path.clone();
            assert_ne!(next, prev);
            prev = next;
        }

        // Watch folder: a new file joins, the current one keeps playing.
        let mut pl = Playlist::new(vec![item("a", 0), item("c", 0)], Order::Name);
        pl.advance(Order::Name); // on "c"
        let fresh = vec![item("a", 0), item("b", 0), item("c", 0)];
        assert!(!pl.same_files(&fresh));
        pl.refresh(fresh.clone(), Order::Name);
        assert_eq!(pl.current().unwrap().path, PathBuf::from("c"));
        assert_eq!(pl.index, 2);
        assert!(pl.same_files(&fresh));
        // The current file was deleted: start over at the first.
        pl.refresh(vec![item("a", 0)], Order::Name);
        assert_eq!(pl.index, 0);
        pl.refresh(Vec::new(), Order::Name);
        assert!(pl.current().is_none());
    }

    #[test]
    fn params_and_settings() {
        let mut ids = IdGen::new();
        let mut p = params(&mut ids);
        assert_eq!(settings(Some(&p)), (Order::Name, DEFAULT_IMAGE_BEATS));
        if let Some(Param::Choice(c)) = p.get_mut(ORDER) {
            c.select_value("Random");
        }
        if let Some(Param::Range(r)) = p.get_mut(IMAGE_BEATS) {
            r.set(8.0);
        }
        assert_eq!(settings(Some(&p)), (Order::Random, 8.0));
        assert_eq!(settings(None), (Order::Name, DEFAULT_IMAGE_BEATS));
    }
}
