//! Remembers which photos are landscape, so they aren't downloaded again
//! just to be passed over (the tablet stands upright and portrait photos are
//! preferred).
//!
//! Stored as one `<source path>\t<file name>` line per landscape photo in
//! `rmjcd.landscape` next to the binary (or `$RMJCD_SHAPES`).

use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use crate::rclone::Source;

#[derive(Clone, Default)]
pub struct Shapes {
    inner: Arc<Mutex<Inner>>,
}

#[derive(Default)]
struct Inner {
    path: Option<PathBuf>,
    landscape: HashSet<String>,
}

fn key(src: &Source, name: &str) -> String {
    format!("{}\t{name}", src.path())
}

impl Shapes {
    /// Load the saved list (nothing is saved when `path` is `None`).
    pub fn load(path: Option<PathBuf>) -> Self {
        let landscape = path
            .as_ref()
            .and_then(|p| std::fs::read_to_string(p).ok())
            .map(|t| t.lines().map(str::to_string).collect())
            .unwrap_or_default();
        Self {
            inner: Arc::new(Mutex::new(Inner { path, landscape })),
        }
    }

    /// `rmjcd.landscape` next to the binary, or `$RMJCD_SHAPES`.
    pub fn default_path() -> Option<PathBuf> {
        std::env::var_os("RMJCD_SHAPES")
            .map(PathBuf::from)
            .or_else(|| {
                std::env::current_exe()
                    .ok()
                    .and_then(|p| p.parent().map(|d| d.join("rmjcd.landscape")))
            })
    }

    pub fn is_landscape(&self, src: &Source, name: &str) -> bool {
        self.inner
            .lock()
            .is_ok_and(|i| i.landscape.contains(&key(src, name)))
    }

    pub fn mark_landscape(&self, src: &Source, name: &str) {
        let Ok(mut i) = self.inner.lock() else { return };
        if !i.landscape.insert(key(src, name)) {
            return;
        }
        let Some(path) = i.path.clone() else { return };
        let mut lines: Vec<&str> = i.landscape.iter().map(String::as_str).collect();
        lines.sort_unstable();
        let text = lines.join("\n") + "\n";
        if let Err(e) = std::fs::write(&path, text) {
            crate::log!("WARNING could not save {}: {e}", path.display());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn remembers_per_source_and_across_loads() {
        let path = std::env::temp_dir().join(format!("rmjcd-shapes-{}", std::process::id()));
        let _ = std::fs::remove_file(&path);
        let a = Source {
            remote: "r".into(),
            folder: "a".into(),
        };
        let b = Source {
            remote: "r".into(),
            folder: "b".into(),
        };
        let s = Shapes::load(Some(path.clone()));
        assert!(!s.is_landscape(&a, "x.jpg"));
        s.mark_landscape(&a, "x.jpg");
        assert!(s.is_landscape(&a, "x.jpg"));
        assert!(!s.is_landscape(&b, "x.jpg"));
        let s = Shapes::load(Some(path.clone()));
        assert!(s.is_landscape(&a, "x.jpg"));
        std::fs::remove_file(&path).unwrap();
    }
}
