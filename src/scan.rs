//! Reads a whole volume with getattrlistbulk(2), which returns many files per call along with the
//! facts a plain directory walk can't see: which files are clones, and what deleting one gives back.

use std::collections::HashMap;
use std::ffi::{CStr, CString, OsStr, OsString};
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::path::Path;
use std::sync::atomic::{AtomicU32, AtomicU64, Ordering::Relaxed};
use std::sync::{Condvar, Mutex};

const NAME: u32 = 0x1;
const DEVID: u32 = 0x2;
const OBJTYPE: u32 = 0x8;
const FLAGS: u32 = 0x40000;
const FILEID: u32 = 0x0200_0000;
const ERROR: u32 = 0x2000_0000;
const RETURNED: u32 = 0x8000_0000;
const DIR_MOUNTSTATUS: u32 = 0x4;
const FILE_LINKCOUNT: u32 = 0x1;
const FILE_ALLOCSIZE: u32 = 0x4;
const PRIVATESIZE: u32 = 0x8;
const CLONEID: u32 = 0x100;
const EXT_FLAGS: u32 = 0x200;
const CLONE_REFCNT: u32 = 0x1000;
const OPT_NOFOLLOW: u64 = 0x1;
const OPT_EXTENDED: u64 = 0x20;
const VDIR: u32 = 2;
const COMPRESSED: u32 = 0x20;
const DATALESS: u32 = 0x4000_0000;
const MAY_SHARE_BLOCKS: u64 = 0x1;
const SHARES_ALL_BLOCKS: u64 = 0x40;

#[repr(C)]
#[derive(Default, Clone, Copy)]
struct AttrList {
    count: u16,
    reserved: u16,
    common: u32,
    vol: u32,
    dir: u32,
    file: u32,
    ext: u32,
}

extern "C" {
    fn getattrlistat(fd: i32, path: *const libc::c_char, list: *const AttrList, buf: *mut Private, size: usize, options: libc::c_ulong) -> i32;
    fn getattrlistbulk(fd: i32, list: *const AttrList, buf: *mut u8, size: usize, options: u64) -> i32;
    fn setiopolicy_np(kind: i32, scope: i32, policy: i32) -> i32;
    fn pthread_set_qos_class_self_np(class: u32, priority: i32) -> i32;
}

#[repr(C, packed(4))]
#[derive(Default)]
struct Private {
    len: u32,
    bytes: u64,
}

/// Open a folder. macOS refuses paths of 1,024 bytes or more, so those are walked in steps.
fn open_dir(path: &CStr) -> i32 {
    let how = libc::O_RDONLY | libc::O_DIRECTORY | libc::O_NOFOLLOW | libc::O_CLOEXEC;
    let limit = libc::PATH_MAX as usize - 1;
    let mut rest = path.to_bytes();
    let mut at = libc::AT_FDCWD;
    loop {
        let cut = if rest.len() <= limit { rest.len() } else { rest[..limit].iter().rposition(|&c| c == b'/').unwrap_or(limit) };
        let step = CString::new(&rest[..cut]).unwrap_or_default();
        let fd = unsafe { libc::openat(at, step.as_ptr(), how) };
        if at != libc::AT_FDCWD {
            unsafe { libc::close(at) };
        }
        if fd < 0 || cut == rest.len() {
            return fd;
        }
        (at, rest) = (fd, &rest[cut + 1..]);
    }
}

/// What deleting this file alone frees. Working that out is slow, so only files that share are asked.
fn private_size(fd: i32, name: &[u8]) -> Option<u64> {
    let name = CString::new(name).ok()?;
    let want = AttrList { count: 5, ext: PRIVATESIZE, ..Default::default() };
    let mut out = Private::default();
    let size = std::mem::size_of::<Private>();
    let ok = unsafe { getattrlistat(fd, name.as_ptr(), &want, &mut out, size, OPT_EXTENDED | OPT_NOFOLLOW) } == 0;
    (ok && out.len as usize == size).then_some(out.bytes)
}

/// One folder. Sizes cover everything below it once `scan` returns.
#[derive(Clone)]
pub struct Dir {
    pub parent: u32,
    pub name: OsString,
    /// Bytes on disk. Clones and hard links count once, at the original.
    pub size: u64,
    /// Bytes that deleting this would give back.
    pub frees: u64,
    pub files: u64,
    /// What is directly in it, such as a git repository: see spare::mark.
    pub marks: u16,
}

/// A file big enough to list by itself.
pub struct Big {
    pub dir: u32,
    pub name: OsString,
    pub size: u64,
    pub frees: u64,
}

#[derive(Default)]
pub struct Tree {
    /// Folders; a parent always comes before its children and the first is the root.
    pub dirs: Vec<Dir>,
    pub big: Vec<Big>,
    pub unreadable: Vec<u32>,
    /// Files and folders that macOS gave an error for instead of a size.
    pub failed: Vec<(u32, OsString)>,
    /// Bytes that a snapshot, and nothing else, would keep after deleting.
    pub held: u64,
    /// Bytes that clones would add if each copy counted in full.
    pub clones_saved: u64,
    /// Bytes that files share with an edited copy. macOS doesn't say with which, so they may be counted twice.
    pub partly: u64,
}

/// A file that shares its blocks with others: a hard link (same id) or a full clone (same clone id).
struct Shared {
    key: (bool, u64),
    id: u64,
    dir: u32,
    name: OsString,
    size: u64,
    /// Bytes this file shares with nothing else, as macOS reports it.
    private: u64,
    /// How many names or clones exist on the whole volume.
    total: u32,
}

#[derive(Default)]
struct Found {
    dirs: Vec<(u32, Dir)>,
    big: Vec<Big>,
    shared: Vec<Shared>,
    unreadable: Vec<u32>,
    failed: Vec<(u32, OsString)>,
    held: u64,
    partly: u64,
}

struct Queue {
    jobs: Mutex<(Vec<(u32, CString)>, usize)>, // folders to read, and how many threads are reading one
    more: Condvar,
}

pub struct Progress {
    pub files: AtomicU64,
}

/// Files of `big` bytes or more are listed by themselves; everything else is counted in its folder.
/// `held` also works out what only snapshots would keep, which takes longer.
pub fn scan(root: &Path, big: u64, threads: usize, held: bool, progress: &Progress) -> std::io::Result<Tree> {
    // Looking must never download anything: leave files that live only in iCloud alone.
    unsafe { setiopolicy_np(3, 0, 1) };
    let start = CString::new(root.as_os_str().as_bytes())?;
    let mut st: libc::stat = unsafe { std::mem::zeroed() };
    if unsafe { libc::stat(start.as_ptr(), &mut st) } != 0 {
        return Err(std::io::Error::last_os_error());
    }
    let queue = Queue { jobs: Mutex::new((vec![(0, start)], 0)), more: Condvar::new() };
    let next = AtomicU32::new(1);
    let mut all = Found::default();
    all.dirs.push((0, Dir { parent: 0, name: root.as_os_str().into(), size: 0, frees: 0, files: 0, marks: 0 }));
    std::thread::scope(|s| {
        let workers: Vec<_> = (0..threads).map(|_| s.spawn(|| worker(&queue, &next, st.st_dev, big, held, progress))).collect();
        for w in workers {
            let mut f = w.join().expect("scan thread");
            all.dirs.append(&mut f.dirs);
            all.big.append(&mut f.big);
            all.shared.append(&mut f.shared);
            all.unreadable.append(&mut f.unreadable);
            all.failed.append(&mut f.failed);
            all.held += f.held;
            all.partly += f.partly;
        }
    });
    if all.unreadable.contains(&0) {
        return Err(std::io::Error::other("macOS would not list it. whydisk needs macOS 14 or newer"));
    }
    Ok(finish(all, next.into_inner() as usize, big))
}

fn worker(queue: &Queue, next: &AtomicU32, dev: i32, big: u64, held: bool, progress: &Progress) -> Found {
    unsafe { pthread_set_qos_class_self_np(0x11, 0) }; // "utility": give way to whatever the user is doing
    let mut out = Found::default();
    let mut buf = vec![0u8; 256 * 1024];
    loop {
        let (id, path) = {
            let mut q = queue.jobs.lock().unwrap();
            loop {
                if let Some(job) = q.0.pop() {
                    q.1 += 1;
                    break job;
                }
                if q.1 == 0 {
                    queue.more.notify_all();
                    return out;
                }
                q = queue.more.wait(q).unwrap();
            }
        };
        let kids = read_dir(id, &path, next, dev, big, held, &mut buf, &mut out, progress);
        let mut q = queue.jobs.lock().unwrap();
        q.0.extend(kids);
        q.1 -= 1;
        queue.more.notify_all();
    }
}

struct Reader<'a> {
    at: &'a [u8],
}
impl Reader<'_> {
    fn u32(&mut self) -> u32 {
        let v = u32::from_ne_bytes(self.at[..4].try_into().unwrap());
        self.at = &self.at[4..];
        v
    }
    fn u64(&mut self) -> u64 {
        let v = u64::from_ne_bytes(self.at[..8].try_into().unwrap());
        self.at = &self.at[8..];
        v
    }
}

#[allow(clippy::too_many_arguments)]
fn read_dir(id: u32, path: &CStr, next: &AtomicU32, dev: i32, big: u64, held: bool, buf: &mut [u8], out: &mut Found, progress: &Progress) -> Vec<(u32, CString)> {
    let mut kids = Vec::new();
    let fd = open_dir(path);
    if fd < 0 {
        out.unreadable.push(id);
        return kids;
    }
    let want = AttrList {
        count: 5,
        common: RETURNED | ERROR | NAME | DEVID | OBJTYPE | FLAGS | FILEID,
        dir: DIR_MOUNTSTATUS,
        file: FILE_LINKCOUNT | FILE_ALLOCSIZE,
        ext: CLONEID | EXT_FLAGS | CLONE_REFCNT | if held { PRIVATESIZE } else { 0 },
        ..Default::default()
    };
    let (mut size, mut frees, mut files, mut marks) = (0u64, 0u64, 0u64, 0u16);
    loop {
        let n = unsafe { getattrlistbulk(fd, &want, buf.as_mut_ptr(), buf.len(), OPT_EXTENDED) };
        if n < 0 {
            out.unreadable.push(id);
        }
        if n <= 0 {
            break;
        }
        let mut entry = &buf[..];
        for _ in 0..n {
            let len = u32::from_ne_bytes(entry[..4].try_into().unwrap()) as usize;
            let mut r = Reader { at: &entry[4..len] };
            let (common, _vol, dir, file, ext) = (r.u32(), r.u32(), r.u32(), r.u32(), r.u32());
            let error = if common & ERROR != 0 { r.u32() } else { 0 };
            let mut name: &[u8] = b"";
            if common & NAME != 0 {
                let base = r.at;
                let (offset, length) = (r.u32() as usize, r.u32() as usize);
                name = &base[offset..offset + length.saturating_sub(1)];
            }
            let device = if common & DEVID != 0 { r.u32() as i32 } else { dev };
            let kind = if common & OBJTYPE != 0 { r.u32() } else { 0 };
            let flags = if common & FLAGS != 0 { r.u32() } else { 0 };
            let file_id = if common & FILEID != 0 { r.u64() } else { 0 };
            entry = &entry[len..];
            if error != 0 {
                out.failed.push((id, OsStr::from_bytes(name).into()));
                continue;
            }
            marks |= crate::spare::mark(name);
            if kind == VDIR {
                let mount = if dir & DIR_MOUNTSTATUS != 0 { r.u32() } else { 0 };
                if mount != 0 || device != dev {
                    continue; // another volume, or one that would be mounted by looking
                }
                let kid = next.fetch_add(1, Relaxed);
                out.dirs.push((kid, Dir { parent: id, name: OsStr::from_bytes(name).into(), size: 0, frees: 0, files: 0, marks: 0 }));
                if flags & DATALESS == 0 {
                    let mut full = path.to_bytes().to_vec();
                    if full.last() != Some(&b'/') {
                        full.push(b'/');
                    }
                    full.extend_from_slice(name);
                    kids.push((kid, CString::new(full).unwrap()));
                }
                continue;
            }
            let links = if file & FILE_LINKCOUNT != 0 { r.u32() } else { 1 };
            let bytes = if file & FILE_ALLOCSIZE != 0 { r.u64() } else { 0 };
            let private = if ext & PRIVATESIZE != 0 { r.u64() } else { bytes };
            let clone = if ext & CLONEID != 0 { r.u64() } else { 0 };
            let ext_flags = if ext & EXT_FLAGS != 0 { r.u64() } else { 0 };
            let clones = if ext & CLONE_REFCNT != 0 { r.u32() } else { 1 };
            // macOS reports 0 private bytes for its compressed files, so only believe it for files that share.
            // For the rest, anything less than the whole file means a snapshot has it too. Snapshots expire, so
            // that is counted apart.
            let shares = ext_flags & (MAY_SHARE_BLOCKS | SHARES_ALL_BLOCKS) != 0;
            let private = if shares {
                private_size(fd, name).unwrap_or(0).min(bytes)
            } else {
                if held && flags & COMPRESSED == 0 && links == 1 {
                    out.held += bytes.saturating_sub(private);
                }
                bytes
            };
            files += 1;
            if bytes == 0 {
                continue;
            }
            let key = if links > 1 {
                Some(((false, file_id), links))
            } else if clone != 0 && (clones > 1 || ext_flags & SHARES_ALL_BLOCKS != 0) {
                Some(((true, clone), clones))
            } else {
                None
            };
            if let Some((key, total)) = key {
                out.shared.push(Shared { key, id: file_id, dir: id, name: OsStr::from_bytes(name).into(), size: bytes, private, total });
                continue;
            }
            if shares {
                out.partly += bytes - private;
            }
            size += bytes;
            frees += private;
            if bytes >= big {
                out.big.push(Big { dir: id, name: OsStr::from_bytes(name).into(), size: bytes, frees: private });
            }
        }
    }
    unsafe { libc::close(fd) };
    progress.files.fetch_add(files, Relaxed);
    out.dirs.push((id, Dir { parent: u32::MAX, name: OsString::new(), size, frees, files, marks }));
    kids
}

fn finish(mut all: Found, count: usize, big: u64) -> Tree {
    let mut dirs = vec![Dir { parent: 0, name: OsString::new(), size: 0, frees: 0, files: 0, marks: 0 }; count];
    for (id, d) in all.dirs {
        let slot = &mut dirs[id as usize];
        if d.parent == u32::MAX {
            (slot.size, slot.frees, slot.files, slot.marks) = (d.size, d.frees, d.files, d.marks); // what read_dir added up
        } else {
            (slot.parent, slot.name) = (d.parent, d.name);
        }
    }
    let mut depth = vec![0u32; count];
    for i in 1..count {
        depth[i] = depth[dirs[i].parent as usize] + 1;
    }
    // Shared blocks count once, at the file with the lowest id: that is the oldest, so usually the
    // original, and it stays the same from scan to scan. Deleting one clone frees what is private to it;
    // the shared rest, or a hard-linked file, is freed only by a folder that holds every copy.
    let mut groups: HashMap<(bool, u64), Vec<Shared>> = HashMap::new();
    for s in all.shared.drain(..) {
        groups.entry(s.key).or_default().push(s);
    }
    let mut clones_saved = 0;
    for ((is_clone, _), mut g) in groups {
        if g.len() > 1 {
            g.sort_by(|a, b| a.id.cmp(&b.id).then_with(|| path_of(&dirs, a.dir).cmp(&path_of(&dirs, b.dir))).then_with(|| a.name.cmp(&b.name)));
        }
        let whole = g.len() > 1 && g.len() as u32 >= g[0].total;
        let alone = |s: &Shared| if is_clone { s.private } else { 0 };
        for s in &g {
            dirs[s.dir as usize].frees += alone(s);
        }
        let first = &g[0];
        dirs[first.dir as usize].size += first.size;
        if is_clone {
            clones_saved += g[1..].iter().map(|s| s.size).sum::<u64>();
        }
        if whole {
            let mut top = first.dir;
            for s in &g[1..] {
                top = common(&dirs, &depth, top, s.dir);
            }
            let counted: u64 = g.iter().map(alone).sum();
            dirs[top as usize].frees += (if is_clone { first.size } else { first.private }).saturating_sub(counted);
        }
        if first.size >= big {
            all.big.push(Big { dir: first.dir, name: first.name.clone(), size: first.size, frees: alone(first) });
        }
    }
    for i in (1..count).rev() {
        let (size, frees, files, parent) = (dirs[i].size, dirs[i].frees, dirs[i].files, dirs[i].parent as usize);
        dirs[parent].size += size;
        dirs[parent].frees += frees;
        dirs[parent].files += files;
    }
    Tree { dirs, big: all.big, unreadable: all.unreadable, failed: all.failed, held: all.held, partly: all.partly, clones_saved }
}

fn common(dirs: &[Dir], depth: &[u32], mut a: u32, mut b: u32) -> u32 {
    while a != b {
        if depth[a as usize] >= depth[b as usize] {
            a = dirs[a as usize].parent;
        } else {
            b = dirs[b as usize].parent;
        }
    }
    a
}

/// A folder's path below the root, which itself is "/".
pub fn path_of(dirs: &[Dir], mut id: u32) -> OsString {
    let mut parts = Vec::new();
    while id != 0 {
        parts.push(dirs[id as usize].name.as_bytes());
        id = dirs[id as usize].parent;
    }
    let mut out = Vec::new();
    for p in parts.iter().rev() {
        out.push(b'/');
        out.extend_from_slice(p);
    }
    if out.is_empty() {
        out.push(b'/');
    }
    OsString::from_vec(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{fs, process::Command};

    const MB: u64 = 1 << 20;

    fn write(p: &Path, mb: u64) {
        let mut x = 0x9E37_79B9_7F4A_7C15u64;
        let data: Vec<u8> = (0..mb * MB / 8).flat_map(|_| { x ^= x << 13; x ^= x >> 7; x ^= x << 17; x.to_ne_bytes() }).collect();
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(p, data).unwrap();
        fs::File::open(p).unwrap().sync_all().unwrap();
    }

    fn clone(a: &Path, b: &Path) {
        fs::create_dir_all(b.parent().unwrap()).unwrap();
        assert!(Command::new("cp").arg("-c").args([a, b]).status().unwrap().success());
    }

    fn at(t: &Tree, p: &str) -> (u64, u64) {
        let i = (0..t.dirs.len()).find(|&i| path_of(&t.dirs, i as u32) == p).expect(p);
        (t.dirs[i].size / MB, t.dirs[i].frees / MB)
    }

    #[test]
    fn shared_files_count_once() {
        let root = std::env::temp_dir().join(format!("whydisk-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        write(&root.join("orig/x"), 24);
        clone(&root.join("orig/x"), &root.join("copy/x"));
        write(&root.join("hard/a"), 10);
        fs::hard_link(root.join("hard/a"), root.join("hard/b")).unwrap();
        write(&root.join("pair/one/c"), 6);
        clone(&root.join("pair/one/c"), &root.join("pair/two/c"));
        write(&root.join("split/a"), 4);
        fs::create_dir_all(root.join("other")).unwrap();
        fs::hard_link(root.join("split/a"), root.join("other/a")).unwrap();
        fs::write(root.join("orig/Cargo.toml"), "").unwrap();
        fs::create_dir_all(root.join("locked/in")).unwrap();
        fs::set_permissions(root.join("locked"), std::os::unix::fs::PermissionsExt::from_mode(0o000)).unwrap();
        let t = scan(&root, 20 * MB, 3, true, &Progress { files: AtomicU64::new(0) }).unwrap();
        fs::set_permissions(root.join("locked"), std::os::unix::fs::PermissionsExt::from_mode(0o700)).unwrap();
        fs::remove_dir_all(&root).unwrap();
        assert_eq!(at(&t, "/"), (44, 44), "everything once, and deleting it all frees it all");
        assert_eq!(at(&t, "/orig"), (24, 0), "the original holds the size, but a clone still needs the blocks");
        assert_eq!(at(&t, "/copy"), (0, 0));
        assert_eq!(at(&t, "/hard"), (10, 10), "both names are inside, so deleting the folder frees the file");
        assert_eq!(at(&t, "/pair"), (6, 6), "both clones are inside");
        assert_eq!(at(&t, "/pair/one").1 + at(&t, "/pair/two").1, 0);
        assert_eq!(at(&t, "/split").0 + at(&t, "/other").0, 4);
        assert_eq!(at(&t, "/split").1 + at(&t, "/other").1, 0, "the other name keeps the file alive");
        assert_eq!((t.clones_saved / MB, t.partly / MB), (30, 0));
        assert_eq!(t.big.len(), 1);
        assert_eq!(t.dirs[0].files, 9);
        assert!(t.failed.is_empty() && t.unreadable.len() == 1, "the locked folder is reported");
        assert!(t.held < MB, "no snapshot on this disk should be holding files made a moment ago");
        assert_eq!(t.dirs.iter().filter(|d| d.marks == crate::spare::RUST).count(), 1);
    }

    #[test]
    fn edited_copies_deep_folders_and_refusals() {
        use std::io::{Seek, Write};
        let root = std::env::temp_dir().canonicalize().unwrap().join(format!("whydisk-deep-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        write(&root.join("vm/base"), 12);
        clone(&root.join("vm/base"), &root.join("vm/edited"));
        let mut f = fs::OpenOptions::new().write(true).open(root.join("vm/edited")).unwrap();
        f.seek(std::io::SeekFrom::Start(MB)).unwrap();
        f.write_all(&vec![7; 2 * MB as usize]).unwrap();
        f.sync_all().unwrap();
        // Deeper than any path macOS accepts, so it is built by stepping down.
        let script = "import os,sys; os.chdir(sys.argv[1]); n='d'*200\nfor i in range(12): os.mkdir(n); os.chdir(n)\nopen('big','wb').write(os.urandom(5<<20)); os.sync()";
        assert!(Command::new("python3").args(["-c", script]).arg(&root).status().unwrap().success());
        let t = scan(&root, 20 * MB, 3, false, &Progress { files: AtomicU64::new(0) }).unwrap();
        assert!(Command::new("rm").arg("-rf").arg(&root).status().unwrap().success());
        assert_eq!((t.dirs[0].files, t.unreadable.len()), (3, 0));
        assert_eq!(at(&t, "/").0, 12 + 12 + 5, "an edited copy counts in full");
        assert_eq!(t.partly / MB, 20, "and the report can say how much that may overstate");
        assert_eq!(at(&t, "/vm").1, 4, "only what each has alone is promised");

        fs::create_dir_all(&root).unwrap();
        fs::set_permissions(&root, std::os::unix::fs::PermissionsExt::from_mode(0o000)).unwrap();
        let refused = scan(&root, 20 * MB, 1, false, &Progress { files: AtomicU64::new(0) }).err();
        fs::set_permissions(&root, std::os::unix::fs::PermissionsExt::from_mode(0o700)).unwrap();
        fs::remove_dir_all(&root).unwrap();
        assert!(refused.is_some_and(|e| e.to_string().contains("macOS 14")), "nothing read must not look like an empty disk");
    }
}
