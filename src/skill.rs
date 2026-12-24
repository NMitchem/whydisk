//! Puts the skill where coding agents look for it.

use crate::text::{home, short};
use std::path::{Path, PathBuf};

const SKILL: &str = include_str!("../skills/whydisk/SKILL.md");
const MARK: &str = "Installed by \"whydisk skill install\"";

/// Claude Code reads the first, and Codex, OpenCode, Pi and others the second.
fn places(home: &Path) -> Vec<PathBuf> {
    [".claude", ".agents"].iter().map(|d| home.join(d).join("skills/whydisk/SKILL.md")).collect()
}

pub fn run(what: &str) -> Result<String, String> {
    change(Path::new(&home()), what == "install")
}

fn change(home: &Path, install: bool) -> Result<String, String> {
    let mut said = String::new();
    for path in places(home) {
        let name = short(&path.to_string_lossy());
        let now = std::fs::read_to_string(&path).ok();
        if now.as_ref().is_some_and(|t| !t.contains(MARK)) {
            said += &format!("Left alone, because whydisk didn't write it: {name}\n");
            continue;
        }
        let dir = path.parent().unwrap_or(home);
        let done = if install {
            std::fs::create_dir_all(dir).and_then(|_| std::fs::write(&path, SKILL))
        } else if now.is_some() {
            std::fs::remove_file(&path).map(|_| drop(std::fs::remove_dir(dir))) // the folder stays if it holds anything else
        } else {
            continue;
        };
        done.map_err(|e| format!("{name}: {e}"))?;
        said += &format!("{} {name}\n", if install { "Installed" } else { "Removed" });
    }
    if said.is_empty() {
        said = "Nothing to remove.\n".into();
    }
    Ok(said)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn installs_updates_removes_and_respects_other_files() {
        assert!(SKILL.contains(MARK) && SKILL.starts_with("---\nname: whydisk\ndescription: Use when"));
        let home = std::env::temp_dir().join(format!("whydisk-skill-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&home);
        let [claude, agents] = <[PathBuf; 2]>::try_from(places(&home)).unwrap();
        change(&home, true).unwrap();
        std::fs::write(&claude, format!("old {MARK}")).unwrap();
        std::fs::write(&agents, "my own version").unwrap();
        assert!(change(&home, true).unwrap().contains("Left alone"));
        assert_eq!(std::fs::read_to_string(&claude).unwrap(), SKILL);
        change(&home, false).unwrap();
        assert!(!claude.exists() && !claude.parent().unwrap().exists());
        assert_eq!(std::fs::read_to_string(&agents).unwrap(), "my own version");
        std::fs::remove_dir_all(&home).unwrap();
    }
}
