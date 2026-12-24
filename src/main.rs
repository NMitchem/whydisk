#[cfg(not(target_os = "macos"))]
compile_error!("whydisk only works on macOS");

mod demo;
mod disk;
mod groups;
mod report;
mod scan;
mod skill;
mod spare;
mod store;
mod text;
mod view;

use report::Map;
use std::io::Write;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::Relaxed};

const HELP: &str = "\
whydisk: why is this Mac's disk full? It never deletes or changes your files.

  whydisk                scan the whole disk, then show what the space is for and what changed
  whydisk view           the last scan as a ring chart you can click through
                         (--scan: scan first, --still: no animation)
  whydisk --last         show the last scan again, instantly
  whydisk ls PATH [-n N] the biggest things in a folder, from the last scan
  whydisk spare [-n N]   what could go, what losing it costs, and how its owner clears it
  whydisk groups         how folders are grouped, and how to name your own groups
  whydisk guide          how a coding agent should use this
  whydisk skill install  tell your coding agents about it (or: skill remove)
  whydisk --version

  --json                 print JSON instead (with whydisk, --last, ls or spare)
  --demo                 use a made-up Mac instead of this one

\"size\" is space on disk, with clones and hard links counted once.
\"frees\" is what deleting it would give back.
";

fn main() {
    let code = match cli(std::env::args().skip(1).collect()) {
        Ok(text) => {
            let _ = std::io::stdout().write_all(text.as_bytes()); // a closed pipe is not worth a complaint
            0
        }
        Err(e) => {
            eprintln!("whydisk: {e}");
            1
        }
    };
    std::process::exit(code);
}

fn cli(args: Vec<String>) -> Result<String, String> {
    let (mut json, mut last, mut demo, mut still, mut again) = (false, false, false, false, false);
    let (mut n, mut words) = (None, Vec::new());
    let mut it = args.into_iter();
    while let Some(a) = it.next() {
        match a.as_str() {
            "--json" => json = true,
            "--last" => last = true,
            "--demo" => demo = true,
            "--still" => still = true,
            "--scan" => again = true,
            "-n" => n = Some(it.next().and_then(|v| v.parse().ok()).filter(|n: &usize| *n > 0).ok_or("-n needs a number")?),
            "-h" | "--help" => return Ok(HELP.into()),
            "-V" | "--version" => return Ok(concat!("whydisk ", env!("CARGO_PKG_VERSION"), "\n").into()),
            f if f.starts_with('-') && f.len() > 1 => return Err(format!("unknown option {f}. See whydisk --help")),
            _ => words.push(a),
        }
    }
    let rules = groups::Rules::load()?;
    let dir = store::folder();
    let words: Vec<&str> = words.iter().map(String::as_str).collect();
    match words[..] {
        [] | ["scan"] => {
            let mut scans = if demo { vec![demo::snapshot()] } else { store::recent(&dir, if last { 2 } else { 1 }) };
            if last || demo {
                if scans.is_empty() {
                    return Err("no saved scan yet. Run whydisk first".into());
                }
            } else {
                scans.insert(0, scan_and_save(&dir)?);
            }
            let maps: Vec<Map> = scans.iter().map(|s| Map::new(s, &rules)).collect();
            let old = scans.get(1).zip(maps.get(1));
            let spares = spare::find(&scans[0], &maps[0], &rules);
            Ok(if json { pretty(&report::as_json(&scans[0], &maps[0], old, &spares)) } else { report::as_text(&scans[0], &maps[0], old, &spares) })
        }
        ["spare"] => {
            let s = if demo { Some(demo::snapshot()) } else { store::recent(&dir, 1).pop() }.ok_or("no saved scan yet. Run whydisk first")?;
            let spares = spare::find(&s, &Map::new(&s, &rules), &rules);
            Ok(if json { pretty(&spare::as_json(&s, &spares)) } else { spare::as_text(&s, &spares, n.unwrap_or(3)) })
        }
        ["view"] => {
            if unsafe { libc::isatty(0) & libc::isatty(1) } != 1 {
                return Err("view needs a terminal. For data, use whydisk --last --json".into());
            }
            let saved = if demo { Some(demo::snapshot()) } else if again { None } else { store::recent(&dir, 1).pop() };
            let s = saved.map_or_else(|| scan_and_save(&dir), Ok)?;
            view::show(&s, &Map::new(&s, &rules), still);
            Ok(String::new())
        }
        ["ls", path] => {
            let s = if demo { Some(demo::snapshot()) } else { store::recent(&dir, 1).pop() }.ok_or("no saved scan yet. Run whydisk first")?;
            ls(&s, path, n.unwrap_or(15), json, &rules)
        }
        ["ls"] => Err("ls needs a folder, such as whydisk ls ~/Library".into()),
        ["groups"] => Ok(explain_groups()),
        ["guide"] => Ok(include_str!("guide.md").into()),
        ["skill", what @ ("install" | "remove")] => skill::run(what),
        ["skill", ..] => Err("use whydisk skill install or whydisk skill remove".into()),
        _ => Err(format!("unknown command {}. See whydisk --help", words.join(" "))),
    }
}

fn pretty(v: &serde_json::Value) -> String {
    serde_json::to_string_pretty(v).unwrap_or_default() + "\n"
}

fn scan_and_save(dir: &str) -> Result<store::Snapshot, String> {
    let s = scan_with_progress()?;
    if let Err(e) = store::save(dir, &s) {
        eprintln!("whydisk: could not save this scan, so the next one can't show changes: {e}");
    }
    Ok(s)
}

fn scan_with_progress() -> Result<store::Snapshot, String> {
    let progress = scan::Progress { files: AtomicU64::new(0) };
    let done = AtomicBool::new(false);
    let tty = unsafe { libc::isatty(2) } == 1;
    std::thread::scope(|s| {
        s.spawn(|| {
            while tty && !done.load(Relaxed) {
                eprint!("\rScanning: {:.1}M files ", progress.files.load(Relaxed) as f64 / 1e6);
                std::thread::sleep(std::time::Duration::from_millis(200));
            }
            if tty {
                eprint!("\r\x1b[K");
            }
        });
        let out = store::take(&progress);
        done.store(true, Relaxed);
        out
    })
}

fn ls(s: &store::Snapshot, path: &str, n: usize, json: bool, rules: &groups::Rules) -> Result<String, String> {
    let m = Map::new(s, rules);
    let path = match path.strip_prefix('~') {
        Some(rest) if rest.is_empty() || rest.starts_with('/') => text::home() + rest, // a quoted "~"
        _ => path.to_string(),
    };
    let real = std::fs::canonicalize(&path).map_or(path, |p| p.to_string_lossy().into_owned());
    let real = real.strip_prefix(disk::DATA).filter(|r| r.starts_with('/')).unwrap_or(&real);
    if disk::volume_of(real).is_some_and(|v| v != disk::DATA) {
        return Err(format!("{} is on another volume, which whydisk doesn't scan", text::short(real)));
    }
    let locked = |p: &String| real.strip_prefix(p.as_str()).is_some_and(|r| r.is_empty() || r.starts_with('/'));
    if m.find(real).is_none() && s.unreadable.iter().any(locked) {
        return Err(format!("{} could not be read, so its size is unknown", text::short(real)));
    }
    let e = m.find(real).ok_or_else(|| format!("{} was under 20 MB, or not there, when it was scanned at {}", text::short(real), report::when(s.time)))?;
    let kids: Vec<_> = e.kids.iter().take(n).map(|&k| &m.entries[k]).collect();
    if json {
        return Ok(pretty(&serde_json::json!({ "scanned": report::when(s.time), "units": "bytes", "path": e.path, "size": e.size, "frees": e.frees, "at_least": e.partial,
            "listed_from": store::LISTED, "items": kids.iter().map(|k| serde_json::json!({ "path": k.path, "name": k.name, "folder": k.dir, "size": k.size, "frees": k.frees, "at_least": k.partial })).collect::<Vec<_>>() })));
    }
    let g = |b: u64| b as f64 / text::GB;
    let more = |partial: bool| if partial { "+" } else { " " };
    let mut o = format!("{}   (scanned {}; things under 20 MB are not listed)\n\n  size  frees\n{:6.1}{}{:6.1}  all of it\n", text::short(real), report::when(s.time), g(e.size), more(e.partial), g(e.frees));
    for k in &kids {
        o += &format!("{:6.1}{}{:6.1}  {}{}\n", g(k.size), more(k.partial), g(k.frees), k.name, if k.dir { "/" } else { "" });
    }
    if e.partial {
        o += "\n+ means at least: part of it could not be read.\n";
    }
    Ok(o)
}

fn explain_groups() -> String {
    let path = groups::config_path();
    let state = if std::path::Path::new(&path).exists() { "in use" } else { "not created yet" };
    format!(
        "Groups: {}.\n\nA folder with a .git in it is code. Folders of common tools are recognised. The rest of your\nhome folder is \"Your files\". To name something yourself, add it to this file ({state}):\n\n  {path}\n\n  keep = [\"~/clients\"]                     # never listed by whydisk spare; must come first\n\n  [[group]]\n  name = \"Benchmark runs\"\n  paths = [\"~/bench-runs\", \"/tmp/bench-*\"]   # \"*\" may end a path\n  inside = \"Code\"                            # optional; \"Your files\" if left out\n\nNew names apply to saved scans too, so whydisk --last shows them at once.\n",
        groups::GROUPS.iter().map(|g| g.0).collect::<Vec<_>>().join(", ")
    )
}
