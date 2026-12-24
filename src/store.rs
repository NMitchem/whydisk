//! Saved scans, so questions after the first are instant and growth can be shown.

use crate::disk::{self, Disk, DockerPart};
use crate::scan::{self, Progress, Tree};
use crate::spare;
use crate::text::{base, home, short};
use serde::{Deserialize, Serialize};
use std::io::{Read, Write};
use std::os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt, PermissionsExt};
use std::path::Path;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

/// Folders and files smaller than this are counted in the folder above, not listed.
pub const LISTED: u64 = 20 << 20;
const KEEP: usize = 12;
const VERSION: u32 = 1;

#[derive(Serialize, Deserialize, Clone, Default)]
pub struct Snapshot {
    pub version: u32,
    /// Seconds since 1970.
    pub time: u64,
    pub seconds: f64,
    pub files: u64,
    pub size: u64,
    pub frees: u64,
    /// What copies made by cloning would add if each one took its full size.
    pub clones_saved: u64,
    /// What only a snapshot would keep after deleting.
    #[serde(default)]
    pub held: u64,
    /// What may be counted twice, in files that share part of their storage with an edited copy.
    #[serde(default)]
    pub partly: u64,
    /// Places that could not be read, so the folders around them are bigger than they look.
    pub unreadable: Vec<String>,
    pub disk: Disk,
    pub docker: Vec<DockerPart>,
    pub items: Vec<Item>,
}

#[derive(Serialize, Deserialize, Clone, Default)]
pub struct Item {
    pub path: String,
    pub size: u64,
    pub frees: u64,
    #[serde(default, skip_serializing_if = "is_false")]
    pub dir: bool,
    #[serde(default, skip_serializing_if = "is_false")]
    pub repo: bool,
    #[serde(default, skip_serializing_if = "is_zero")]
    pub marks: u16,
    /// A better name than the folder's, such as a simulator's.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
}

fn is_zero(n: &u16) -> bool {
    *n == 0
}

fn is_false(b: &bool) -> bool {
    !b
}

pub fn take(progress: &Progress) -> Result<Snapshot, String> {
    let begun = std::time::Instant::now();
    let threads = std::thread::available_parallelism().map_or(4, |n| n.get()).min(8);
    let before = disk::read()?; // first, so that a Mac where this fails says so at once
    let tree = scan::scan(Path::new(disk::DATA), LISTED, threads, !before.snapshots.is_empty(), progress).map_err(|e| format!("cannot read {}: {e}", disk::DATA))?;
    let disk = disk::read().unwrap_or(before); // again right after the scan, so the two agree
    let mut s = from_tree(&tree);
    s.disk = disk;
    s.docker = disk::docker();
    s.time = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs());
    s.seconds = begun.elapsed().as_secs_f64();
    Ok(s)
}

pub fn from_tree(tree: &Tree) -> Snapshot {
    let path = |id: u32| scan::path_of(&tree.dirs, id).to_string_lossy().into_owned();
    let mut items: Vec<Item> = Vec::new();
    for (i, d) in tree.dirs.iter().enumerate().filter(|(i, d)| *i == 0 || d.size >= LISTED) {
        let path = path(i as u32);
        let label = simulator_name(&path);
        let marks = if d.marks & spare::TAG != 0 && !spare::labelled(&path) { d.marks & !spare::TAG } else { d.marks };
        items.push(Item { path, size: d.size, frees: d.frees, dir: true, repo: d.marks & spare::GIT != 0, marks, label });
    }
    for b in &tree.big {
        let dir = path(b.dir);
        let path = format!("{}/{}", dir.trim_end_matches('/'), b.name.to_string_lossy());
        items.push(Item { path, size: b.size, frees: b.frees, ..Default::default() });
    }
    items.sort_by(|a, b| a.path.cmp(&b.path));
    let mut unreadable: Vec<String> = tree.unreadable.iter().map(|&i| path(i)).collect();
    unreadable.extend(tree.failed.iter().map(|(dir, name)| format!("{}/{}", path(*dir).trim_end_matches('/'), name.to_string_lossy())));
    unreadable.sort();
    unreadable.dedup();
    let root = &tree.dirs[0];
    Snapshot { version: VERSION, files: root.files, size: root.size, frees: root.frees, clones_saved: tree.clones_saved, held: tree.held, partly: tree.partly, unreadable, items, ..Default::default() }
}

fn simulator_name(path: &str) -> Option<String> {
    if !path.contains("/CoreSimulator/Devices/") || base(path).len() != 36 {
        return None;
    }
    let name = disk::plist_value("name", &std::fs::read(format!("{path}/device.plist")).ok()?, Duration::from_secs(5))?;
    (!name.is_empty()).then(|| format!("Simulator: {name}"))
}

pub fn folder() -> String {
    format!("{}/Library/Application Support/whydisk", home())
}

fn list(dir: &str) -> Vec<String> {
    let found = std::fs::read_dir(dir);
    if let Err(e) = &found {
        if e.kind() != std::io::ErrorKind::NotFound {
            eprintln!("whydisk: can't read the saved scans in {}: {e}", short(dir));
        }
    }
    let mut names: Vec<String> = found
        .map(|d| d.flatten().filter_map(|e| e.file_name().into_string().ok()).filter(|n| n.starts_with("scan-") && n.ends_with(".json.gz")).collect())
        .unwrap_or_default();
    names.sort();
    names
}

/// The newest scans that can be read, newest first. A damaged one is skipped, not fatal.
pub fn recent(dir: &str, n: usize) -> Vec<Snapshot> {
    let mut out = Vec::new();
    for name in list(dir).iter().rev() {
        if out.len() == n {
            break;
        }
        match load(&format!("{dir}/{name}")) {
            Ok(s) => out.push(s),
            Err(e) => eprintln!("whydisk: skipping a scan that can't be read ({name}: {e})"),
        }
    }
    out
}

fn load(path: &str) -> Result<Snapshot, String> {
    let mut text = Vec::new();
    let file = std::fs::File::open(path).map_err(|e| e.to_string())?;
    flate2::read::GzDecoder::new(file).read_to_end(&mut text).map_err(|e| e.to_string())?;
    let s: Snapshot = serde_json::from_slice(&text).map_err(|e| e.to_string())?;
    if s.version != VERSION {
        return Err(format!("made by another version of whydisk (format {})", s.version));
    }
    Ok(s)
}

/// With sudo, HOME is still the user's own, and root's files there would lock them out of their scans.
fn person_behind_sudo() -> Option<(u32, u32)> {
    let id = |k: &str| std::env::var(k).ok()?.parse::<u32>().ok();
    let (user, group) = (id("SUDO_UID")?, id("SUDO_GID")?);
    let theirs = std::fs::metadata(home()).is_ok_and(|m| m.uid() == user);
    (unsafe { libc::geteuid() } == 0 && theirs).then_some((user, group))
}

/// Keep a scan. It lists your folders, so only you can read it. It is written under another name
/// first: a full disk is exactly when people run this, and half a file must never look like a scan.
pub fn save(dir: &str, s: &Snapshot) -> std::io::Result<()> {
    std::fs::DirBuilder::new().recursive(true).mode(0o700).create(dir)?;
    std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700))?;
    let owner = person_behind_sudo();
    if let Some((user, group)) = owner {
        std::os::unix::fs::chown(dir, Some(user), Some(group))?;
    }
    let name = format!("{dir}/scan-{:012}.json.gz", s.time);
    let part = format!("{name}.{}.part", std::process::id());
    let write = || -> std::io::Result<()> {
        let file = std::fs::OpenOptions::new().write(true).create(true).truncate(true).mode(0o600).open(&part)?;
        let mut gz = flate2::write::GzEncoder::new(file, flate2::Compression::default());
        gz.write_all(&serde_json::to_vec(s)?)?;
        gz.finish()?.sync_all()?;
        if let Some((user, group)) = owner {
            std::os::unix::fs::chown(&part, Some(user), Some(group))?;
        }
        std::fs::rename(&part, &name)
    };
    write().inspect_err(|_| drop(std::fs::remove_file(&part)))?;
    let names = list(dir);
    for old in &names[..names.len().saturating_sub(KEEP)] {
        let _ = std::fs::remove_file(format!("{dir}/{old}"));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scans_survive_damage_and_stay_private() {
        let dir = std::env::temp_dir().join(format!("whydisk-store-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let d = dir.to_str().unwrap();
        for t in 1..=15 {
            save(d, &Snapshot { version: VERSION, time: t, ..Default::default() }).unwrap();
        }
        assert_eq!(list(d).len(), KEEP);
        assert_eq!(std::fs::metadata(&dir).unwrap().permissions().mode() & 0o777, 0o700);
        assert_eq!(std::fs::metadata(dir.join("scan-000000000015.json.gz")).unwrap().permissions().mode() & 0o777, 0o600);
        std::fs::write(dir.join("scan-000000000099.json.gz"), b"\x1f\x8bnot really").unwrap();
        save(d, &Snapshot { version: 99, time: 98, ..Default::default() }).unwrap();
        assert_eq!(recent(d, 2).iter().map(|s| s.time).collect::<Vec<_>>(), [15, 14]);
        std::fs::remove_dir_all(&dir).unwrap();
        std::fs::write(&dir, b"a file where the folder should be").unwrap();
        assert!(save(d, &Snapshot::default()).is_err());
        std::fs::remove_file(&dir).unwrap();
    }
}
