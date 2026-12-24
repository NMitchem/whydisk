//! What could go. Three sources, none of them guesses: folders that their own tool labels as a cache
//! (CACHEDIR.TAG, https://bford.info/cachedir), build output beside the file that makes it, and a few
//! places whose owner documents what they are for. whydisk only lists them.

use crate::groups::{Rules, CODE, FILES};
use crate::report::{docker_part, Map};
use crate::store::Snapshot;
use crate::text::{base, home, short, GB};
use serde_json::{json, Value};
use std::fmt::Write;

// What a folder has in it. The scanner sets these.
pub const GIT: u16 = 1;
pub const TAG: u16 = 2;
pub const NODE: u16 = 4;
pub const RUST: u16 = 8;
pub const PODS: u16 = 16;
pub const SWIFT: u16 = 32;
pub const FLUTTER: u16 = 64;
pub const GRADLE: u16 = 128;

pub fn mark(name: &[u8]) -> u16 {
    match name {
        b".git" => GIT,
        b"CACHEDIR.TAG" => TAG,
        b"package.json" => NODE,
        b"Cargo.toml" => RUST,
        b"Podfile" => PODS,
        b"Package.swift" => SWIFT,
        b"pubspec.yaml" => FLUTTER,
        b"build.gradle" | b"build.gradle.kts" | b"settings.gradle" | b"settings.gradle.kts" => GRADLE,
        _ => 0,
    }
}

/// The label only counts if it starts with the 43 bytes the standard asks for, in a real file.
pub fn labelled(dir: &str) -> bool {
    use std::io::Read;
    let path = format!("{dir}/CACHEDIR.TAG");
    let mut head = [0u8; 43];
    std::fs::symlink_metadata(&path).is_ok_and(|m| m.is_file())
        && std::fs::File::open(&path).and_then(|mut f| f.read_exact(&mut head)).is_ok()
        && &head == b"Signature: 8a477f597d28d172789f06886806bc55"
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Kind {
    /// A tool makes it again.
    Rebuilt,
    /// Slow to replace, or perhaps the only copy.
    LookFirst,
}
use Kind::{LookFirst, Rebuilt};

pub struct Spare {
    pub path: String,
    pub kind: Kind,
    pub what: &'static str,
    /// Its own name, such as a simulator's.
    pub label: Option<String>,
    pub frees: u64,
    /// What losing it costs.
    pub cost: &'static str,
    /// The owner's own way to clear it, if there is one.
    pub how: &'static str,
}

type Rule = (&'static str, Kind, &'static str, &'static str, &'static str);

/// path, kind, what, cost, how. "/*" at the end means each thing inside. The first match wins.
const PLACES: &[Rule] = &[
    ("~/.Trash", LookFirst, "Trash", "Gone for good.", "empty it in Finder"),
    ("~/.ollama/models", LookFirst, "Ollama models", "A long download. Models you made yourself can't be downloaded.", "ollama rm NAME"),
    ("~/.lmstudio/models", LookFirst, "LM Studio models", "A long download.", "delete them in LM Studio"),
    ("~/.cache/huggingface", LookFirst, "Hugging Face models and datasets", "A long download, if they are still offered.", "hf cache rm NAME"),
    ("~/Library/Developer/CoreSimulator/Devices/*", LookFirst, "Your simulators", "The apps and data on them go too.", "xcrun simctl delete ID"),
    ("/System/Library/AssetsV2/com_apple_MobileAsset_iOSSimulatorRuntime", LookFirst, "iOS simulator runtimes", "A long download in Xcode.", "xcrun simctl runtime delete ID"),
    ("/System/Library/AssetsV2/com_apple_MobileAsset_watchOSSimulatorRuntime", LookFirst, "watchOS simulator runtimes", "A long download in Xcode.", "xcrun simctl runtime delete ID"),
    ("/System/Library/AssetsV2/com_apple_MobileAsset_appleTVOSSimulatorRuntime", LookFirst, "tvOS simulator runtimes", "A long download in Xcode.", "xcrun simctl runtime delete ID"),
    ("/System/Library/AssetsV2/com_apple_MobileAsset_xrOSSimulatorRuntime", LookFirst, "visionOS simulator runtimes", "A long download in Xcode.", "xcrun simctl runtime delete ID"),
    ("~/Library/Developer/Xcode/Archives", LookFirst, "App archives", "You need them to read crash reports of versions you shipped.", "delete them in Xcode's Organizer"),
    ("~/Library/Developer/Xcode/iOS DeviceSupport", LookFirst, "Device support files", "Copied again only when a device with that iOS version is connected.", ""),
    ("~/Library/Application Support/MobileSync/Backup", LookFirst, "iPhone and iPad backups", "May be the only backup of a device.", "Finder > the device > Manage Backups"),
    ("/private/tmp/claude-*", LookFirst, "Claude Code scratch", "A running session may be using it.", ""),
    ("~/Library/Developer/Xcode/DerivedData", Rebuilt, "Xcode build output", "The next build of each app starts over.", ""),
    ("~/Library/Caches/Homebrew", Rebuilt, "Homebrew downloads", "Downloaded again when needed.", "brew cleanup --prune=all"),
    ("~/Library/Caches/pip", Rebuilt, "pip downloads", "Downloaded again when needed.", "pip cache purge"),
    ("~/Library/Caches/go-build", Rebuilt, "Go build cache", "The next build starts over.", "go clean -cache"),
    ("~/Library/Caches/JetBrains", LookFirst, "JetBrains caches", "They include Local History, perhaps the only copy of recent edits.", "File > Invalidate Caches in the editor"),
    ("~/Library/Caches/pypoetry", LookFirst, "Poetry downloads and environments", "Each project needs poetry install again.", ""),
    ("~/Library/Caches/*", LookFirst, "App caches", "Most apps make theirs again. A few keep more than a cache here.", "quit the app first"),
    ("~/go/pkg/mod", Rebuilt, "Go modules", "Downloaded again when needed.", "go clean -modcache"),
    ("~/.npm/_cacache", Rebuilt, "npm downloads", "Downloaded again when needed.", "npm cache clean --force"),
    ("~/.cache/uv", Rebuilt, "uv downloads", "Downloaded again when needed.", "uv cache clean"),
    ("~/.gradle/caches", Rebuilt, "Gradle downloads", "Downloaded again when needed.", ""),
    ("~/.cargo/registry", Rebuilt, "Rust crate downloads", "Downloaded again when needed.", ""),
];

/// folder name, what must be beside it, what, cost, how
const PROJECT: &[(&str, u16, &str, &str, &str)] = &[
    ("node_modules", NODE, "Installed Node.js packages", "Installed again from the project's lock file, if it has one.", ""),
    (".next", NODE, "Next.js build output", "The next build starts over.", ""),
    ("target", RUST, "Rust build output", "The next build starts over.", "cargo clean"),
    ("Pods", PODS, "CocoaPods packages", "Installed again by pod install.", ""),
    (".build", SWIFT, "Swift build output", "The next build starts over.", "swift package clean"),
    ("build", FLUTTER, "Flutter build output", "The next build starts over.", "flutter clean"),
    (".dart_tool", FLUTTER, "Flutter build output", "The next build starts over.", "flutter clean"),
    ("build", GRADLE, "Gradle build output", "The next build starts over.", ""),
    (".gradle", GRADLE, "Gradle project cache", "The next build starts over.", ""),
];

fn place(home: &str, path: &str) -> Option<&'static Rule> {
    PLACES.iter().find(|(p, ..)| {
        let p = p.replacen('~', home, 1);
        match (p.strip_suffix("/*"), p.strip_suffix('*')) {
            (Some(dir), _) => path.strip_prefix(dir).and_then(|r| r.strip_prefix('/')).is_some_and(|r| !r.contains('/')),
            (None, Some(start)) => path.strip_prefix(start).is_some_and(|r| !r.contains('/')),
            _ => path == p,
        }
    })
}

pub struct Spares {
    /// Biggest first within each kind.
    pub list: Vec<Spare>,
    /// What was left out because the settings file says to keep it.
    pub kept: u64,
    /// Settings to keep something that isn't there.
    pub not_found: Vec<String>,
}

impl Spares {
    pub fn total(&self, kind: Kind) -> u64 {
        self.list.iter().filter(|s| s.kind == kind).map(|s| s.frees).sum()
    }
}

pub fn find(s: &Snapshot, m: &Map, rules: &Rules) -> Spares {
    let home = home();
    let paths: Vec<&str> = m.entries.iter().map(|e| e.path.as_str()).collect();
    let mut out = Spares { list: vec![], kept: 0, not_found: rules.keeps_nothing(&paths).into_iter().map(String::from).collect() };
    let mut todo: Vec<(usize, bool)> = vec![(0, false)];
    while let Some((i, inside_kept)) = todo.pop() {
        let e = &m.entries[i];
        let kept = inside_kept || rules.keeps(&e.path);
        let beside = e.up.map_or(0, |u| m.entries[u].marks);
        let yours = [CODE, FILES].contains(&m.parts[e.part].group);
        let name = base(&e.path);
        let found = if let Some((_, kind, what, cost, how)) = place(&home, &e.path) {
            Some((*kind, *what, *cost, *how))
        } else if let Some((.., what, cost, how)) = PROJECT.iter().find(|r| yours && e.dir && r.0 == name && beside & r.1 != 0) {
            Some((Rebuilt, *what, *cost, *how))
        } else if yours && e.marks & TAG != 0 {
            // Only in your own folders: uv also labels the commands it installs, and nothing brings those back.
            // Anyone can add the label, to keep AI models out of backups for example, so only names that belong to
            // a known tool are taken at their word.
            Some(match name {
                "target" => (Rebuilt, "Rust build output", "The next build starts over.", "cargo clean"),
                ".venv" | "venv" => (Rebuilt, "Python environment", "Set up again from the project's list of packages.", ""),
                ".pytest_cache" | ".mypy_cache" | ".ruff_cache" => (Rebuilt, "Python tool caches", "Made again when needed.", ""),
                _ => (LookFirst, "Folders labelled as a cache", "The label says it can be made again. It may still be a long download.", ""),
            })
        } else {
            None
        };
        match found {
            Some(_) if kept => out.kept += e.frees,
            // Something inside must stay, or it is a repository: offer the rest piece by piece.
            Some((kind, what, cost, how)) if !rules.keeps_inside(&e.path) && e.marks & GIT == 0 => {
                if e.frees >= crate::store::LISTED {
                    out.list.push(Spare { path: e.path.clone(), kind, what, label: (e.name != crate::text::clean(name)).then(|| e.name.clone()), frees: e.frees, cost, how });
                }
            }
            _ => todo.extend(e.kids.iter().map(|&k| (k, kept))),
        }
    }
    let docker = docker_part(s, m);
    let stays = docker.iter().flat_map(|&p| &m.parts[p].roots).map(|&r| &m.entries[r].path).any(|p| rules.keeps(p) || rules.keeps_inside(p));
    for d in s.docker.iter().filter(|d| docker.is_some() && d.unused >= crate::store::LISTED) {
        let (kind, what, cost, how) = match d.kind.as_str() {
            "Build Cache" => (Rebuilt, "Docker build cache", "The next image build starts over.", "docker builder prune"),
            "Images" => (LookFirst, "Docker images no container uses", "Pulled or built again. One built only here may be the only copy.", "docker image rm NAME"),
            "Local Volumes" => (LookFirst, "Docker volumes no container uses", "May hold the only copy of a database.", "docker volume rm NAME"),
            _ => continue,
        };
        if stays {
            out.kept += d.unused;
        } else {
            out.list.push(Spare { path: String::new(), kind, what, label: None, frees: d.unused, cost, how });
        }
    }
    out.list.sort_by(|a, b| (a.kind == LookFirst).cmp(&(b.kind == LookFirst)).then(b.frees.cmp(&a.frees)).then_with(|| a.path.cmp(&b.path)));
    out
}

pub fn as_json(s: &Snapshot, sp: &Spares) -> Value {
    json!({
        "scanned": crate::report::when(s.time), "units": "bytes", "snapshots": s.disk.snapshots, "kept_by_your_settings": sp.kept, "keep_not_found": sp.not_found,
        "items": sp.list.iter().map(|c| json!({
            "path": (!c.path.is_empty()).then_some(&c.path), "kind": if c.kind == Rebuilt { "made_again_by_a_tool" } else { "look_first" },
            "what": c.what, "name": c.label, "frees": c.frees, "cost": c.cost, "how": (!c.how.is_empty()).then_some(c.how) })).collect::<Vec<_>>(),
    })
}

/// Alike things together, `n` of each, so that forty build folders read as one habit.
pub fn as_text(s: &Snapshot, sp: &Spares, n: usize) -> String {
    let g = |b: u64| b as f64 / GB;
    let mut o = format!("What could go, from the scan at {}. whydisk deletes nothing.\nCheck that nothing is using a folder before you remove it.\n", crate::report::when(s.time));
    for (kind, title) in [(Rebuilt, "MADE AGAIN BY A TOOL"), (LookFirst, "LOOK FIRST: slow to replace, or maybe the only copy")] {
        let mut alike: Vec<(&str, Vec<&Spare>)> = vec![];
        for c in sp.list.iter().filter(|c| c.kind == kind) {
            match alike.iter_mut().find(|a| a.0 == c.what) {
                Some(a) => a.1.push(c),
                None => alike.push((c.what, vec![c])),
            }
        }
        let sum = |v: &[&Spare]| v.iter().map(|c| c.frees).sum::<u64>();
        alike.sort_by_key(|a| std::cmp::Reverse(sum(&a.1)));
        let _ = writeln!(o, "\n{:6.1}  {title}", g(sp.total(kind)));
        for (what, items) in &alike {
            let how = if items[0].how.is_empty() { String::new() } else { format!("  [{}]", items[0].how) };
            let _ = writeln!(o, "\n{:6.1}    {what}. {}{how}", g(sum(items)), items[0].cost);
            for c in items.iter().take(n).filter(|c| !c.path.is_empty()) {
                let label = c.label.as_ref().map_or(String::new(), |l| format!("   ({l})"));
                let _ = writeln!(o, "{:6.1}      {}{label}", g(c.frees), short(&c.path));
            }
            if items.len() > n {
                let _ = writeln!(o, "{:6.1}      {} more", g(sum(&items[n..])), items.len() - n);
            }
        }
    }
    if sp.kept > 0 {
        let _ = writeln!(o, "\nLeft out: {:.1} GB that your settings say to keep.", g(sp.kept));
    }
    for p in &sp.not_found {
        let _ = writeln!(o, "\nYour settings say to keep {}, but there is no such folder. Check the spelling.", crate::text::clean(p));
    }
    if let Some(note) = crate::report::snapshot_note(s) {
        let _ = writeln!(o, "\n{note}.");
    }
    o
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::Item;

    const G: u64 = 1 << 30;

    fn spares(config: &str) -> Spares {
        let h = home();
        let mut items: Vec<Item> = [
            ("/", 100, 0), ("/Users", 0, 0), ("~", 90, 0), ("~/code", 60, 0), ("~/code/app", 60, GIT | NODE | RUST),
            ("~/code/app/node_modules", 5, 0), ("~/code/app/node_modules/x", 4, NODE), ("~/code/app/node_modules/x/node_modules", 3, 0),
            ("~/code/app/target", 20, TAG), ("~/code/app/build", 7, 0), ("~/code/old", 9, 0), ("~/code/old/target", 9, 0),
            ("~/.cursor", 8, 0), ("~/.cursor/ext", 8, NODE), ("~/.cursor/ext/node_modules", 8, 0),
            ("~/.ollama", 6, 0), ("~/.ollama/models", 6, 0), ("~/weights", 2, TAG), ("~/tagged-repo", 1, TAG | GIT), ("~/Library/Containers", 5, 0), ("~/Library/Containers/com.docker.docker", 5, 0), ("~/.local", 1, 0), ("~/.local/share/uv/tools/poetry", 1, TAG), ("~/Library", 14, 0), ("~/Library/Caches", 3, 0), ("~/Library/Caches/Browser", 3, 0),
        ].iter().map(|&(p, gb, marks)| Item { path: p.replacen('~', &h, 1), size: gb * G, frees: gb * G, dir: true, marks, repo: marks & GIT != 0, label: None }).collect();
        items.sort_by(|a, b| a.path.cmp(&b.path));
        let s = Snapshot { items, docker: vec![crate::disk::DockerPart { kind: "Local Volumes".into(), size: 4 * G, unused: 2 * G }], ..Default::default() };
        let rules = Rules::new(&h, config).unwrap();
        let m = Map::new(&s, &rules);
        let sp = find(&s, &m, &rules);
        for line in ["Rust build output. The next build starts over.  [cargo clean]", "20.0      ~/code/app/target"] {
            assert_eq!(as_text(&s, &sp, 2).contains(line), config.is_empty(), "{line}");
        }
        sp
    }

    fn names(sp: &Spares, kind: Kind) -> Vec<String> {
        sp.list.iter().filter(|c| c.kind == kind).map(|c| if c.path.is_empty() { c.what.into() } else { short(&c.path) }).collect()
    }

    #[test]
    fn lists_only_what_a_tool_or_its_owner_vouches_for() {
        let sp = spares("");
        // Not listed: "build" and "target" with nothing beside them that makes them, an app's own packages,
        // an installed command that carries the label, and a repository that does.
        assert_eq!(names(&sp, Rebuilt), ["~/code/app/target", "~/code/app/node_modules"]);
        assert_eq!(names(&sp, LookFirst), ["~/.ollama/models", "~/Library/Caches/Browser", "Docker volumes no container uses", "~/weights"]);
        assert_eq!(sp.total(Rebuilt) / G, 25, "packages inside packages count once");
    }

    #[test]
    fn keeps_what_the_settings_say() {
        let sp = spares("keep = [\"~/code/app/tar*\", \"~/.ollama/models/mine\", \"~/Library/Containers\"]");
        assert_eq!(names(&sp, Rebuilt), ["~/code/app/node_modules"]);
        assert_eq!(names(&sp, LookFirst), ["~/Library/Caches/Browser", "~/weights"], "a folder with something to keep in it is not offered whole, nor is Docker");
        assert_eq!(sp.kept / G, 22);
        assert_eq!(sp.not_found, ["~/.ollama/models/mine"]);
    }

    #[test]
    fn what_a_docker_server_holds_is_not_offered_here() {
        let part = |gb: u64| crate::disk::DockerPart { kind: "Build Cache".into(), size: gb * G, unused: gb * G };
        let item = |p: &str, gb: u64| Item { path: p.replacen('~', &home(), 1), size: gb * G, frees: gb * G, dir: true, ..Default::default() };
        for (local, listed) in [("~/Library/Containers/com.docker.docker", 1), ("~/.orbstack", 1), ("~/.colima", 1), ("~/code", 0)] {
            let mut items = vec![item("/", 50), item(local, 50)];
            let rules = Rules::new(&home(), "").unwrap();
            let s = Snapshot { items: std::mem::take(&mut items), docker: vec![part(40)], ..Default::default() };
            assert_eq!(find(&s, &Map::new(&s, &rules), &rules).list.len(), listed, "{local}");
            let s = Snapshot { docker: vec![part(400)], ..s };
            assert!(find(&s, &Map::new(&s, &rules), &rules).list.is_empty(), "more than this disk holds");
        }
    }

    #[test]
    fn a_label_must_be_the_real_one() {
        let dir = std::env::temp_dir().join(format!("whydisk-tag-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let d = dir.to_str().unwrap();
        assert!(!labelled(d));
        std::fs::write(dir.join("CACHEDIR.TAG"), "Signature: 8a477f597d28d172789f06886806bc5").unwrap();
        assert!(!labelled(d));
        std::fs::write(dir.join("CACHEDIR.TAG"), "Signature: 8a477f597d28d172789f06886806bc55\n# made by a test").unwrap();
        assert!(labelled(d));
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
