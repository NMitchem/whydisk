//! A made-up Mac, for trying whydisk and for pictures that show nobody's folders.

use crate::disk::{Disk, DockerPart, Volume};
use crate::spare;
use crate::store::{Item, Snapshot};
use crate::text::{home, parent};
use std::collections::BTreeMap;

const G: f64 = (1u64 << 30) as f64;

/// path, GB. "!" at the end marks a git repository.
const FILES: &[(&str, f64)] = &[
    ("~/code/webshop!", 1.1), ("~/code/webshop/node_modules", 3.2), ("~/code/webshop/.next/cache", 2.6), ("~/code/webshop/public/images", 1.4),
    ("~/code/game-engine!", 0.8), ("~/code/game-engine/target/debug/deps", 19.4), ("~/code/game-engine/target/debug/incremental", 5.1), ("~/code/game-engine/target/release", 4.3), ("~/code/game-engine/assets/textures", 3.6),
    ("~/code/ios-app!", 0.5), ("~/code/ios-app/Pods", 1.9), ("~/code/ios-app/build", 2.2), ("~/code/data-notebooks!", 0.4), ("~/code/data-notebooks/.venv/lib", 3.8), ("~/code/data-notebooks/data", 4.9),
    ("~/code/dotfiles!", 0.1), ("~/code/blog!", 0.3), ("~/code/blog/node_modules", 0.9),
    ("/private/tmp/claude-501/s/101", 3.4), ("/private/tmp/claude-501/s/102", 1.8), ("~/.claude/projects/webshop", 2.1), ("~/.claude/projects/game-engine", 1.2), ("~/.local/share/claude/versions", 0.9),
    ("~/.ollama/models/blobs", 32.7), ("~/.cache/huggingface/hub/speech-model", 3.1), ("~/.cache/huggingface/hub/image-model", 6.9), ("~/.cursor/extensions", 1.6), ("~/Library/Application Support/Cursor/User", 2.3),
    ("~/Library/Containers/com.docker.docker/Data/vms/0/data/Docker.raw", 55.4), ("~/.minikube/cache", 2.2),
    ("/System/Library/AssetsV2/fonts", 2.4), ("/System/Library/AssetsV2/voices", 3.1), ("/Library/Application Support", 2.8), ("/private/var/db", 3.0), ("/private/var/folders/ab/T", 4.1), ("/private/var/folders/ab/C", 2.0),
    ("~/Library/Developer/CoreSimulator/Devices/phone", 6.2), ("~/Library/Developer/CoreSimulator/Devices/tablet", 4.0), ("~/Library/Developer/Xcode/DerivedData/ios-app", 7.7), ("~/Library/Developer/Xcode/Archives", 1.5),
    ("/Library/Developer/CoreSimulator", 5.6), ("/Applications/Xcode.app/Contents/Developer", 3.9), ("/System/Library/AssetsV2/com_apple_MobileAsset_iOSSimulatorRuntime/a", 15.9),
    ("/Applications/Photo Editor.app/Contents", 4.4), ("/Applications/Music Studio.app/Contents", 2.9), ("/Applications/Browser.app/Contents", 1.5), ("/Applications/Chat.app/Contents", 0.8),
    ("~/Library/Caches/Browser", 2.6), ("~/Library/Caches/Music", 3.3), ("~/Library/Application Support/Browser/Default", 2.9), ("~/Library/Application Support/Chat", 1.7), ("~/Library/Mail/V10", 5.8), ("~/Library/Messages/Attachments", 7.2),
    ("~/Pictures/Photos Library.photoslibrary/originals", 63.5), ("~/Pictures/Photos Library.photoslibrary/resources", 6.3), ("~/Movies/Holiday 2025.mov", 8.8), ("~/Movies/旅行ビデオ", 5.2), ("~/Movies/Screen Recordings", 3.9),
    ("~/Downloads/installers", 4.6), ("~/Downloads/old-backup.zip", 6.1), ("~/Documents/Scans", 1.3), ("~/Documents/Tax", 0.6), ("~/Desktop/untitled folder", 2.2), ("~/.Trash/old project", 1.9), ("~/Music/Media", 9.4),
    ("/opt/homebrew/Cellar", 5.3), ("/opt/homebrew/lib", 1.4), ("~/.rustup/toolchains", 4.1), ("~/.cargo/registry", 2.2), ("~/.nvm/versions", 1.7), ("~/.gradle/caches", 3.6), ("~/.cache/uv", 2.8),
];

pub fn snapshot() -> Snapshot {
    let mut sizes: BTreeMap<String, (f64, bool, bool)> = BTreeMap::new();
    sizes.insert("/".into(), (0.0, false, true));
    for (path, gb) in FILES {
        let (path, repo) = path.strip_suffix('!').map_or((*path, false), |p| (p, true));
        let mut p: &str = &path.replacen('~', &home(), 1);
        let whole = p.to_string();
        loop {
            let e = sizes.entry(p.into()).or_insert((0.0, false, false));
            e.0 += gb;
            e.1 |= repo && p == whole;
            e.2 |= p != whole || !p.contains('.');
            if p == "/" {
                break;
            }
            p = parent(p);
        }
    }
    let mut items: Vec<Item> = sizes.into_iter().map(|(path, (gb, repo, dir))| Item { path, size: (gb * G) as u64, frees: (gb * G) as u64, dir, repo, marks: 0, label: None }).collect();
    for i in 0..items.len() {
        let makes = match crate::text::base(&items[i].path) {
            "node_modules" | ".next" => spare::NODE,
            "target" => spare::RUST,
            "Pods" => spare::PODS,
            ".venv" => {
                items[i].marks |= spare::TAG;
                continue;
            }
            _ => continue,
        };
        let up = parent(&items[i].path).to_string();
        items.iter_mut().filter(|p| p.path == up).for_each(|p| p.marks |= makes);
    }
    let size = items[0].size;
    let volumes = [("Macintosh HD", "System", 12.6), ("VM", "VM", 6.0), ("Preboot", "Preboot", 8.9), ("Recovery", "Recovery", 2.1)];
    let volumes: Vec<Volume> = volumes.iter().map(|(n, r, gb)| Volume { name: n.to_string(), role: r.to_string(), used: (gb * G) as u64 }).collect();
    let data = size + (17.0 * G) as u64;
    let used = data + volumes.iter().map(|v| v.used).sum::<u64>();
    let capacity = (460.4 * G) as u64;
    let docker = [("Images", 26.2, 17.0), ("Local Volumes", 15.8, 9.4), ("Build Cache", 9.1, 9.1)];
    Snapshot {
        version: 1, time: 1_798_000_000, files: 2_300_000, size, frees: size, items, unreadable: ["/.Spotlight-V100", "/.DocumentRevisions-V100", "/private/var/db/AppleIntelligencePlatform", "/private/var/root"].map(String::from).to_vec(),
        disk: Disk { capacity, free: capacity.saturating_sub(used), data, volumes, ..Default::default() },
        docker: docker.iter().map(|(k, s, u)| DockerPart { kind: k.to_string(), size: (s * G) as u64, unused: (u * G) as u64 }).collect(),
        ..Default::default()
    }
}
