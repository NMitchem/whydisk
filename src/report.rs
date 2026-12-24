//! Turns a scan into groups that add up to the whole disk, and says what changed.

use crate::groups::{Rules, CODE, CONTAINERS, FILES, GROUPS, HIDDEN, MACOS, TOOLS};
use crate::spare::{Kind, Spares};
use crate::store::Snapshot;
use crate::text::{base, clean, gb, parent, short, GB};
use serde_json::{json, Value};
use std::collections::{BTreeMap, HashMap};
use std::fmt::Write;

pub struct Entry {
    pub path: String,
    pub name: String,
    pub size: u64,
    /// Its size without the folders inside it that belong to another part.
    pub own: u64,
    pub frees: u64,
    pub dir: bool,
    pub marks: u16,
    /// Something in it could not be read, so it is at least this big.
    pub partial: bool,
    pub up: Option<usize>,
    pub kids: Vec<usize>,
    pub part: usize,
}

/// One named thing in a group, such as a repository or "Docker".
pub struct Part {
    pub group: usize,
    pub name: String,
    pub size: u64,
    pub frees: Option<u64>,
    /// Its folders. None for volumes and space that no folder accounts for.
    pub roots: Vec<usize>,
}

pub struct Map {
    /// Sorted by path, so a folder always comes before what is in it.
    pub entries: Vec<Entry>,
    pub parts: Vec<Part>,
}

impl Map {
    pub fn new(s: &Snapshot, rules: &Rules) -> Map {
        let mut entries: Vec<Entry> = Vec::with_capacity(s.items.len());
        let mut parts: Vec<Part> = Vec::new();
        let mut known: HashMap<(usize, String), usize> = HashMap::new();
        let mut at: HashMap<&str, usize> = HashMap::new();
        for item in &s.items {
            let i = entries.len();
            let up = (item.path != "/").then(|| {
                let mut p = parent(&item.path);
                while !at.contains_key(p) && p != "/" {
                    p = parent(p);
                }
                at.get(p).copied()
            });
            let up = up.flatten();
            let inherited = up.map(|u| entries[u].part);
            // Code is any folder with a .git in it, unless a rule or a tool already claims the place.
            let claimed = match rules.get(&item.path) {
                Some((g, n)) => Some((g, n.to_string(), String::new())),
                None if item.repo && inherited.is_none_or(|p| parts[p].group == FILES) => Some((CODE, base(&item.path).to_string(), item.path.clone())),
                None => None,
            };
            let part = match (claimed, inherited) {
                (Some((group, name, id)), _) => *known.entry((group, if id.is_empty() { name.clone() } else { id })).or_insert_with(|| {
                    parts.push(Part { group, name, size: 0, frees: Some(0), roots: vec![] });
                    parts.len() - 1
                }),
                (None, Some(p)) => p,
                (None, None) => {
                    parts.push(Part { group: MACOS, name: "Other system files".into(), size: 0, frees: Some(0), roots: vec![] });
                    parts.len() - 1
                }
            };
            if inherited != Some(part) {
                parts[part].roots.push(i);
                parts[part].size += item.size;
                *parts[part].frees.get_or_insert(0) += item.frees;
                let mut a = up;
                while let Some(u) = a.filter(|&u| Some(entries[u].part) == inherited) {
                    entries[u].own = entries[u].own.saturating_sub(item.size);
                    a = entries[u].up;
                }
                if let Some(p) = inherited {
                    parts[p].size = parts[p].size.saturating_sub(item.size);
                    parts[p].frees = parts[p].frees.map(|f| f.saturating_sub(item.frees));
                }
            }
            if let Some(u) = up {
                entries[u].kids.push(i);
            }
            at.insert(&item.path, i);
            let name = item.label.clone().unwrap_or_else(|| base(&item.path).to_string());
            entries.push(Entry { path: item.path.clone(), name: clean(&name), size: item.size, own: item.size, frees: item.frees, dir: item.dir, marks: item.marks, partial: false, up, kids: vec![], part });
        }
        for place in &s.unreadable {
            let mut at = place.as_str();
            loop {
                if let Ok(i) = entries.binary_search_by(|e| e.path.as_str().cmp(at)) {
                    if std::mem::replace(&mut entries[i].partial, true) {
                        break; // and so are the folders around it, already
                    }
                }
                if at == "/" {
                    break;
                }
                at = parent(at);
            }
        }
        for i in 0..entries.len() {
            let mut kids = std::mem::take(&mut entries[i].kids);
            kids.sort_by(|&a, &b| entries[b].size.cmp(&entries[a].size));
            entries[i].kids = kids;
        }
        for v in &s.disk.volumes {
            let (group, name) = match (v.role.as_str(), v.name.as_str()) {
                ("System", _) => (MACOS, "macOS itself".to_string()),
                ("Data", n) => (MACOS, format!("Another macOS on this disk: {n}")),
                ("VM", _) => (MACOS, "Swap (memory on disk)".into()),
                ("Preboot", _) => (MACOS, "Startup files (Preboot)".into()),
                ("Recovery", _) => (MACOS, "Recovery".into()),
                ("Update", _) => (MACOS, "macOS updates".into()),
                (_, "Nix Store") => (TOOLS, "Nix store".into()),
                (_, n) => (MACOS, format!("Volume {n}")),
            };
            parts.push(Part { group, name, size: v.used, frees: None, roots: vec![] });
        }
        parts.push(Part { group: HIDDEN, name: "Locked by macOS".into(), size: s.disk.data.saturating_sub(s.size), frees: None, roots: vec![] });
        // Two repositories can share a name; say which is which.
        let mut names: HashMap<(usize, String), u32> = HashMap::new();
        for p in &parts {
            *names.entry((p.group, p.name.clone())).or_default() += 1;
        }
        for p in parts.iter_mut().filter(|p| p.group == CODE && p.roots.len() == 1) {
            if names[&(p.group, p.name.clone())] > 1 {
                p.name = format!("{} (in {})", p.name, base(parent(&entries[p.roots[0]].path)));
            }
        }
        for p in &mut parts {
            p.name = clean(&p.name);
            // Blocks shared between two parts are freed only when both go, so neither can claim them.
            p.frees = p.frees.map(|f| f.min(p.size));
        }
        Map { entries, parts }
    }

    pub fn group_size(&self, g: usize) -> u64 {
        self.parts.iter().filter(|p| p.group == g).map(|p| p.size).sum()
    }

    /// A group's parts, biggest first.
    pub fn parts_of(&self, g: usize) -> Vec<&Part> {
        let mut v: Vec<&Part> = self.parts.iter().filter(|p| p.group == g && p.size > 0).collect();
        v.sort_by_key(|p| std::cmp::Reverse(p.size));
        v
    }

    pub fn find(&self, path: &str) -> Option<&Entry> {
        self.entries.binary_search_by(|e| e.path.as_str().cmp(path)).ok().map(|i| &self.entries[i])
    }

    fn sizes(&self) -> BTreeMap<(usize, &str), u64> {
        let mut m = BTreeMap::new();
        for p in &self.parts {
            *m.entry((p.group, p.name.as_str())).or_insert(0) += p.size;
        }
        m
    }
}

/// Folders that grew or shrank by `least` or more, naming the folders that explain most of each move.
pub fn changes(new: &Map, old: &Map, least: u64) -> Vec<(String, i64)> {
    let mut moved: HashMap<&str, i64> = HashMap::new();
    for e in new.entries.iter().filter(|e| e.dir) {
        *moved.entry(&e.path).or_default() += e.size as i64;
    }
    for e in old.entries.iter().filter(|e| e.dir) {
        *moved.entry(&e.path).or_default() -= e.size as i64;
    }
    // Link each folder that moved to the top, so that one growing beside one shrinking doesn't hide both.
    let mut kids: HashMap<&str, Vec<&str>> = HashMap::new();
    for (p, _) in moved.iter().filter(|(_, v)| v.unsigned_abs() >= least) {
        let mut at = *p;
        while at != "/" {
            let list = kids.entry(parent(at)).or_default();
            if list.contains(&at) {
                break;
            }
            list.push(at);
            at = parent(at);
        }
    }
    // How much moved inside each folder, whichever way.
    let mut inside: HashMap<&str, u64> = HashMap::new();
    let mut deepest: Vec<&str> = kids.keys().copied().collect();
    deepest.sort_by_key(|p| std::cmp::Reverse((p.matches('/').count(), p.len())));
    let own = |p: &str| moved.get(p).map_or(0, |v| v.unsigned_abs());
    for p in deepest {
        let sum = kids[p].iter().map(|k| own(k).max(inside.get(k).copied().unwrap_or(0))).sum();
        inside.insert(p, sum);
    }
    let (mut out, mut todo) = (Vec::new(), vec!["/"]);
    while let Some(p) = todo.pop() {
        let explained = inside.get(p).copied().unwrap_or(0);
        if explained > 0 && (p == "/" || explained as f64 >= 0.6 * own(p) as f64) {
            todo.extend(&kids[p]);
        } else if own(p) >= least {
            out.push((p.to_string(), moved[p]));
        }
    }
    out.sort_by(|a, b| b.1.unsigned_abs().cmp(&a.1.unsigned_abs()).then_with(|| a.0.cmp(&b.0)));
    out
}

/// The better name of a folder or of the nearest one around it, such as a simulator's.
fn named<'a>(m: &'a Map, path: &str) -> Option<&'a str> {
    let mut at = path;
    while at != "/" {
        if let Some(e) = m.find(at).filter(|e| e.name != clean(base(at))) {
            return Some(&e.name);
        }
        at = parent(at);
    }
    None
}

/// The part that Docker's own figures describe. None if they don't fit in it, because then they are
/// about a server or another virtual machine.
pub fn docker_part(s: &Snapshot, m: &Map) -> Option<usize> {
    let total: u64 = s.docker.iter().map(|d| d.size).sum();
    let runs_docker = |p: &Part| p.group == CONTAINERS && ["Docker", "OrbStack", "Colima", "Lima", "Rancher Desktop", "Podman"].contains(&p.name.as_str());
    (0..m.parts.len()).filter(|&i| total > 0 && runs_docker(&m.parts[i]) && m.parts[i].size >= total).max_by_key(|&i| m.parts[i].size)
}

/// Why deleting may not give space back at once.
pub fn snapshot_note(s: &Snapshot) -> Option<String> {
    let names = &s.disk.snapshots;
    let day = |n: &String| n.strip_prefix("com.apple.TimeMachine.").and_then(|d| Some(format!("{} {}:{}", d.get(..10)?, d.get(11..13)?, d.get(13..15)?)));
    let machine: Vec<String> = names.iter().filter_map(day).collect();
    if names.is_empty() {
        return None;
    }
    let mut note = format!("{} of this disk. What you delete frees nothing while a snapshot older than the deletion has it", if names.len() == 1 { "There is 1 snapshot".into() } else { format!("There are {} snapshots", names.len()) });
    if s.held >= 50 << 20 {
        note += &format!(".\n{} is in that position now", gb(s.held));
    }
    if let (Some(first), Some(last)) = (machine.first(), machine.last()) {
        note += &format!(".\nTime Machine made {} of them ({first} to {last}) and removes its own after 24 hours,\nor sooner when space is needed. To see them: tmutil listlocalsnapshots /", machine.len());
    }
    Some(note)
}

/// What is probably in the space that no folder accounts for, going by the folders that could not be opened.
pub fn hidden_notes(s: &Snapshot) -> Vec<String> {
    let has = |part: &str| s.unreadable.iter().any(|p| p.contains(part));
    let mut inside = vec![];
    if has("/AssetsV2/com_apple_MobileAsset_UAF_") || has("AppleIntelligence") {
        inside.push("Apple Intelligence models");
    }
    if has("/.Spotlight-V100") {
        inside.push("the Spotlight index");
    }
    if has("/.DocumentRevisions-V100") {
        inside.push("saved versions of documents");
    }
    if !s.disk.snapshots.is_empty() {
        inside.push("deleted files that snapshots still hold");
    }
    inside.push("the filesystem's own records");
    let mut notes = vec![format!("{} places could not be read. In here: {}", s.unreadable.len(), inside.join(", "))];
    let home = crate::text::home();
    let mut others: Vec<&str> = s.unreadable.iter().filter_map(|p| p.strip_prefix("/Users/")?.split('/').next()).filter(|n| *n != "Shared" && format!("/Users/{n}") != home && !n.starts_with('.')).collect();
    others.dedup();
    if !others.is_empty() {
        notes.push(format!("Private files of other people with an account here are in it too: {}", clean(&others.join(", "))));
    }
    if ["/.Trash", "/Library/Safari", "/Library/Mail", "/Library/Messages", "/Documents", "/Desktop", "/Downloads"].iter().any(|d| s.unreadable.contains(&format!("{home}{d}"))) {
        notes.push("Some of your own folders are in here too: this terminal has no Full Disk Access.".into());
        notes.push("Turn it on in System Settings > Privacy & Security > Full Disk Access, then scan again".into());
    }
    notes
}

pub fn when(time: u64) -> String {
    let (t, mut tm) = (time as libc::time_t, unsafe { std::mem::zeroed::<libc::tm>() });
    unsafe { libc::localtime_r(&t, &mut tm) };
    format!("{:04}-{:02}-{:02} {:02}:{:02}", tm.tm_year + 1900, tm.tm_mon + 1, tm.tm_mday, tm.tm_hour, tm.tm_min)
}

/// Some of it could not be read.
fn partial(m: &Map, p: &Part) -> bool {
    p.roots.iter().any(|&r| m.entries[r].partial)
}

fn path_of<'a>(m: &'a Map, p: &Part) -> Option<&'a str> {
    (p.roots.len() == 1).then(|| m.entries[p.roots[0]].path.as_str())
}

pub fn as_json(s: &Snapshot, m: &Map, old: Option<(&Snapshot, &Map)>, sp: &Spares) -> Value {
    let before = old.map(|(_, o)| o.sizes());
    let change = |g: usize, name: &str, size: u64| before.as_ref().map(|b| size as i64 - b.get(&(g, name)).copied().unwrap_or(0) as i64);
    let mut groups: Vec<(u64, Value)> = (0..GROUPS.len())
        .map(|g| {
            let (size, parts) = (m.group_size(g), m.parts_of(g));
            let list: Vec<Value> = parts.iter().map(|p| json!({
                "name": p.name, "size": p.size, "frees": p.frees, "change": change(g, &p.name, p.size),
                "at_least": partial(m, p), "paths": p.roots.iter().map(|&r| &m.entries[r].path).collect::<Vec<_>>() })).collect();
            (size, json!({ "name": GROUPS[g].0, "size": size, "change": old.map(|(_, o)| size as i64 - o.group_size(g) as i64), "parts": list }))
        })
        .collect();
    groups.sort_by_key(|g| std::cmp::Reverse(g.0));
    json!({
        "scanned": when(s.time), "previous": old.map(|(o, _)| when(o.time)), "units": "bytes",
        "disk": { "capacity": s.disk.capacity, "free": s.disk.free, "used": s.disk.capacity.saturating_sub(s.disk.free), "snapshots": s.disk.snapshots, "held_only_by_snapshots": s.held },
        "could_go": { "made_again_by_a_tool": sp.total(Kind::Rebuilt), "look_first": sp.total(Kind::LookFirst), "list": "whydisk spare --json" },
        "files": s.files, "unreadable_folders": s.unreadable.len(), "hidden_notes": hidden_notes(s), "saved_by_clones": s.clones_saved,
        "groups": groups.into_iter().map(|g| g.1).collect::<Vec<_>>(),
        "counted_twice_at_most": s.partly, "docker": s.docker.iter().filter(|_| docker_part(s, m).is_some()).map(|d| json!({ "kind": d.kind, "size": d.size, "not_used_by_a_container": d.unused })).collect::<Vec<_>>(),
        "changes": old.map(|(_, o)| changes(m, o, 1 << 30).into_iter().take(20).map(|(p, v)| json!({ "path": p, "change": v })).collect::<Vec<_>>()),
    })
}

pub fn as_text(s: &Snapshot, m: &Map, old: Option<(&Snapshot, &Map)>, sp: &Spares) -> String {
    let mut o = String::new();
    let g = |b: u64| b as f64 / GB;
    let _ = writeln!(o, "{}   {:.0} GB disk, {:.0} GB free, {:.1}M files   (GB = 2^30 bytes)\n", when(s.time), g(s.disk.capacity), g(s.disk.free), s.files as f64 / 1e6);
    let _ = writeln!(o, "{:>6} {:>6} {:>7}", "size", "frees", if old.is_some() { "change" } else { "" });
    let before = old.map(|(_, m)| m.sizes());
    let delta = |now: u64, then: u64| match (now as f64 - then as f64) / GB {
        d if d.abs() >= 0.05 => format!("{d:+.1}"),
        _ => String::new(),
    };
    let mut order: Vec<usize> = (0..GROUPS.len()).collect();
    order.sort_by_key(|&g| std::cmp::Reverse(m.group_size(g)));
    for grp in order {
        let (size, parts) = (m.group_size(grp), m.parts_of(grp));
        let change = old.map_or(String::new(), |(_, om)| delta(size, om.group_size(grp)));
        let _ = writeln!(o, "{:6.1} {:>6} {:>7}  {}", g(size), "", change, GROUPS[grp].0.to_uppercase());
        if grp == HIDDEN {
            for note in hidden_notes(s) {
                let _ = writeln!(o, "{:22}    {note}", "");
            }
            continue;
        }
        let shown = parts.iter().take(6).take_while(|p| p.size >= 1 << 29).count();
        for p in &parts[..shown] {
            let change = before.as_ref().map_or(String::new(), |b| delta(p.size, b.get(&(grp, p.name.as_str())).copied().unwrap_or(0)));
            let frees = p.frees.map_or("-".into(), |f| format!("{:.1}", g(f)));
            let path = path_of(m, p).map(short).filter(|q| base(q) != p.name || grp == CODE).unwrap_or_default();
            let more = if partial(m, p) { "+" } else { " " };
            let _ = writeln!(o, "{:6.1}{more}{:>6} {:>7}    {}{}{}", g(p.size), frees, change, p.name, if path.is_empty() { "" } else { "  " }, path);
            if docker_part(s, m).is_some_and(|d| std::ptr::eq(*p, &m.parts[d])) {
                for d in &s.docker {
                    let _ = writeln!(o, "{:22}      {} {}, {} not used by a container", "", d.kind.to_lowercase(), gb(d.size), gb(d.unused));
                }
            }
        }
        let rest: u64 = parts[shown..].iter().map(|p| p.size).sum();
        if rest >= 50 << 20 {
            let _ = writeln!(o, "{:6.1} {:>6} {:>7}    {} more", g(rest), "", "", parts.len() - shown);
        }
    }
    let _ = writeln!(o, "{:6.1} {:>6} {:>7}  FREE", g(s.disk.free), "", old.map_or(String::new(), |(os, _)| delta(s.disk.free, os.disk.free)));
    if (0..GROUPS.len()).any(|g| m.parts_of(g).iter().take(6).any(|p| p.size >= 1 << 29 && partial(m, p))) {
        let _ = writeln!(o, "\n+ means at least: part of it could not be read, and is counted under {}.", GROUPS[HIDDEN].0);
    }
    if s.partly >= 1 << 30 {
        let _ = writeln!(o, "\nUp to {} may be counted twice: files that share part of their storage with an edited copy.", gb(s.partly));
    }
    if let Some((os, om)) = old {
        let c = changes(m, om, 1 << 30);
        let _ = writeln!(o, "\nMoved by 1 GB or more since {}:", when(os.time));
        for (p, v) in c.iter().take(12) {
            let known = named(m, p).or_else(|| named(om, p)).map_or(String::new(), |n| format!("   ({n})"));
            let _ = writeln!(o, "{:+7.1}  {}{known}", *v as f64 / GB, short(p));
        }
        if c.is_empty() {
            let _ = writeln!(o, "  nothing");
        }
    }
    let _ = writeln!(o, "\nCould go: {} that a tool makes again, and {} to look at first. For the list: whydisk spare", gb(sp.total(Kind::Rebuilt)), gb(sp.total(Kind::LookFirst)));
    if let Some(note) = snapshot_note(s) {
        let _ = writeln!(o, "\n{note}.");
    }
    o
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::disk::{Disk, Volume};
    use crate::store::Item;

    const G: u64 = 1 << 30;

    fn snap(items: &[(&str, u64, bool)]) -> Snapshot {
        let mut v: Vec<Item> = items.iter().map(|(p, gb, repo)| Item { path: p.to_string(), size: gb * G, frees: gb * G, dir: true, repo: *repo, marks: 0, label: None }).collect();
        v.sort_by(|a, b| a.path.cmp(&b.path));
        let size = v[0].size;
        Snapshot { size, disk: Disk { capacity: 500 * G, free: 90 * G, data: size + 5 * G, volumes: vec![Volume { name: "VM".into(), role: "VM".into(), used: 4 * G }], snapshots: vec![] }, items: v, ..Default::default() }
    }

    fn example() -> Vec<(&'static str, u64, bool)> {
        vec![
            ("/", 100, false), ("/Users", 90, false), ("/Users/a", 90, false), ("/Users/a/Documents", 40, false),
            ("/Users/a/Documents/app", 30, true), ("/Users/a/Documents/app/target", 25, false), ("/Users/a/Documents/app/vendor", 3, true),
            ("/Users/a/Library", 30, false), ("/Users/a/Library/Caches", 10, false), ("/Users/a/.cargo", 12, false), ("/Users/a/.cargo/reg", 9, true),
        ]
    }

    #[test]
    fn groups_add_up_and_code_is_found_by_git() {
        let (s, r) = (snap(&example()), Rules::new("/Users/a", "").unwrap());
        let m = Map::new(&s, &r);
        let size = |g: usize| m.group_size(g) / G;
        assert_eq!(size(CODE), 30, "the repository, with the one inside it not split off");
        assert_eq!(size(TOOLS), 12, "a repository inside a tool's folder belongs to the tool");
        assert_eq!(size(5), 30);
        assert_eq!(size(FILES), 90 - 30 - 12 - 30);
        assert_eq!(size(HIDDEN), 5);
        let total: u64 = (0..GROUPS.len()).map(|g| m.group_size(g)).sum();
        assert_eq!(total / G, 100 + 5 + 4, "every byte is in exactly one group");
        let none = Spares { list: vec![], kept: 0, not_found: vec![] };
        let j = as_json(&s, &m, None, &none);
        assert_eq!(j["groups"][0]["size"].as_u64().unwrap() / G, 30);
        assert!(j["changes"].is_null());
        assert!(as_text(&s, &m, None, &none).contains("app"));
        let mut before = snap(&example());
        before.items[7].size -= 2 * G; // ~/.cargo's neighbour, with a name of its own
        before.items[7].label = Some("Simulator: test phone".into());
        let old = Map::new(&before, &r);
        assert!(as_text(&s, &m, Some((&before, &old)), &none).contains("(Simulator: test phone)"));
    }

    #[test]
    fn says_when_the_terminal_needs_access() {
        let mut s = snap(&example());
        s.unreadable = vec!["/.Spotlight-V100".into()];
        assert_eq!(hidden_notes(&s), ["1 places could not be read. In here: the Spotlight index, the filesystem's own records"]);
        s.unreadable.push(format!("{}/.Trash", crate::text::home()));
        assert!(hidden_notes(&s)[2].contains("Full Disk Access"));
        s.unreadable = ["/Users/Shared/x", "/Users/sam/Desktop", "/Users/sam/Documents", "/Users/zoe"].map(String::from).to_vec();
        assert!(hidden_notes(&s)[1].ends_with("in it too: sam, zoe"));
    }

    #[test]
    fn warns_about_snapshots_and_sizes_that_fall_short() {
        let mut s = snap(&example());
        assert!(snapshot_note(&s).is_none());
        s.disk.snapshots = vec!["com.apple.TimeMachine.2026-12-24-093011.local".into(), "com.apple.TimeMachine.2026-12-24-103012.local".into(), "other".into()];
        s.held = 3 * G;
        let note = snapshot_note(&s).unwrap();
        assert!(note.starts_with("There are 3 snapshots") && note.contains("3.0 GB is") && note.contains("made 2 of them (2026-12-24 09:30 to 2026-12-24 10:30)"), "{note}");
        s.disk.snapshots = vec!["é".repeat(20)];
        assert!(snapshot_note(&s).unwrap().starts_with("There is 1 snapshot"));
        s.unreadable = vec!["/Users/a/Library/Locked/deep".into()];
        let m = Map::new(&s, &Rules::new("/Users/a", "").unwrap());
        let partial: Vec<&str> = m.entries.iter().filter(|e| e.partial).map(|e| e.path.as_str()).collect();
        assert_eq!(partial, ["/", "/Users", "/Users/a", "/Users/a/Library"]);
    }

    #[test]
    fn overcounting_never_goes_negative() {
        let mut s = snap(&example());
        s.disk.data = 0;
        assert_eq!(Map::new(&s, &Rules::new("/Users/a", "").unwrap()).group_size(HIDDEN), 0);
    }

    #[test]
    fn changes_name_the_folder_that_moved() {
        let r = Rules::new("/Users/a", "").unwrap();
        let old = Map::new(&snap(&example()), &r);
        let mut now = example();
        for (p, gb, _) in now.iter_mut() {
            if ["/", "/Users", "/Users/a", "/Users/a/Documents", "/Users/a/Documents/app", "/Users/a/Documents/app/target"].contains(p) {
                *gb += 8;
            }
        }
        // Two neighbours that cancel out, so that their parent doesn't move at all.
        let swap: Vec<_> = now.iter().map(|&(p, gb, r)| (p, if p.ends_with("target") { gb + 3 } else if p.ends_with("vendor") { gb - 3 } else { gb }, r)).collect();
        let level = Map::new(&snap(&now), &r);
        let c = changes(&Map::new(&snap(&swap), &r), &level, G);
        assert_eq!(c, [("/Users/a/Documents/app/target".into(), 3 * G as i64), ("/Users/a/Documents/app/vendor".into(), -3 * G as i64)]);
        now.retain(|x| !x.0.contains(".cargo"));
        let c = changes(&Map::new(&snap(&now), &r), &old, G);
        assert_eq!(c, [("/Users/a/.cargo/reg".into(), -9 * G as i64), ("/Users/a/Documents/app/target".into(), 8 * G as i64)]);
    }
}
