//! What a folder is for. Built-in rules cover common tools, a folder with a .git in it is code, and
//! ~/.config/whydisk/config.toml can add names of your own.

use crate::text::{base, home};
use serde::Deserialize;
use std::collections::HashMap;

/// The slices, in ring order. Color follows the group and the order keeps neighbours apart for
/// color-blind readers, so new groups go before the last one and need a validated color.
pub const GROUPS: [(&str, [u8; 3]); 9] = [
    ("Code", [0x33, 0x8c, 0xed]),
    ("AI tools", [0xe7, 0x66, 0x24]),
    ("Containers and VMs", [0x00, 0xa8, 0x88]),
    ("macOS and swap", [0xd2, 0x8e, 0x05]),
    ("Xcode and simulators", [0xe2, 0x4d, 0x8b]),
    ("Apps and their data", [0x0a, 0xac, 0x23]),
    ("Your files", [0x98, 0x87, 0xef]),
    ("Toolchains and packages", [0xeb, 0x62, 0x63]),
    ("Locked by macOS", [0x7a, 0x7a, 0x7a]),
];
pub const CODE: usize = 0;
pub const CONTAINERS: usize = 2;
pub const MACOS: usize = 3;
pub const FILES: usize = 6;
pub const TOOLS: usize = 7;
pub const HIDDEN: usize = 8;

/// path, group, name. An empty name means the folder's own. "*" may end a path. The most specific rule wins.
const RULES: &[(&str, usize, &str)] = &[
    ("/", 3, "Other system files"),
    ("/System", 3, "macOS support files"),
    ("/Library", 3, "macOS support files"),
    ("/private", 3, "macOS support files"),
    ("/private/tmp", 3, "Temp files"),
    ("/private/var/tmp", 3, "Temp files"),
    ("/private/var/folders", 3, "Temp files"),
    ("/Users", 6, "Other accounts"),
    ("/Users/Shared", 6, "Shared folder"),
    ("~", 6, "Home folder, everything else"),
    ("~/Documents", 6, ""),
    ("~/Desktop", 6, ""),
    ("~/Downloads", 6, ""),
    ("~/Movies", 6, ""),
    ("~/Music", 6, ""),
    ("~/Pictures", 6, ""),
    ("~/.Trash", 6, "Trash"),
    ("~/Library/Mobile Documents", 6, "iCloud Drive"),
    ("~/Library/CloudStorage", 6, "Cloud storage"),
    ("~/Library/Application Support/MobileSync", 6, "iPhone and iPad backups"),
    ("/Applications", 5, "Apps"),
    ("~/Applications", 5, "Apps"),
    ("~/Library", 5, "App data"),
    ("~/Library/Caches", 5, "App caches"),
    ("~/Library/Mail", 5, "Mail"),
    ("~/Library/Messages", 5, "Messages"),
    ("/private/tmp/claude-*", 1, "Claude Code scratch"),
    ("~/.claude", 1, "Claude Code"),
    ("~/.claude/projects", 1, "Claude Code chat history"),
    ("~/.local/share/claude", 1, "Claude Code"),
    ("~/Library/Application Support/Claude", 1, "Claude app"),
    ("~/.codex", 1, "Codex"),
    ("~/.cursor", 1, "Cursor"),
    ("~/Library/Application Support/Cursor", 1, "Cursor"),
    ("~/.windsurf", 1, "Windsurf"),
    ("~/.codeium", 1, "Windsurf"),
    ("~/Library/Application Support/Windsurf", 1, "Windsurf"),
    ("~/.gemini", 1, "Gemini"),
    ("~/.opencode", 1, "OpenCode"),
    ("~/.ollama", 1, "Ollama models"),
    ("~/.lmstudio", 1, "LM Studio models"),
    ("~/.cache/lm-studio", 1, "LM Studio models"),
    ("~/.cache/huggingface", 1, "Hugging Face models"),
    ("~/Library/Containers/com.docker.docker", 2, "Docker"),
    ("~/.docker", 2, "Docker"),
    ("~/.orbstack", 2, "OrbStack"),
    ("~/Library/Group Containers/HUAQ24HBR6.dev.orbstack", 2, "OrbStack"),
    ("~/.colima", 2, "Colima"),
    ("~/.lima", 2, "Lima"),
    ("~/.local/share/containers", 2, "Podman"),
    ("~/Library/Application Support/rancher-desktop", 2, "Rancher Desktop"),
    ("~/.minikube", 2, "Minikube"),
    ("~/.tart", 2, "Tart"),
    ("~/.vagrant.d", 2, "Vagrant"),
    ("~/VirtualBox VMs", 2, "VirtualBox"),
    ("~/Parallels", 2, "Parallels"),
    ("~/Library/Containers/com.utmapp.UTM", 2, "UTM"),
    ("~/Library/Developer", 4, "Xcode data"),
    ("~/Library/Developer/CoreSimulator", 4, "Your simulators"),
    ("~/Library/Developer/XCTestDevices", 4, "Test simulators"),
    ("~/Library/Developer/Xcode/DerivedData", 4, "Derived data"),
    ("~/Library/Developer/Xcode/Archives", 4, "App archives"),
    ("~/Library/Developer/Xcode/iOS DeviceSupport", 4, "Device support"),
    ("/Library/Developer", 4, "Shared simulator files and tools"),
    ("/Applications/Xcode*", 4, "Xcode"),
    ("/System/Library/AssetsV2/com_apple_MobileAsset_iOSSimulatorRuntime", 4, "Simulator runtimes"),
    ("/System/Library/AssetsV2/com_apple_MobileAsset_watchOSSimulatorRuntime", 4, "Simulator runtimes"),
    ("/System/Library/AssetsV2/com_apple_MobileAsset_appleTVOSSimulatorRuntime", 4, "Simulator runtimes"),
    ("/System/Library/AssetsV2/com_apple_MobileAsset_xrOSSimulatorRuntime", 4, "Simulator runtimes"),
    ("/System/Library/AssetsV2/com_apple_MobileAsset_AppleDeveloperDocumentation", 4, "Xcode documentation"),
    ("/opt", 7, "Other tools"),
    ("/opt/homebrew", 7, "Homebrew"),
    ("/usr/local", 7, "Homebrew and /usr/local"),
    ("~/Library/Caches/Homebrew", 7, "Homebrew"),
    ("~/.rustup", 7, "Rust"),
    ("~/.cargo", 7, "Rust"),
    ("~/.nvm", 7, "Node.js"),
    ("~/.npm", 7, "Node.js"),
    ("~/.volta", 7, "Node.js"),
    ("~/.fnm", 7, "Node.js"),
    ("~/.yarn", 7, "Node.js"),
    ("~/.pnpm-store", 7, "Node.js"),
    ("~/Library/pnpm", 7, "Node.js"),
    ("~/Library/Caches/Yarn", 7, "Node.js"),
    ("~/.bun", 7, "Bun"),
    ("~/.deno", 7, "Deno"),
    ("~/.pyenv", 7, "Python"),
    ("~/.conda", 7, "Python"),
    ("~/miniconda3", 7, "Python"),
    ("~/anaconda3", 7, "Python"),
    ("~/miniforge3", 7, "Python"),
    ("~/Library/Caches/pip", 7, "Python"),
    ("~/.cache/uv", 7, "Python"),
    ("~/.rbenv", 7, "Ruby"),
    ("~/.rvm", 7, "Ruby"),
    ("~/go", 7, "Go"),
    ("~/Library/Caches/go-build", 7, "Go"),
    ("~/.gradle", 7, "Java and Android"),
    ("~/.m2", 7, "Java and Android"),
    ("~/.android", 7, "Java and Android"),
    ("~/Library/Android", 7, "Java and Android"),
    ("~/.pub-cache", 7, "Flutter"),
    ("~/.asdf", 7, "asdf and mise"),
    ("~/.local/share/mise", 7, "asdf and mise"),
    ("~/google-cloud-sdk", 7, "Google Cloud SDK"),
    ("~/Library/Caches/ms-playwright", 7, "Playwright browsers"),
    ("~/.cache", 7, "Other tool caches"),
    ("~/.local", 7, "Other tools"),
];

#[derive(Deserialize, Default)]
#[serde(deny_unknown_fields)]
struct Config {
    /// Never suggest removing these.
    #[serde(default)]
    keep: Vec<String>,
    #[serde(default)]
    group: Vec<Custom>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Custom {
    name: String,
    paths: Vec<String>,
    /// The slice it belongs to.
    inside: Option<String>,
}

pub struct Rules {
    exact: HashMap<String, (usize, String)>,
    /// (folder, start of the name) for rules ending in "*".
    starts: Vec<(String, String, usize, String)>,
    keep: Vec<Keep>,
}

struct Keep {
    written: String,
    /// The real path, or its start if "*" ended it. In lower case, because macOS doesn't tell ~/Clients from ~/clients.
    path: String,
    starts: bool,
}

impl Keep {
    /// `path` is in lower case.
    fn covers(&self, path: &str) -> bool {
        path.strip_prefix(self.path.as_str()).is_some_and(|r| self.starts || r.is_empty() || r.starts_with('/'))
    }
}

impl Rules {
    pub fn load() -> Result<Rules, String> {
        let path = config_path();
        match std::fs::read_to_string(&path) {
            Ok(text) => Rules::new(&home(), &text).map_err(|e| format!("{path}: {e}")),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Rules::new(&home(), ""),
            Err(e) => Err(format!("{path}: {e}")),
        }
    }

    pub fn new(home: &str, config: &str) -> Result<Rules, String> {
        let custom: Config = toml::from_str(config).map_err(|e| e.to_string().trim_end().to_string())?;
        let mut rules = Rules { exact: HashMap::new(), starts: Vec::new(), keep: Vec::new() };
        for (path, group, name) in RULES {
            rules.add(home, path, *group, name);
        }
        for c in &custom.group {
            let group = match &c.inside {
                None => FILES,
                Some(want) => GROUPS[..HIDDEN].iter().position(|(n, _)| n.eq_ignore_ascii_case(want)).ok_or_else(|| {
                    format!("group \"{}\": inside must be one of {}", c.name, GROUPS[..HIDDEN].iter().map(|g| g.0).collect::<Vec<_>>().join(", "))
                })?,
            };
            for p in &c.paths {
                checked(p, &format!("group \"{}\"", c.name))?;
                rules.add(home, &real(&expand(home, p)), group, &c.name);
            }
        }
        for p in &custom.keep {
            checked(p, "keep")?;
            let path = real(&expand(home, p)).to_lowercase();
            let (path, starts) = path.strip_suffix('*').map_or((path.clone(), false), |s| (s.to_string(), true));
            rules.keep.push(Keep { written: p.clone(), path, starts });
        }
        Ok(rules)
    }

    /// The settings say this folder must stay.
    pub fn keeps(&self, path: &str) -> bool {
        let path = path.to_lowercase();
        self.keep.iter().any(|k| k.covers(&path))
    }

    /// The settings say something inside this folder must stay.
    pub fn keeps_inside(&self, path: &str) -> bool {
        let path = path.to_lowercase();
        self.keep.iter().any(|k| k.path.strip_prefix(&path).is_some_and(|r| r.starts_with('/')))
    }

    /// Paths to keep that fit nothing in the scan or on the disk, so perhaps a slip of the pen.
    pub fn keeps_nothing(&self, scanned: &[&str]) -> Vec<&str> {
        let scanned: Vec<String> = if self.keep.is_empty() { vec![] } else { scanned.iter().map(|p| p.to_lowercase()).collect() };
        let on_disk = |k: &Keep| match k.starts {
            false => std::path::Path::new(&k.path).exists(),
            true => std::fs::read_dir(crate::text::parent(&k.path)).is_ok_and(|mut d| d.any(|e| e.is_ok_and(|e| k.covers(&e.path().to_string_lossy().to_lowercase())))),
        };
        self.keep.iter().filter(|k| !scanned.iter().any(|p| k.covers(p)) && !on_disk(k)).map(|k| k.written.as_str()).collect()
    }

    fn add(&mut self, home: &str, path: &str, group: usize, name: &str) {
        let full = expand(home, path);
        let name = if name.is_empty() { base(&full).to_string() } else { name.to_string() };
        match full.strip_suffix('*') {
            Some(start) => {
                let cut = start.rfind('/').unwrap_or(0);
                self.starts.push((start[..cut].into(), start[cut + 1..].into(), group, name));
            }
            None => drop(self.exact.insert(full, (group, name))),
        }
    }

    /// The rule written for exactly this folder, if any. Folders without one belong to their parent.
    pub fn get(&self, path: &str) -> Option<(usize, &str)> {
        if let Some((g, n)) = self.exact.get(path) {
            return Some((*g, n));
        }
        let cut = path.rfind('/')?;
        let (dir, name) = (&path[..cut], &path[cut + 1..]);
        self.starts.iter().rev().find(|(d, s, _, _)| d == dir && name.starts_with(s.as_str())).map(|(_, _, g, n)| (*g, n.as_str()))
    }
}

fn checked(p: &str, whose: &str) -> Result<(), String> {
    if p.starts_with('/') || p == "~" || p.starts_with("~/") {
        return Ok(());
    }
    Err(format!("{whose}: path \"{p}\" must start with / or ~/"))
}

/// The path as the disk has it: links followed and capitals as they are. A "*" at the end stays.
fn real(path: &str) -> String {
    let (dir, rest) = if path.ends_with('*') { path.split_at(path.rfind('/').unwrap_or(0)) } else { (path, "") };
    let Ok(found) = std::fs::canonicalize(if dir.is_empty() { "/" } else { dir }) else { return path.into() };
    let found = found.to_string_lossy();
    let found = found.strip_prefix(crate::disk::DATA).filter(|r| r.starts_with('/')).unwrap_or(&found);
    format!("{}{rest}", if rest.is_empty() { found } else { found.trim_end_matches('/') })
}

fn expand(home: &str, path: &str) -> String {
    let full = match path.strip_prefix('~') {
        Some(rest) => format!("{home}{rest}"),
        None => path.to_string(),
    };
    let full = if full.len() > 1 { full.trim_end_matches('/') } else { &full };
    // /tmp, /var and /etc are links into /private, and paths in a scan are the real ones
    ["/tmp", "/var", "/etc"].iter().find(|l| full == **l || full.starts_with(&format!("{l}/"))).map_or(full.to_string(), |_| format!("/private{full}"))
}

pub fn config_path() -> String {
    let dir = std::env::var("XDG_CONFIG_HOME").ok().filter(|d| d.starts_with('/')).unwrap_or_else(|| format!("{}/.config", home()));
    format!("{dir}/whydisk/config.toml")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rules_and_config() {
        let r = Rules::new("/Users/a", "[[group]]\nname = \"Bench\"\npaths = [\"~/runs\", \"/tmp/bench-*\"]\ninside = \"code\"\n").unwrap();
        assert_eq!(r.get("/Users/a/Downloads"), Some((FILES, "Downloads")));
        assert_eq!(r.get("/private/tmp/claude-501"), Some((1, "Claude Code scratch")));
        assert_eq!(r.get("/Users/a/runs"), Some((CODE, "Bench")));
        assert_eq!(r.get("/private/tmp/bench-7"), Some((CODE, "Bench")));
        assert_eq!(r.get("/Users/a/runs/x"), None);
        assert_eq!(r.get("/"), Some((MACOS, "Other system files")));
    }

    #[test]
    fn kept_folders_are_found_however_they_are_written() {
        let dir = std::env::temp_dir().canonicalize().unwrap().join(format!("whydisk-keep-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("Clients/Acme")).unwrap();
        std::os::unix::fs::symlink(dir.join("Clients"), dir.join("work")).unwrap();
        let (h, there) = (dir.to_str().unwrap(), dir.join("Clients/Acme").to_str().unwrap().to_string());
        for p in ["~/Clients", "~/clients", "~/work", "~/clients/", "~/cli*", "~/work/ac*"] {
            let r = Rules::new(h, &format!("keep = [\"{p}\"]")).unwrap();
            assert!(r.keeps(&there), "{p}");
            assert!(r.keeps_nothing(&[]).is_empty(), "{p}");
        }
        let r = Rules::new(h, "keep = [\"~/clients/ac\", \"~/nope*\"]").unwrap();
        assert!(!r.keeps(&there));
        assert_eq!(r.keeps_nothing(&[&there]), ["~/clients/ac", "~/nope*"]);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn mistakes_in_the_config_are_explained() {
        for (text, says) in [
            ("[[group]]\nname = \"x\"\npaths = [\"~/a\"]\ninside = \"Stuff\"", "inside must be one of Code"),
            ("[[group]]\nname = \"x\"\npaths = [\"runs\"]", "must start with / or ~/"),
            ("[[group]]\nname = \"x\"\npath = [\"~/a\"]", "unknown field"),
            ("keep = [\"runs\"]", "keep: path \"runs\" must start"),
            ("[[group", "line 1"),
        ] {
            let e = Rules::new("/Users/a", text).err().expect(text);
            assert!(e.contains(says), "{e}");
        }
    }
}
