//! Settings changed from the popup (source, photo interval), saved across restarts.
//!
//! Stored as `key=value` lines in `rmjcd.state` next to the binary (or
//! `$RMJCD_STATE`). Saved values override the `.env` defaults.

use std::path::PathBuf;

use crate::rclone::Source;

#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct State {
    pub remote: Option<String>,
    pub folder: Option<String>,
    pub interval_minutes: Option<u32>,
}

impl State {
    pub fn parse(text: &str) -> Self {
        let mut s = Self::default();
        for line in text.lines() {
            let Some((k, v)) = line.split_once('=') else {
                continue;
            };
            match k.trim() {
                "remote" => s.remote = Some(v.to_string()),
                "folder" => s.folder = Some(v.to_string()),
                "interval_minutes" => s.interval_minutes = v.trim().parse().ok(),
                _ => {}
            }
        }
        s
    }

    pub fn serialize(&self) -> String {
        let mut out = String::new();
        if let Some(r) = &self.remote {
            out += &format!("remote={r}\n");
        }
        if let Some(f) = &self.folder {
            out += &format!("folder={f}\n");
        }
        if let Some(m) = self.interval_minutes {
            out += &format!("interval_minutes={m}\n");
        }
        out
    }

    pub fn from_settings(src: &Source, interval_minutes: u32) -> Self {
        Self {
            remote: Some(src.remote.clone()),
            folder: Some(src.folder.clone()),
            interval_minutes: Some(interval_minutes),
        }
    }
}

pub fn path() -> PathBuf {
    if let Some(p) = std::env::var_os("RMJCD_STATE") {
        return p.into();
    }
    std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(|d| d.join("rmjcd.state")))
        .unwrap_or_else(|| PathBuf::from("rmjcd.state"))
}

pub fn load() -> State {
    std::fs::read_to_string(path())
        .map(|t| State::parse(&t))
        .unwrap_or_default()
}

pub fn save(state: &State) {
    let p = path();
    if let Err(e) = std::fs::write(&p, state.serialize()) {
        crate::log!("WARNING could not save settings to {}: {e}", p.display());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trip() {
        let s = State::from_settings(
            &Source {
                remote: "jotta,mountpoint=Archive".into(),
                folder: "Photos/2023 Summer".into(),
            },
            15,
        );
        assert_eq!(State::parse(&s.serialize()), s);
    }

    #[test]
    fn ignores_junk() {
        let s = State::parse("nonsense\ninterval_minutes=abc\nfolder=\n");
        assert_eq!(s.interval_minutes, None);
        assert_eq!(s.folder.as_deref(), Some(""));
    }
}
