//! OBJ meshes of 3D object slices, loaded once per file and shared by the
//! output renderer and the Advanced Output editor. A file is read again when
//! its modification time changes (checked at most once a second), so an
//! object re-exported from a modelling app shows up on its own.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime};

use lavmfx_core::object3d::{Mesh3, parse_obj};

struct Entry {
    mesh: Result<Arc<Mesh3>, String>,
    modified: Option<SystemTime>,
    checked: Instant,
}

static CACHE: Mutex<Option<HashMap<String, Entry>>> = Mutex::new(None);

fn modified(path: &str) -> Option<SystemTime> {
    std::fs::metadata(path).and_then(|m| m.modified()).ok()
}

fn load(path: &str) -> Result<Arc<Mesh3>, String> {
    let text = std::fs::read_to_string(path).map_err(|e| e.to_string())?;
    let m = parse_obj(&text)?;
    log::info!(
        "3D object {path}: {} vertices, {} triangles",
        m.positions.len(),
        m.indices.len() / 3
    );
    Ok(Arc::new(m))
}

/// The mesh of an OBJ file, or why it can't be shown.
pub fn mesh(path: &str) -> Result<Arc<Mesh3>, String> {
    if path.is_empty() {
        return Err("no file".into());
    }
    let mut guard = CACHE.lock().unwrap_or_else(|e| e.into_inner());
    let cache = guard.get_or_insert_with(HashMap::new);
    let now = Instant::now();
    if let Some(e) = cache.get_mut(path) {
        if now.duration_since(e.checked) < Duration::from_secs(1) {
            return e.mesh.clone();
        }
        e.checked = now;
        let m = modified(path);
        if m == e.modified {
            return e.mesh.clone();
        }
    }
    let e = Entry {
        mesh: load(path),
        modified: modified(path),
        checked: now,
    };
    let mesh = e.mesh.clone();
    cache.insert(path.to_string(), e);
    mesh
}
