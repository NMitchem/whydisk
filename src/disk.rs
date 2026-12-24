//! What only macOS or Docker can tell us: volumes, free space, and what is inside Docker's disk image.

use serde::{Deserialize, Serialize};
use std::io::{Read, Write};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

pub const DATA: &str = "/System/Volumes/Data";

#[derive(Serialize, Deserialize, Clone, Default)]
pub struct Disk {
    pub capacity: u64,
    pub free: u64,
    /// Used by the Data volume, where everything of yours lives.
    pub data: u64,
    pub volumes: Vec<Volume>,
    /// Names of the snapshots of the Data volume. They keep the space of files deleted after they were made.
    #[serde(default)]
    pub snapshots: Vec<String>,
}

#[derive(Serialize, Deserialize, Clone)]
pub struct Volume {
    pub name: String,
    pub role: String,
    pub used: u64,
}

#[derive(Serialize, Deserialize, Clone)]
pub struct DockerPart {
    pub kind: String,
    pub size: u64,
    /// What Docker itself calls reclaimable. That only means no container uses it now.
    pub unused: u64,
}

/// Where the volume that holds this path is mounted. The system and Data volumes share a device number,
/// so that can't tell them apart.
pub fn volume_of(path: &str) -> Option<String> {
    let path = std::ffi::CString::new(path).ok()?;
    let mut st: libc::statfs = unsafe { std::mem::zeroed() };
    (unsafe { libc::statfs(path.as_ptr(), &mut st) } == 0).then(|| unsafe { std::ffi::CStr::from_ptr(st.f_mntonname.as_ptr()) }.to_string_lossy().into_owned())
}

/// Run a command, feed it `input`, and give up after `limit`.
pub fn run(cmd: &str, args: &[&str], input: &[u8], limit: Duration) -> Option<Vec<u8>> {
    let end = Instant::now() + limit;
    let mut child = Command::new(cmd).args(args).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn().ok()?;
    let (mut stdin, mut stdout) = (child.stdin.take()?, child.stdout.take()?);
    let input = input.to_vec();
    std::thread::spawn(move || stdin.write_all(&input));
    let (tell, heard) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let mut out = Vec::new();
        let read = stdout.read_to_end(&mut out);
        let _ = tell.send(read.is_ok().then_some(out));
    });
    let ok = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status.success(),
            Ok(None) if Instant::now() < end => std::thread::sleep(Duration::from_millis(10)),
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return None;
            }
        }
    };
    // It may have left something running that still holds its output open.
    let out = heard.recv_timeout(end.saturating_duration_since(Instant::now()).max(Duration::from_millis(100))).ok()??;
    ok.then_some(out)
}

// By full path, because an agent's PATH may not have them.
const DISKUTIL: &str = "/usr/sbin/diskutil";
const PLUTIL: &str = "/usr/bin/plutil";

/// One value from a property list.
pub fn plist_value(key: &str, plist: &[u8], limit: Duration) -> Option<String> {
    let out = run(PLUTIL, &["-extract", key, "raw", "-o", "-", "-"], plist, limit)?;
    Some(String::from_utf8_lossy(&out).trim().to_string())
}

pub fn read() -> Result<Disk, String> {
    let limit = Duration::from_secs(30);
    let json = |plist: Vec<u8>| run(PLUTIL, &["-convert", "json", "-o", "-", "-"], &plist, limit);
    let info = run(DISKUTIL, &["info", "-plist", DATA], b"", limit).ok_or("diskutil could not describe this disk")?;
    let container = plist_value("APFSContainerReference", &info, limit).ok_or("this Mac's disk is not APFS")?;
    let device = plist_value("DeviceIdentifier", &info, limit).ok_or("diskutil did not name the Data volume")?;
    let list = run(DISKUTIL, &["apfs", "list", "-plist", &container], b"", limit).and_then(json).ok_or("diskutil could not list the volumes")?;
    let mut disk = parse(&list, &device).ok_or("diskutil's answer was not what whydisk expects")?;
    let list = run(DISKUTIL, &["apfs", "listSnapshots", "-plist", DATA], b"", limit).and_then(json);
    disk.snapshots = snapshots(&list.unwrap_or_default());
    Ok(disk)
}

fn snapshots(json: &[u8]) -> Vec<String> {
    let v: serde_json::Value = serde_json::from_slice(json).unwrap_or_default();
    let mut names: Vec<String> = v["Snapshots"].as_array().into_iter().flatten().filter_map(|s| Some(s["SnapshotName"].as_str()?.to_string())).collect();
    names.sort();
    names
}

/// `device` is the Data volume this Mac is running from. Another macOS on the same disk has its own.
fn parse(json: &[u8], device: &str) -> Option<Disk> {
    let v: serde_json::Value = serde_json::from_slice(json).ok()?;
    let c = v["Containers"].get(0)?;
    let mut disk = Disk { capacity: c["CapacityCeiling"].as_u64()?, free: c["CapacityFree"].as_u64()?, ..Default::default() };
    let mut found = false;
    for v in c["Volumes"].as_array()? {
        let used = v["CapacityInUse"].as_u64().unwrap_or(0);
        if v["DeviceIdentifier"].as_str() == Some(device) {
            (disk.data, found) = (used, true);
        } else {
            let role = v["Roles"].get(0).and_then(|r| r.as_str()).unwrap_or("").to_string();
            disk.volumes.push(Volume { name: v["Name"].as_str().unwrap_or("").into(), role, used });
        }
    }
    found.then_some(disk)
}

pub fn docker() -> Vec<DockerPart> {
    if !docker_is_here(std::env::var("DOCKER_HOST").ok()) {
        return vec![];
    }
    let out = run("docker", &["system", "df", "--format", "{{json .}}"], b"", Duration::from_secs(20)).unwrap_or_default();
    String::from_utf8_lossy(&out).lines().filter_map(docker_line).collect()
}

/// Docker's command may be set to talk to a server. What is on that server is not on this disk.
fn docker_is_here(host: Option<String>) -> bool {
    let host = host.filter(|h| !h.is_empty()).or_else(|| {
        let out = run("docker", &["context", "inspect", "--format", "{{.Endpoints.docker.Host}}"], b"", Duration::from_secs(10))?;
        Some(String::from_utf8_lossy(&out).trim().to_string())
    });
    host.is_some_and(|h| h.starts_with("unix://"))
}

fn docker_line(line: &str) -> Option<DockerPart> {
    let v: serde_json::Value = serde_json::from_str(line).ok()?;
    let bytes = |k: &str| {
        let s = v[k].as_str()?;
        let end = s.find(|c: char| !c.is_ascii_digit() && c != '.')?;
        let unit = match s[end..].trim_start().chars().next()? {
            'k' | 'K' => 1e3,
            'M' => 1e6,
            'G' => 1e9,
            'T' => 1e12,
            _ => 1.0,
        };
        Some((s[..end].parse::<f64>().ok()? * unit) as u64)
    };
    Some(DockerPart { kind: v["Type"].as_str()?.into(), size: bytes("Size")?, unused: bytes("Reclaimable").unwrap_or(0) })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn our_data_volume_is_told_from_another_macos() {
        let d = parse(br#"{"Containers":[{"CapacityCeiling":100,"CapacityFree":7,"Volumes":[
            {"Name":"Macintosh HD - Data","DeviceIdentifier":"disk3s5","Roles":["Data"],"CapacityInUse":60},
            {"Name":"Beta - Data","DeviceIdentifier":"disk3s9","Roles":["Data"],"CapacityInUse":25},
            {"Name":"Macintosh HD","Roles":["System"],"CapacityInUse":12},{"Name":"Extra","Roles":[],"CapacityInUse":3}]}]}"#, "disk3s5").unwrap();
        assert_eq!((d.data, d.free, d.volumes.len(), d.volumes[0].role.as_str(), d.volumes[2].role.as_str()), (60, 7, 3, "Data", ""));
        assert!(parse(b"{}", "disk3s5").is_none());
    }

    #[test]
    fn snapshots_are_listed() {
        let two = br#"{"Snapshots":[{"SnapshotName":"com.apple.TimeMachine.2026-12-24-103012.local","Purgeable":true},{"SnapshotName":"com.apple.TimeMachine.2026-12-24-093011.local"}]}"#;
        assert_eq!(snapshots(two), ["com.apple.TimeMachine.2026-12-24-093011.local", "com.apple.TimeMachine.2026-12-24-103012.local"]);
        assert!(snapshots(br#"{"Snapshots":[]}"#).is_empty() && snapshots(b"").is_empty());
    }

    #[test]
    fn docker_sizes() {
        let p = docker_line(r#"{"Type":"Images","Size":"19.7GB","Reclaimable":"16.07GB (81%)","Active":"5"}"#).unwrap();
        assert_eq!((p.size, p.unused), (19_700_000_000, 16_070_000_000));
        assert_eq!(docker_line(r#"{"Type":"Containers","Size":"0B","Reclaimable":"0B"}"#).unwrap().size, 0);
        assert!(docker_line("Cannot connect to the Docker daemon").is_none());
    }

    #[test]
    fn a_stuck_command_is_given_up() {
        let t = Instant::now();
        assert!(run("sleep", &["20"], b"", Duration::from_millis(200)).is_none());
        // One that ends but leaves a child holding its output is given up too.
        assert!(run("sh", &["-c", "sleep 20 & echo hi"], b"", Duration::from_millis(300)).is_none());
        assert!(t.elapsed() < Duration::from_secs(5));
        assert_eq!(run("cat", &[], b"through", Duration::from_secs(5)).unwrap(), b"through");
    }

    #[test]
    fn a_server_is_not_this_disk() {
        for (host, here) in [("unix:///var/run/docker.sock", true), ("ssh://me@server", false), ("tcp://10.0.0.5:2376", false)] {
            assert_eq!(docker_is_here(Some(host.into())), here, "{host}");
        }
    }
}
