//! Image sources via `rclone` subprocess calls.
//!
//! Any provider rclone supports (Jottacloud, Google Drive, OneDrive, …) works:
//! credentials live in rclone's own config, set up once with `rclone config`.

use std::io;
use std::os::unix::process::ExitStatusExt;
use std::path::{Path, PathBuf};
use std::process::Command;

const IMAGE_EXTENSIONS: &[&str] = &["jpg", "jpeg", "png", "gif", "bmp", "webp"];

/// Jottacloud keeps files in separate mountpoints; offer each as its own source.
const JOTTA_MOUNTPOINTS: &[&str] = &["Archive", "Sync", "Shared"];

/// Where images come from: an rclone remote (optionally with connection-string
/// overrides such as `jotta,mountpoint=Archive`) and a folder inside it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Source {
    pub remote: String,
    pub folder: String,
}

impl Source {
    /// `remote:folder`, the rclone path.
    pub fn path(&self) -> String {
        join(&self.remote, &self.folder)
    }

    /// Short human-readable form, e.g. `jotta (Archive): Remarkable`.
    pub fn label(&self) -> String {
        let folder = if self.folder.is_empty() {
            "/"
        } else {
            &self.folder
        };
        format!("{}: {folder}", remote_label(&self.remote))
    }
}

/// `jotta,mountpoint=Archive` → `jotta (Archive)`; other overrides are kept as-is.
pub fn remote_label(remote: &str) -> String {
    match remote.split_once(",mountpoint=") {
        Some((name, mp)) if !mp.contains(',') => format!("{name} ({mp})"),
        _ => remote.to_string(),
    }
}

pub fn join(remote: &str, folder: &str) -> String {
    format!("{remote}:{folder}")
}

/// Parent of a folder path inside a remote; `None` at the root.
pub fn parent(folder: &str) -> Option<String> {
    let f = folder.trim_end_matches('/');
    if f.is_empty() {
        return None;
    }
    Some(
        f.rsplit_once('/')
            .map_or(String::new(), |(p, _)| p.to_string()),
    )
}

pub fn child(folder: &str, name: &str) -> String {
    let name = name.trim_end_matches('/');
    let f = folder.trim_end_matches('/');
    if f.is_empty() {
        name.to_string()
    } else {
        format!("{f}/{name}")
    }
}

pub fn is_image(name: &str) -> bool {
    Path::new(name)
        .extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| IMAGE_EXTENSIONS.contains(&e.to_ascii_lowercase().as_str()))
}

/// Keep only image file names from `rclone lsf` output.
pub fn filter_images(lsf_output: &str) -> Vec<String> {
    lsf_output
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty() && is_image(l))
        .map(String::from)
        .collect()
}

/// Directory names (without trailing `/`) from `rclone lsf --dirs-only`, sorted.
pub fn parse_dirs(lsf_output: &str) -> Vec<String> {
    let mut dirs: Vec<String> = lsf_output
        .lines()
        .map(|l| l.trim().trim_end_matches('/'))
        .filter(|l| !l.is_empty())
        .map(String::from)
        .collect();
    dirs.sort_by_key(|d| d.to_lowercase());
    dirs
}

/// Selectable remotes from `rclone listremotes --long` (`name:   type` lines).
/// Jottacloud remotes are expanded into one entry per mountpoint.
pub fn parse_remotes(output: &str) -> Vec<String> {
    let mut out = Vec::new();
    for line in output.lines() {
        let mut parts = line.split_whitespace();
        let Some(name) = parts.next().and_then(|n| n.strip_suffix(':')) else {
            continue;
        };
        if parts.next() == Some("jottacloud") {
            out.extend(
                JOTTA_MOUNTPOINTS
                    .iter()
                    .map(|mp| format!("{name},mountpoint={mp}")),
            );
        } else {
            out.push(name.to_string());
        }
    }
    out
}

/// The rclone binary: `$RCLONE_BIN` if set, else `~/bin/rclone` if it exists
/// (where a login shell on the reMarkable finds it first), else `rclone` from
/// `$PATH`. AppLoad apps don't get the login shell's PATH.
fn rclone_program() -> std::ffi::OsString {
    if let Some(p) = std::env::var_os("RCLONE_BIN") {
        return p;
    }
    std::env::var_os("HOME")
        .map(|h| Path::new(&h).join("bin/rclone"))
        .filter(|p| p.is_file())
        .map_or_else(|| "rclone".into(), |p| p.into_os_string())
}

/// Which rclone will be used, for the startup log.
pub fn describe_binary() -> String {
    which(&rclone_program()).display().to_string()
}

/// Fail fast when the network is down (e.g. Wi-Fi still reconnecting after
/// a suspend) instead of rclone's default of retrying for minutes; the app
/// retries on its own.
const NETWORK_FLAGS: &[&str] = &[
    "--contimeout",
    "15s",
    "--timeout",
    "30s",
    "--retries",
    "2",
    "--low-level-retries",
    "3",
];

fn rclone() -> Command {
    let mut cmd = Command::new(rclone_program());
    cmd.args(NETWORK_FLAGS);
    cmd
}

/// The binary `prog` resolves to on `$PATH`, for error messages.
fn which(prog: &std::ffi::OsStr) -> PathBuf {
    let p = Path::new(prog);
    if p.components().count() > 1 {
        return p.to_path_buf();
    }
    std::env::var_os("PATH")
        .and_then(|path| {
            std::env::split_paths(&path)
                .map(|d| d.join(p))
                .find(|c| c.is_file())
        })
        .unwrap_or_else(|| p.to_path_buf())
}

fn run(cmd: &mut Command) -> io::Result<String> {
    let out = cmd.output().map_err(|e| {
        if e.kind() == io::ErrorKind::NotFound {
            io::Error::new(e.kind(), "rclone is not installed")
        } else {
            e
        }
    })?;
    if !out.status.success() {
        let err = String::from_utf8_lossy(&out.stderr);
        crate::log!("{cmd:?} failed ({}):\n{}", out.status, err.trim());
        let msg = match out.status.signal() {
            // A crash with no output means the binary itself is broken (e.g.
            // built for the wrong CPU), not a network or config problem.
            Some(sig) => {
                let bin = which(cmd.get_program());
                crate::log!(
                    "{} crashed on startup; set RCLONE_BIN to a working rclone",
                    bin.display()
                );
                format!("rclone crashed (signal {sig}):\n{}", bin.display())
            }
            None => format!("rclone failed: {}", error_summary(&err)),
        };
        return Err(io::Error::other(msg));
    }
    Ok(String::from_utf8_lossy(&out.stdout).into_owned())
}

/// The useful part of rclone's stderr: the last non-empty line, without the
/// `2026/11/28 18:00:00 CRITICAL: ` / `ERROR : ` prefix.
pub fn error_summary(stderr: &str) -> String {
    let line = stderr
        .lines()
        .map(str::trim)
        .rfind(|l| !l.is_empty())
        .unwrap_or("unknown error");
    let mut rest = line;
    // Drop a leading "YYYY/MM/DD HH:MM:SS " timestamp.
    if rest.len() > 20 && rest.as_bytes()[4] == b'/' && rest.as_bytes()[13] == b':' {
        rest = &rest[20..];
    }
    for level in ["CRITICAL:", "ERROR :", "ERROR:", "NOTICE:", "Failed to"] {
        if let Some(r) = rest.strip_prefix(level) {
            rest = if level == "Failed to" { rest } else { r };
            break;
        }
    }
    rest.trim().to_string()
}

pub fn list_remotes() -> io::Result<Vec<String>> {
    Ok(parse_remotes(&run(
        rclone().args(["listremotes", "--long"])
    )?))
}

pub fn list_dirs(remote: &str, folder: &str) -> io::Result<Vec<String>> {
    let out = run(rclone().args(["lsf", "--dirs-only", &join(remote, folder)]))?;
    Ok(parse_dirs(&out))
}

/// Image file names in the source folder (top level only).
pub fn list_images(src: &Source) -> io::Result<Vec<String>> {
    let out = run(rclone().args(["lsf", "--files-only", &src.path()]))?;
    Ok(filter_images(&out))
}

/// Download `filename` from the source into `dest_dir`; returns the local path.
pub fn download_image(src: &Source, filename: &str, dest_dir: &Path) -> io::Result<PathBuf> {
    std::fs::create_dir_all(dest_dir)?;
    let from = format!("{}/{}", src.path().trim_end_matches('/'), filename);
    run(rclone().arg("copy").arg(&from).arg(dest_dir))?;
    Ok(dest_dir.join(filename))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn filters_by_extension_case_insensitive() {
        let out = "a.jpg\nB.PNG\nnotes.txt\nsub/\n\n c.webp \nd.heic\ne.JPEG\n";
        assert_eq!(
            filter_images(out),
            vec!["a.jpg", "B.PNG", "c.webp", "e.JPEG"]
        );
        assert!(filter_images("").is_empty());
    }

    #[test]
    fn parses_remotes_and_expands_jotta() {
        let out = "jotta:   jottacloud\ngdrive:  drive\n\nphotos: local\n";
        assert_eq!(
            parse_remotes(out),
            vec![
                "jotta,mountpoint=Archive",
                "jotta,mountpoint=Sync",
                "jotta,mountpoint=Shared",
                "gdrive",
                "photos",
            ]
        );
    }

    #[test]
    fn parses_dirs_sorted() {
        assert_eq!(parse_dirs("b/\nA/\n\nc d/\n"), vec!["A", "b", "c d"]);
    }
    #[test]
    fn labels() {
        assert_eq!(remote_label("jotta,mountpoint=Archive"), "jotta (Archive)");
        assert_eq!(remote_label("gdrive"), "gdrive");
        let s = Source {
            remote: "jotta,mountpoint=Archive".into(),
            folder: "Remarkable".into(),
        };
        assert_eq!(s.path(), "jotta,mountpoint=Archive:Remarkable");
        assert_eq!(s.label(), "jotta (Archive): Remarkable");
    }

    #[test]
    fn crash_names_the_binary() {
        // A fake rclone that segfaults on startup, like a wrong-CPU build.
        let dir = std::env::temp_dir().join(format!("rmjcd-fake-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let fake = dir.join("rclone");
        std::fs::write(&fake, "#!/bin/sh\nkill -SEGV $$\n").unwrap();
        std::fs::set_permissions(&fake, std::os::unix::fs::PermissionsExt::from_mode(0o755))
            .unwrap();
        let err = run(&mut Command::new(&fake)).unwrap_err().to_string();
        assert!(err.contains("crashed (signal 11)"), "{err}");
        assert!(err.contains(&fake.display().to_string()), "{err}");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn error_summaries() {
        let e = "2026/11/28 18:00:00 CRITICAL: Failed to create file system for \"jotta:\": didn't find section in config file\n";
        assert_eq!(
            error_summary(e),
            "Failed to create file system for \"jotta:\": didn't find section in config file"
        );
        assert_eq!(error_summary("x\n\nERROR : boom\n"), "boom");
        assert_eq!(error_summary(""), "unknown error");
    }

    #[test]
    fn folder_navigation() {
        assert_eq!(parent(""), None);
        assert_eq!(parent("A").as_deref(), Some(""));
        assert_eq!(parent("A/B/").as_deref(), Some("A"));
        assert_eq!(child("", "A/"), "A");
        assert_eq!(child("A", "B"), "A/B");
    }
}
