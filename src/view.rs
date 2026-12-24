//! The last scan as an animated, clickable ring chart in the terminal. Real pixels where the
//! terminal speaks the kitty graphics protocol (Rex, Ghostty, kitty, WezTerm), half blocks elsewhere.

use crate::groups::GROUPS;
use crate::report::{docker_part, when, Map};
use crate::store::Snapshot;
use crate::text::{clean, clip, columns, gb, short, span, GB};
use std::collections::HashMap;
use std::io::{Read, Write};
use std::sync::atomic::{AtomicI32, Ordering::Relaxed};
use std::time::{Duration, Instant};

type Rgb = [f32; 3];
const SURFACE: Rgb = [25.0, 25.0, 25.0];
const INK: Rgb = [239.0, 239.0, 239.0];
const INK2: Rgb = [156.0, 156.0, 156.0];
const ROW: Rgb = [51.0, 51.0, 51.0];
const RINGS: usize = 5;
/// Steps around the circle, about four per pixel at the rim of a large pane.
const BINS: usize = 16384;
/// Slices narrower than this many columns are drawn as one block.
const THIN: f64 = 0.65;
const TAU: f64 = std::f64::consts::TAU;
const REST: &str = "smaller items";

struct Node {
    name: String,
    size: u64,
    path: String,
    group: usize,
    kids: Vec<usize>,
    parent: usize,
    depth: usize,
    x0: f64,
    x1: f64,
}

#[derive(Clone, Copy, PartialEq)]
struct Cell {
    /// '\0' is the second half of a wide character.
    ch: char,
    mark: char,
    fg: [u8; 3],
    bg: [u8; 3],
    link: i32,
}

/// Which node is where, per ring and step around the circle.
struct Rings {
    key: (f64, f64, f64, f64),
    ids: Vec<i32>,
    show: Vec<i32>,
    slab: Vec<bool>,
    edge: Vec<f32>,
    arc: Vec<f32>,
}

/// Where each pixel of an image size sits on the disc. Lengths are in columns.
struct Geometry {
    w: usize,
    h: usize,
    k: f32,
    at: Vec<u32>,
    rad: Vec<f32>,
    bin: Vec<u16>,
}

struct Pixels {
    size: (usize, usize),
    key: (f64, f64, f64, f64),
    at: Vec<u32>,
    cover: Vec<u8>,
}

struct View {
    title: String,
    note_right: String,
    free: String,
    nodes: Vec<Node>,
    levels: Vec<Vec<usize>>,
    base: Vec<Rgb>,
    color: Vec<Rgb>,
    focus: usize,
    pick: Option<usize>,
    dom: (f64, f64, f64),
    reveal: f64,
    message: String,
    size: (usize, usize),
    cell: (f64, f64),
    wide: bool,
    d: usize,
    left: usize,
    top: usize,
    r: f64,
    r0: f64,
    ring: f64,
    rings: Option<Rings>,
    geometry: HashMap<(usize, usize), Geometry>,
    /// Slice and coverage of each pixel, kept while only colors change.
    pixels: Option<Pixels>,
    hits: HashMap<usize, usize>,
    listing: (usize, usize),
}

fn mix(a: Rgb, b: Rgb, t: f32) -> Rgb {
    std::array::from_fn(|i| a[i] + (b[i] - a[i]) * t)
}
fn bytes(c: Rgb) -> [u8; 3] {
    c.map(|v| v.round() as u8)
}
fn ease(t: f64) -> f64 {
    let t = t.clamp(0.0, 1.0);
    if t < 0.5 { 4.0 * t.powi(3) } else { 1.0 - (2.0 - 2.0 * t).powi(3) / 2.0 }
}
fn ease_out(t: f64) -> f64 {
    1.0 - (1.0 - t.clamp(0.0, 1.0)).powi(3)
}

impl View {
    fn new(s: &Snapshot, m: &Map) -> View {
        let used = s.disk.capacity.saturating_sub(s.disk.free);
        let mut v = View {
            title: format!("Where {:.0} GB goes", used as f64 / GB),
            note_right: format!("{:.0} GB disk, {:.0} GB free, scanned {}", s.disk.capacity as f64 / GB, s.disk.free as f64 / GB, &when(s.time)[5..]),
            free: format!("{:.0} GB free", s.disk.free as f64 / GB),
            nodes: vec![], levels: vec![], base: vec![], color: vec![], focus: 0, pick: None, dom: (0.0, 1.0, 0.0), reveal: 1.0,
            message: String::new(), size: (0, 0), cell: (10.0, 20.0), wide: true, d: 16, left: 0, top: 2, r: 8.0, r0: 3.0, ring: 1.0,
            rings: None, geometry: HashMap::new(), pixels: None, hits: HashMap::new(), listing: (0, 0),
        };
        v.add("Used space", 0, "", 0, 0);
        let docker = docker_part(s, m);
        for (g, (name, _)) in GROUPS.iter().enumerate() {
            let parts = m.parts_of(g);
            let size = parts.iter().map(|p| p.size).sum::<u64>();
            if size == 0 {
                continue;
            }
            let group = v.add(name, size, "", g, 0);
            for p in &parts {
                let one = (p.roots.len() == 1).then(|| p.roots[0]);
                let id = if parts.len() == 1 && p.roots.is_empty() { group } else { v.add(&p.name, p.size, one.map_or("", |i| &m.entries[i].path), g, group) };
                if docker.is_some_and(|d| std::ptr::eq(*p, &m.parts[d])) {
                    let image = v.nodes[id].path.clone();
                    let mut inside: Vec<_> = s.docker.iter().collect();
                    inside.sort_by_key(|d| std::cmp::Reverse(d.size));
                    for d in inside {
                        v.add(&format!("{} ({} unused)", d.kind, gb(d.unused)), d.size, &image, g, id);
                    }
                    v.rest(id, "Docker overhead");
                    continue;
                }
                match one {
                    Some(i) => v.fill(m, i, id, g, 0),
                    None => p.roots.iter().for_each(|&i| v.folder(m, i, id, g, 0)),
                }
                v.rest(id, REST);
            }
        }
        v.nodes[0].size = v.nodes[0].kids.iter().map(|&k| v.nodes[k].size).sum();
        v.place(0, 0.0, 1.0, 0, 0);
        v.color = v.base.clone();
        v
    }

    fn add(&mut self, name: &str, size: u64, path: &str, group: usize, parent: usize) -> usize {
        let id = self.nodes.len();
        self.nodes.push(Node { name: clean(name), size, path: path.into(), group, kids: vec![], parent, depth: 0, x0: 0.0, x1: 0.0 });
        self.base.push(SURFACE);
        if id > 0 {
            self.nodes[parent].kids.push(id);
        }
        id
    }

    /// Add what the listed children don't cover, so every ring adds up to its parent.
    fn rest(&mut self, id: usize, name: &str) {
        let n = &self.nodes[id];
        let rest = n.size.saturating_sub(n.kids.iter().map(|&k| self.nodes[k].size).sum());
        if !n.kids.is_empty() && rest as f64 > (n.size as f64 * 0.004).max(1048576.0) {
            let (path, group) = (n.path.clone(), n.group);
            self.add(name, rest, &path, group, id);
        }
    }

    fn folder(&mut self, m: &Map, mut entry: usize, parent: usize, group: usize, depth: usize) {
        let part = m.entries[entry].part;
        let (size, mut name) = (m.entries[entry].own, m.entries[entry].name.clone());
        // Skip down through folders that hold only one folder, except apps, which people know by name.
        while !m.entries[entry].path.ends_with(".app") {
            match m.entries[entry].kids.first() {
                Some(&k) if m.entries[k].dir && m.entries[k].part == part && m.entries[k].own as f64 >= 0.97 * size as f64 => {
                    entry = k;
                    name = format!("{name}/{}", m.entries[k].name);
                }
                _ => break,
            }
        }
        let id = self.add(&name, size, &m.entries[entry].path, group, parent);
        if depth < 9 {
            self.fill(m, entry, id, group, depth);
            self.rest(id, REST);
        }
    }

    fn fill(&mut self, m: &Map, entry: usize, id: usize, group: usize, depth: usize) {
        let mut kids: Vec<usize> = m.entries[entry].kids.iter().copied().filter(|&k| m.entries[k].part == m.entries[entry].part).collect();
        kids.sort_by_key(|&k| std::cmp::Reverse(m.entries[k].own));
        for k in kids {
            self.folder(m, k, id, group, depth + 1);
        }
    }

    fn place(&mut self, id: usize, x0: f64, x1: f64, depth: usize, nth: usize) {
        let kids = self.nodes[id].kids.clone();
        let c = GROUPS[self.nodes[id].group].1.map(f32::from);
        let mut c = if depth == 0 { SURFACE } else { mix(c, SURFACE, (0.10 * (depth as f32 - 1.0)).min(0.45)) };
        if self.nodes[id].name == REST {
            c = mix(c, SURFACE, 0.35);
        } else if nth % 2 == 1 && depth > 1 {
            c = mix(c, INK, 0.10);
        }
        self.base[id] = c;
        let n = &mut self.nodes[id];
        (n.x0, n.x1, n.depth) = (x0, x1, depth);
        if self.levels.len() <= depth {
            self.levels.push(vec![]);
        }
        self.levels[depth].push(id);
        let total = kids.iter().map(|&k| self.nodes[k].size).sum::<u64>().max(self.nodes[id].size).max(1) as f64;
        let mut x = x0;
        for (i, k) in kids.into_iter().enumerate() {
            let w = (x1 - x0) * self.nodes[k].size as f64 / total;
            self.place(k, x, x + w, depth + 1, i);
            x += w;
        }
    }

    fn resize(&mut self, cols: usize, rows: usize, cell: (f64, f64)) {
        (self.size, self.cell) = ((cols, rows), cell);
        self.geometry.clear();
        (self.rings, self.pixels) = (None, None);
        let side = (rows.saturating_sub(3) * 2).min(cols.saturating_sub(42));
        let under = cols.saturating_sub(2).min(rows.saturating_sub(15) * 2);
        self.wide = side >= under;
        self.d = side.max(under).max(16) & !1;
        self.left = if self.wide { 1 } else { cols.saturating_sub(self.d) / 2 };
        self.r = self.d as f64 / 2.0;
        self.r0 = self.r * 0.34;
        self.ring = (self.r - self.r0) / RINGS as f64;
    }

    /// Too little room for the chart; the pane then shows a message instead.
    fn small(&self) -> bool {
        self.size.0 < 44 || self.size.1 < 14
    }

    fn update_rings(&mut self) {
        let key = (self.dom.0, self.dom.1, self.dom.2, self.reveal);
        if self.rings.as_ref().is_some_and(|r| r.key == key) {
            return;
        }
        let (x0, x1, y0) = self.dom;
        let top = y0 as usize;
        let n = (RINGS + 2) * BINS;
        let mut r = Rings { key, ids: vec![-1; n], show: vec![-1; n], slab: vec![false; n], edge: vec![0.0; n], arc: vec![0.0; n] };
        for j in 0..RINGS + 2 {
            let Some(level) = self.levels.get(top + 1 + j) else { break };
            let shown = if self.reveal < 1.0 { ease_out((self.reveal - 0.10 * j as f64) / 0.6) } else { 1.0 };
            let mid = TAU * (self.r0 + (j as f64 + 0.5 - (y0 - top as f64)) * self.ring);
            let row = j * BINS;
            let mut i = level.partition_point(|&id| self.nodes[id].x1 <= x0);
            for b in 0..BINS {
                let turn = (b as f64 + 0.5) / BINS as f64;
                let x = x0 + turn * (x1 - x0);
                while i < level.len() && self.nodes[level[i]].x1 <= x {
                    i += 1;
                }
                let Some(&id) = level.get(i) else { break };
                let node = &self.nodes[id];
                // What is inside a merged block shows once you go in.
                if x < node.x0 || turn >= shown || (j > 0 && r.slab[row - BINS + b]) {
                    continue;
                }
                let arc = (node.x1 - node.x0) / (x1 - x0);
                r.ids[row + b] = id as i32;
                r.show[row + b] = id as i32;
                r.edge[row + b] = ((x - node.x0).min(node.x1 - x) / (x1 - x0)) as f32;
                r.arc[row + b] = arc as f32;
                r.slab[row + b] = arc * mid < THIN;
            }
            // Neighbours too thin to tell apart become one block, colored like the first of them.
            let mut a = 0;
            while a < BINS {
                if !r.slab[row + a] {
                    a += 1;
                    continue;
                }
                let up = self.nodes[r.ids[row + a] as usize].parent;
                let mut e = a + 1;
                while e < BINS && r.slab[row + e] && self.nodes[r.ids[row + e] as usize].parent == up {
                    e += 1;
                }
                for b in a..e {
                    let near = (b as f32 + 0.5 - a as f32).min(e as f32 - b as f32 - 0.5);
                    r.show[row + b] = r.ids[row + a];
                    r.edge[row + b] = near / BINS as f32;
                    r.arc[row + b] = (e - a) as f32 / BINS as f32;
                }
                a = e;
            }
        }
        self.rings = Some(r);
    }

    /// The disc as an image of `w` by `h` RGBA pixels.
    fn picture(&mut self, w: usize, h: usize) -> Vec<u32> {
        self.update_rings();
        let (r, r0, ring) = (self.r as f32, self.r0 as f32, self.ring as f32);
        let geo: &Geometry = self.geometry.entry((w, h)).or_insert_with(|| {
            let k = w.min(h) as f32 / (2.0 * r);
            let mut g = Geometry { w, h, k, at: vec![], rad: vec![], bin: vec![] };
            for y in 0..h {
                let dy = (y as f32 + 0.5 - h as f32 / 2.0) / k;
                for x in 0..w {
                    let dx = (x as f32 + 0.5 - w as f32 / 2.0) / k;
                    let rad = dx.hypot(dy);
                    if rad > r0 - 1.0 / k && rad < r + 1.0 / k {
                        g.at.push((y * w + x) as u32);
                        g.rad.push(rad);
                        g.bin.push(((dx.atan2(-dy) / TAU as f32).rem_euclid(1.0) * BINS as f32).min(BINS as f32 - 1.0) as u16);
                    }
                }
            }
            g
        });
        let rings = self.rings.as_ref().unwrap();
        if !self.pixels.as_ref().is_some_and(|p| p.size == (w, h) && p.key == rings.key) {
            let n = geo.at.len();
            let (mut flat, mut cover) = (vec![0u32; n], vec![0u8; n]);
            let shift = (self.dom.2 - self.dom.2.floor()) as f32;
            let gap = 0.13 * geo.k; // half the gap between slices
            let chunk = n.div_ceil(4).max(1);
            std::thread::scope(|s| {
                for (((flat, cover), rad), bin) in flat.chunks_mut(chunk).zip(cover.chunks_mut(chunk)).zip(geo.rad.chunks(chunk)).zip(geo.bin.chunks(chunk)) {
                    s.spawn(move || {
                        for i in 0..rad.len() {
                            let y = (rad[i] - r0) / ring + shift;
                            let j = (y.max(0.0) as usize).min(RINGS + 1);
                            let f = j * BINS + bin[i] as usize;
                            let in_ring = y - j as f32;
                            let turn = TAU as f32 * geo.k * rad[i]; // pixels in a full turn at this radius
                            let wide = rings.arc[f] * turn;
                            let side = if wide < 2.0 { 1.0 } else { rings.edge[f] * turn - gap.min(0.25 * wide) + 0.5 };
                            let along = in_ring.min(1.0 - in_ring) * ring * geo.k - gap + 0.5;
                            let rim = (r - rad[i]).min(rad[i] - r0) * geo.k + 0.5;
                            flat[i] = f as u32;
                            cover[i] = (side.min(along).min(rim).clamp(0.0, 1.0) * 255.0) as u8;
                        }
                    });
                }
            });
            self.pixels = Some(Pixels { size: (w, h), key: rings.key, at: flat, cover });
        }
        let Pixels { at: flat, cover, .. } = self.pixels.as_ref().unwrap();
        let paint: Vec<Rgb> = (0..rings.ids.len())
            .map(|f| match rings.ids[f] {
                -1 => SURFACE,
                id if Some(id as usize) == self.pick => self.color[id as usize],
                _ if rings.slab[f] => mix(self.color[rings.show[f] as usize], SURFACE, 0.22),
                _ => self.color[rings.show[f] as usize],
            })
            .collect();
        let pack = |c: Rgb| u32::from_le_bytes([c[0].round() as u8, c[1].round() as u8, c[2].round() as u8, 255]);
        let solid: Vec<u32> = paint.iter().map(|&c| pack(c)).collect();
        let mut out = vec![pack(SURFACE); w * h];
        for i in 0..flat.len() {
            let f = flat[i] as usize;
            out[geo.at[i] as usize] = if cover[i] == 255 { solid[f] } else { pack(mix(SURFACE, paint[f], cover[i] as f32 / 255.0)) };
        }
        debug_assert_eq!((geo.w, geo.h), (w, h));
        out
    }

    /// Move slice colors toward their goal. True while they are still moving.
    fn settle(&mut self, step: f32) -> bool {
        let goal: Vec<Rgb> = match self.pick {
            None => self.base.clone(),
            Some(p) => {
                let (px0, px1, depth) = (self.nodes[p].x0, self.nodes[p].x1, self.nodes[p].depth);
                self.nodes.iter().zip(&self.base).enumerate().map(|(i, (n, &c))| {
                    let inside = n.depth >= depth && n.x0 >= px0 - 1e-12 && n.x1 <= px1 + 1e-12;
                    if i == p { mix(c, INK, 0.22) } else if inside { c } else { mix(c, SURFACE, 0.55) }
                }).collect()
            }
        };
        let far = goal.iter().zip(&self.color).any(|(a, b)| (0..3).any(|i| (a[i] - b[i]).abs() >= 3.0));
        self.color = if far { goal.iter().zip(&self.color).map(|(&g, &c)| mix(c, g, step)).collect() } else { goal };
        far
    }

    /// The node under a spot on the disc, measured in columns from its middle.
    fn node_at(&self, x: f64, y: f64) -> Option<usize> {
        let rad = x.hypot(y);
        let rings = self.rings.as_ref()?;
        let j = ((rad - self.r0) / self.ring).floor();
        if j < 0.0 || rad > self.r || j as usize >= RINGS {
            return None;
        }
        let bin = (((x.atan2(-y) / TAU).rem_euclid(1.0) * BINS as f64) as usize).min(BINS - 1);
        usize::try_from(rings.ids[j as usize * BINS + bin]).ok()
    }

    fn in_middle(&self, col: usize, row: usize) -> bool {
        let (x, y) = self.offset(col, row);
        x.hypot(y) < self.r0
    }

    fn offset(&self, col: usize, row: usize) -> (f64, f64) {
        (col as f64 - self.left as f64 + 0.5 - self.r, (row as f64 - self.top as f64) * 2.0 + 1.0 - self.r)
    }

    fn at(&self, col: usize, row: usize) -> Option<usize> {
        if self.small() {
            return None;
        }
        if (self.listing.0..self.listing.1).contains(&col) {
            if let Some(&n) = self.hits.get(&row) {
                return Some(n);
            }
        }
        let (x, y) = self.offset(col, row);
        self.node_at(x, y)
    }

    /// The pane as cells. With `blocks` the disc is drawn too; otherwise it is left empty for the image.
    /// Slices are links only while nothing moves.
    fn frame(&mut self, blocks: bool, still: bool) -> Vec<Cell> {
        let (cols, rows) = self.size;
        let blank = Cell { ch: ' ', mark: '\0', fg: bytes(INK), bg: bytes(SURFACE), link: -1 };
        let mut c = vec![blank; cols * rows];
        self.hits.clear();
        self.listing = (0, 0);
        if self.small() {
            put(&mut c, self.size, rows / 2, 0, &clip("Make this pane bigger", cols), INK, None, -1);
            return c;
        }
        let d = self.d;
        if blocks {
            let px = self.picture(d * 4, d * 4); // 4 by 4 pixels for each half of a cell
            let avg = |x: usize, y: usize| -> [u8; 3] {
                let mut sum = [0u32; 3];
                for yy in y * 4..y * 4 + 4 {
                    for xx in x * 4..x * 4 + 4 {
                        let b = px[yy * d * 4 + xx].to_le_bytes();
                        (0..3).for_each(|i| sum[i] += b[i] as u32);
                    }
                }
                sum.map(|v| (v / 16) as u8)
            };
            for y in 0..(d / 2).min(rows - self.top) {
                for x in 0..d.min(cols - self.left) {
                    let (fg, bg) = (avg(x, y * 2), avg(x, y * 2 + 1));
                    if (fg, bg) != (blank.bg, blank.bg) {
                        c[(y + self.top) * cols + x + self.left] = Cell { ch: '▀', fg, bg, ..blank };
                    }
                }
            }
        } else {
            self.update_rings();
        }
        if still {
            for y in self.top..(self.top + d / 2).min(rows) {
                for x in self.left..(self.left + d).min(cols) {
                    let (dx, dy) = self.offset(x, y);
                    c[y * cols + x].link = self.node_at(dx, dy).map_or(-1, |n| n as i32);
                }
            }
        }
        let sz = self.size;
        put(&mut c, sz, 0, 1, &clip(&self.title, cols - 2), INK, None, -1);
        if span(&self.note_right) + 26 < cols {
            put(&mut c, sz, 0, cols - span(&self.note_right) - 1, &self.note_right, INK2, None, -1);
        }

        // The middle: the slice being looked at, or the folder we are in.
        let id = self.pick.unwrap_or(self.focus);
        let n = &self.nodes[id];
        let shown = (n.size as f64 * if self.reveal < 1.0 { ease_out(self.reveal) } else { 1.0 }) as u64;
        let room = (self.r0 * 1.72) as usize;
        let mut lines = vec![String::new()];
        for word in n.name.rsplit('/').next().unwrap_or("").split(' ') {
            let last = lines.last_mut().unwrap();
            if !last.is_empty() && span(last) + span(word) + 1 > room {
                lines.push(word.into());
            } else {
                *last = format!("{last} {word}").trim().into();
            }
        }
        lines.truncate(2);
        let share = if id == 0 { self.free.clone() } else { format!("{:.0}% of used", 100.0 * n.size as f64 / self.nodes[0].size.max(1) as f64) };
        let mid = (self.top + d / 4).saturating_sub((lines.len() + 2) / 2);
        let texts = lines.into_iter().map(|l| (l, INK2)).chain([(gb(shown), INK), (share, INK2)]);
        for (i, (t, color)) in texts.enumerate() {
            let t = clip(&t, room.max(8));
            put(&mut c, sz, mid + i, self.left + (d - span(&t).min(d)) / 2, &t, color, None, -1);
        }

        // What is inside the current folder. This list doubles as the legend.
        let (row, col, width) = if self.wide { (3, self.left + d + 3, cols - self.left - d - 4) } else { (self.top + d / 2 + 1, 2, cols - 4) };
        let mut trail = vec![];
        let mut t = self.focus;
        while t != 0 {
            trail.push(self.nodes[t].name.rsplit('/').next().unwrap_or("").to_string());
            t = self.nodes[t].parent;
        }
        trail.push("Everything".into());
        trail.reverse();
        put(&mut c, sz, row - 1, col, &clip(&trail.join(" › "), width), INK2, None, -1);
        let kids = if self.nodes[self.focus].kids.is_empty() { vec![self.focus] } else { self.nodes[self.focus].kids.clone() };
        let fits = (rows - 3).saturating_sub(row);
        let mut chosen = self.pick;
        while let Some(p) = chosen.filter(|&p| self.nodes[p].depth > self.nodes[self.focus].depth + 1) {
            chosen = Some(self.nodes[p].parent);
        }
        for (i, &k) in kids.iter().take(fits).enumerate() {
            if i + 1 == fits && kids.len() > fits {
                let more: u64 = kids[i..].iter().map(|&k| self.nodes[k].size).sum();
                put(&mut c, sz, row + i, col, &clip(&format!("   and {} more, {}", kids.len() - i, gb(more)), width), INK2, None, -1);
                break;
            }
            let size = gb(self.nodes[k].size);
            if chosen == Some(k) {
                put(&mut c, sz, row + i, col - 1, &" ".repeat(width + 1), INK, Some(ROW), -1);
            }
            for x in col..col + width {
                c[(row + i) * cols + x].link = k as i32;
            }
            put(&mut c, sz, row + i, col, "██", self.base[k], None, k as i32);
            put(&mut c, sz, row + i, col + 3, &clip(&self.nodes[k].name, width.saturating_sub(5 + span(&size))), INK, None, k as i32);
            put(&mut c, sz, row + i, col + width - span(&size), &size, INK, None, k as i32);
            self.hits.insert(row + i, k);
        }
        self.listing = (col - 1, col + width);

        if self.message.is_empty() {
            put(&mut c, sz, rows - 2, 1, &clip(&short(&self.nodes[id].path), cols - 2), INK2, None, id as i32);
        } else {
            put(&mut c, sz, rows - 2, 1, &clip(&self.message, cols - 2), INK, None, -1);
        }
        let keys = "click: go in   middle: back   right-click or o: show in Finder   r: replay   q: quit";
        let keys = if keys.len() < cols - 1 { keys } else { "click: go in   middle: back   o: Finder   q: quit" };
        put(&mut c, sz, rows - 1, 1, &clip(keys, cols - 2), INK2, None, -1);
        c
    }

    /// A link that opens the folder. Files link to the folder they are in, so nothing gets launched.
    fn url(&self, id: usize) -> String {
        let p = &self.nodes[id].path;
        if !p.starts_with('/') {
            return String::new();
        }
        let dir = if std::path::Path::new(p).is_dir() { p } else { crate::text::parent(p) };
        let mut out = String::from("file://");
        for b in dir.trim_end_matches('/').bytes().chain(*b"/") {
            if b.is_ascii_alphanumeric() || b"/-._~".contains(&b) {
                out.push(b as char);
            } else {
                out += &format!("%{b:02X}");
            }
        }
        out
    }

    /// Select a node's file or folder in Finder, or say why that can't be done.
    fn finder(&mut self, id: usize) {
        let n = &self.nodes[id];
        self.message = if !n.path.starts_with('/') {
            if n.kids.is_empty() { format!("{} has no folder to show.", n.name) } else { format!("{} isn't one folder. Go in and pick something inside it.", n.name) }
        } else if !std::path::Path::new(&n.path).exists() {
            format!("No longer there: {}", short(&n.path))
        } else {
            use std::process::{Command, Stdio};
            match Command::new("open").arg("-R").arg(&n.path).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).status() {
                Ok(s) if s.success() => format!("Showing in Finder: {}", short(&n.path)),
                _ => format!("Finder could not be opened for {}", short(&n.path)),
            }
        };
    }
}

#[allow(clippy::too_many_arguments)]
fn put(c: &mut [Cell], size: (usize, usize), row: usize, mut col: usize, text: &str, fg: Rgb, bg: Option<Rgb>, link: i32) {
    let (cols, rows) = size;
    if row >= rows {
        return;
    }
    let mut last = None;
    for ch in text.chars() {
        let w = columns(ch);
        if w == 0 {
            if let Some(i) = last {
                let cell: &mut Cell = &mut c[i];
                cell.mark = ch; // an accent sits on the character before it
            }
            continue;
        }
        if col + w > cols {
            break;
        }
        for x in 0..w {
            let cell = &mut c[row * cols + col + x];
            (cell.ch, cell.mark, cell.fg, cell.link) = (if x == 0 { ch } else { '\0' }, '\0', bytes(fg), link);
            if let Some(b) = bg {
                cell.bg = bytes(b);
            }
        }
        last = Some(row * cols + col);
        col += w;
    }
}

/// Apple's Terminal shows the full range of colors only from macOS 26 on.
fn deep_colors() -> bool {
    let mut version = [0u8; 32];
    let mut size = version.len();
    let ok = unsafe { libc::sysctlbyname(c"kern.osproductversion".as_ptr(), version.as_mut_ptr().cast(), &mut size, std::ptr::null_mut(), 0) } == 0;
    let major = std::str::from_utf8(&version).ok().filter(|_| ok).and_then(|v| v.split('.').next()?.parse::<u32>().ok()).unwrap_or(26);
    major >= 26 || std::env::var("TERM_PROGRAM").as_deref() != Ok("Apple_Terminal")
}

/// The code for a color: exact, or the nearest of the 240 fixed ones that every terminal has.
fn paint(plane: u8, c: [u8; 3], deep: bool) -> String {
    if deep {
        return format!("\x1b[{plane};2;{};{};{}m", c[0], c[1], c[2]);
    }
    let level = |i: usize| if i == 0 { 0 } else { 55 + 40 * i as i32 };
    let fixed = |n: usize| if n < 232 { [level((n - 16) / 36), level((n - 16) / 6 % 6), level((n - 16) % 6)] } else { [8 + 10 * (n as i32 - 232); 3] };
    let far = |n: &usize| fixed(*n).iter().zip(c).map(|(a, b)| (a - b as i32).pow(2)).sum::<i32>();
    format!("\x1b[{plane};5;{}m", (16..256).min_by_key(far).unwrap_or(16))
}

/// Terminal output that turns the old frame into the new one, a row at a time.
fn encode(v: &View, new: &[Cell], old: Option<&[Cell]>, urls: &mut HashMap<i32, String>, deep: bool) -> Vec<u8> {
    let cols = v.size.0.max(1);
    let mut out = String::new();
    for (r, row) in new.chunks(cols).enumerate() {
        if old.is_some_and(|o| o.get(r * cols..(r + 1) * cols) == Some(row)) {
            continue;
        }
        out += &format!("\x1b[{};1H", r + 1);
        let (mut fg, mut bg, mut link, mut url) = (None, None, -1, String::new());
        for c in row {
            if c.link != link {
                link = c.link;
                let next = if link < 0 { String::new() } else { urls.entry(link).or_insert_with(|| v.url(link as usize)).clone() };
                if next != url {
                    out += &if next.is_empty() { "\x1b]8;;\x1b\\".into() } else { format!("\x1b]8;id=w{link};{next}\x1b\\") };
                    url = next;
                }
            }
            if Some(c.bg) != bg {
                out += &paint(48, c.bg, deep);
                bg = Some(c.bg);
            }
            if Some(c.fg) != fg && c.ch != ' ' {
                out += &paint(38, c.fg, deep);
                fg = Some(c.fg);
            }
            if c.ch != '\0' {
                out.push(c.ch);
            }
            if c.mark != '\0' {
                out.push(c.mark);
            }
        }
        if !url.is_empty() {
            out += "\x1b]8;;\x1b\\";
        }
    }
    (out + "\x1b[0m").into_bytes()
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum How {
    /// Hand pixels over in shared memory: fast, but only when the terminal is on this machine.
    Shared,
    /// Send compressed pixels in the terminal's own stream.
    Direct,
    Blocks,
}

const SCALES: [f64; 4] = [1.0, 0.75, 0.5, 0.35];

/// Puts frames on the terminal.
struct Screen {
    how: How,
    old: Option<Vec<Cell>>,
    urls: HashMap<i32, String>,
    image: u32,
    count: u32,
    /// When the last image went out, until the terminal confirms it.
    sent: Option<Instant>,
    names: HashMap<u32, std::ffi::CString>,
    sharp: bool,
    step: usize,
    deep: bool,
    /// Images in a row that the terminal said nothing about.
    silent: u32,
    /// When the way of sending last changed. Complaints about the old way may still arrive.
    changed: Option<Instant>,
}

impl Screen {
    fn new(how: How) -> Screen {
        Screen { how, old: None, urls: HashMap::new(), image: 0, count: 0, sent: None, names: HashMap::new(), sharp: true, step: 2, deep: deep_colors(), silent: 0, changed: None }
    }

    /// Ask the terminal whether it can show images. Anything else that arrives meanwhile is dropped.
    fn detect() -> How {
        write_all(b"\x1b_Gi=31,s=1,v=1,a=q,t=d,f=24;AAAA\x1b\\\x1b[c");
        let (mut got, end) = (Vec::new(), Instant::now() + Duration::from_secs(1));
        while Instant::now() < end && !got.windows(3).any(|w| w == b"\x1b[?") {
            if wait(Some(Duration::from_millis(50)), -1).0 {
                read_some(&mut got);
            }
        }
        if !got.windows(8).any(|w| w == b"_Gi=31;O") {
            return How::Blocks;
        }
        if std::env::var_os("SSH_CONNECTION").is_some() { How::Direct } else { How::Shared }
    }

    fn draw(&mut self, v: &mut View, moving: bool) {
        if self.how == How::Blocks || v.small() {
            let blocks = self.how == How::Blocks;
            let new = v.frame(blocks, !moving);
            let mut out = b"\x1b[?2026h".to_vec();
            if self.image != 0 {
                out.extend(b"\x1b_Ga=d,d=A,q=2\x1b\\");
            }
            out.extend(encode(v, &new, self.old.as_deref(), &mut self.urls, self.deep));
            out.extend(b"\x1b[?2026l");
            write_all(&out);
            (self.old, self.image, self.sharp) = (Some(new), 0, true);
            return;
        }
        let began = Instant::now();
        let scale = if moving { SCALES[self.step] } else { 1.0 };
        let w = (v.d as f64 * v.cell.0 * scale).round().max(16.0) as usize;
        let h = ((v.d / 2) as f64 * v.cell.1 * scale).round().max(16.0) as usize;
        let px = v.picture(w, h);
        self.count += 1;
        let id = 1 + self.count % 2; // two images take turns, so there is never a moment without one
        let text = v.frame(false, !moving);
        let mut out = b"\x1b[?2026h".to_vec();
        out.extend(encode(v, &text, self.old.as_deref(), &mut self.urls, self.deep));
        out.extend(format!("\x1b[{};{}H", v.top + 1, v.left + 1).bytes());
        let head = format!("a=T,i={id},p=1,s={w},v={h},c={},r={},z=-1,C=1", v.d, v.d / 2);
        let raw: Vec<u8> = px.iter().flat_map(|p| p.to_le_bytes()).collect();
        let shared = if self.how == How::Shared { share(&raw, self.count) } else { None };
        match shared {
            Some(name) => {
                out.extend(format!("\x1b_G{head},f=32,t=s;{}\x1b\\", base64(name.as_bytes())).bytes());
                if let Some(old) = self.names.insert(id, name) {
                    unsafe { libc::shm_unlink(old.as_ptr()) }; // never taken, and now replaced
                }
            }
            None => {
                self.how = How::Direct;
                let rgb: Vec<u8> = raw.chunks_exact(4).flat_map(|p| [p[0], p[1], p[2]]).collect();
                let mut z = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::fast());
                let _ = z.write_all(&rgb);
                let data = base64(&z.finish().unwrap_or_default());
                let parts: Vec<&[u8]> = data.as_bytes().chunks(4096).collect();
                for (i, p) in parts.iter().enumerate() {
                    let head = if i == 0 { format!("{head},f=24,o=z,") } else { String::new() };
                    out.extend(format!("\x1b_G{head}m={};", u8::from(i + 1 < parts.len())).bytes());
                    out.extend(*p);
                    out.extend(b"\x1b\\");
                }
            }
        }
        if self.image != 0 {
            out.extend(format!("\x1b_Ga=d,d=I,i={},q=2\x1b\\", self.image).bytes());
        }
        out.extend(b"\x1b[?2026l");
        write_all(&out);
        (self.old, self.image, self.sent, self.sharp) = (Some(text), id, Some(Instant::now()), scale == 1.0);
        let took = began.elapsed().as_millis();
        if moving && took > 45 && self.step + 1 < SCALES.len() {
            self.step += 1;
        } else if moving && took < 14 && self.step > 0 {
            self.step -= 1;
        }
    }

    /// The terminal's answer about an image: "i=<id>;OK", or what went wrong.
    fn reply(&mut self, text: &str) {
        let Some((head, status)) = text.split_once(';') else { return };
        let id = head.split(',').find_map(|p| p.strip_prefix("i=")).and_then(|i| i.parse().ok()).unwrap_or(0);
        (self.sent, self.silent) = (None, 0);
        if status == "OK" {
            self.names.remove(&id); // the terminal has taken it and removed the name
            return;
        }
        if self.changed.is_some_and(|c| c.elapsed() < Duration::from_secs(2)) {
            return;
        }
        self.changed = Some(Instant::now());
        self.release();
        self.how = if self.how == How::Shared { How::Direct } else { How::Blocks };
        (self.old, self.image, self.sharp) = (None, 0, false);
        write_all(b"\x1b_Ga=d,d=A,q=2\x1b\\");
    }

    fn release(&mut self) {
        for (_, name) in self.names.drain() {
            unsafe { libc::shm_unlink(name.as_ptr()) };
        }
    }

    fn waiting(&mut self) -> bool {
        if self.sent.is_some_and(|s| s.elapsed() >= Duration::from_secs(1)) {
            (self.sent, self.silent) = (None, self.silent + 1);
            if self.how == How::Shared && self.silent >= 3 {
                (self.how, self.changed) = (How::Direct, Some(Instant::now()));
            }
        }
        self.sent.is_some()
    }
}

fn share(data: &[u8], n: u32) -> Option<std::ffi::CString> {
    let name = std::ffi::CString::new(format!("/wd{}-{n}", std::process::id())).ok()?;
    unsafe {
        let fd = libc::shm_open(name.as_ptr(), libc::O_CREAT | libc::O_EXCL | libc::O_RDWR, 0o600 as libc::c_uint);
        if fd < 0 {
            return None;
        }
        let ok = libc::ftruncate(fd, data.len() as i64) == 0 && {
            let p = libc::mmap(std::ptr::null_mut(), data.len(), libc::PROT_READ | libc::PROT_WRITE, libc::MAP_SHARED, fd, 0);
            p != libc::MAP_FAILED && {
                std::ptr::copy_nonoverlapping(data.as_ptr(), p.cast(), data.len());
                libc::munmap(p, data.len()) == 0
            }
        };
        libc::close(fd);
        if !ok {
            libc::shm_unlink(name.as_ptr());
            return None;
        }
    }
    Some(name)
}

fn base64(data: &[u8]) -> String {
    const A: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(data.len().div_ceil(3) * 4);
    for c in data.chunks(3) {
        let n = (c[0] as u32) << 16 | (*c.get(1).unwrap_or(&0) as u32) << 8 | *c.get(2).unwrap_or(&0) as u32;
        for i in 0..4 {
            out.push(if i <= c.len() { A[(n >> (18 - 6 * i)) as usize & 63] as char } else { '=' });
        }
    }
    out
}

fn write_all(data: &[u8]) {
    let mut out = std::io::stdout().lock();
    let _ = out.write_all(data).and_then(|_| out.flush());
}

fn read_some(into: &mut Vec<u8>) -> usize {
    let mut buf = [0u8; 65536];
    let n = std::io::stdin().lock().read(&mut buf).unwrap_or(0);
    into.extend(&buf[..n]);
    n
}

static WAKE: AtomicI32 = AtomicI32::new(-1);
static QUIT: AtomicI32 = AtomicI32::new(0);

extern "C" fn on_signal(sig: i32) {
    if sig != libc::SIGWINCH {
        QUIT.store(1, Relaxed);
    }
    unsafe { libc::write(WAKE.load(Relaxed), b"!".as_ptr().cast(), 1) };
}

/// Wait for keys (first result) or a signal (second). None waits as long as it takes.
fn wait(limit: Option<Duration>, signals: i32) -> (bool, bool) {
    let mut fds = [libc::pollfd { fd: 0, events: libc::POLLIN, revents: 0 }, libc::pollfd { fd: signals, events: libc::POLLIN, revents: 0 }];
    let ms = limit.map_or(-1, |d| d.as_micros().div_ceil(1000).min(i32::MAX as u128) as i32);
    let n = unsafe { libc::poll(fds.as_mut_ptr(), 2, ms) };
    (n > 0 && fds[0].revents != 0, n > 0 && fds[1].revents != 0)
}

#[derive(Debug, PartialEq)]
enum Input {
    Reply(String),
    Mouse { button: u32, col: usize, row: usize, press: bool },
    Step(isize),
    Key(u8),
}

/// Read the next thing typed. None means the bytes stop in the middle of one.
fn next_input(b: &[u8]) -> Option<(Option<Input>, usize)> {
    if b[0] != 0x1b {
        return Some((Some(Input::Key(b[0])), 1));
    }
    match *b.get(1)? {
        // Option and "_" together look like the start of a reply, but a reply goes on with "G".
        b'_' if *b.get(2)? != b'G' => Some((None, 2)),
        b'_' => {
            let end = b.windows(2).position(|w| w == b"\x1b\\")?;
            let text = String::from_utf8_lossy(&b[2..end]).into_owned();
            Some((text.strip_prefix('G').map(|t| Input::Reply(t.into())), end + 2))
        }
        b'[' | b'O' => {
            let end = 2 + b[2..].iter().position(|c| (0x40..=0x7e).contains(c))?;
            let body = std::str::from_utf8(&b[2..end]).unwrap_or("");
            let input = match b[end] {
                b'A' | b'D' if body.is_empty() => Some(Input::Step(-1)),
                b'B' | b'C' if body.is_empty() => Some(Input::Step(1)),
                b'M' | b'm' => body.strip_prefix('<').and_then(|m| {
                    let mut p = m.split(';').map(|n| n.parse::<usize>().ok());
                    let (button, col, row) = (p.next()??, p.next()??, p.next()??);
                    Some(Input::Mouse { button: button as u32, col: col.saturating_sub(1), row: row.saturating_sub(1), press: b[end] == b'M' })
                }),
                _ => None,
            };
            Some((input, end + 1))
        }
        _ => Some((Some(Input::Key(0x1b)), 1)),
    }
}

struct Zoom {
    since: Instant,
    from: (f64, f64, f64),
    to: (f64, f64, f64),
}

fn go(v: &mut View, zoom: &mut Option<Zoom>, id: usize) {
    if id != v.focus && !v.nodes[id].kids.is_empty() {
        let n = &v.nodes[id];
        *zoom = Some(Zoom { since: Instant::now(), from: v.dom, to: (n.x0, n.x1, n.depth as f64) });
        (v.focus, v.pick) = (id, None);
    }
}

fn step(v: &mut View, by: isize) {
    let kids = &v.nodes[v.focus].kids;
    if kids.is_empty() {
        return;
    }
    let mut cur = v.pick;
    while let Some(p) = cur.filter(|&p| p != 0 && v.nodes[p].parent != v.focus) {
        cur = Some(v.nodes[p].parent);
    }
    let at = cur.and_then(|p| kids.iter().position(|&k| k == p));
    let next = match at {
        Some(i) => (i as isize + by).rem_euclid(kids.len() as isize) as usize,
        None if by > 0 => 0,
        None => kids.len() - 1,
    };
    v.pick = Some(kids[next]);
}

/// Show the chart until the user quits. `still` leaves out the opening and the other animations.
pub fn show(s: &Snapshot, m: &Map, still: bool) {
    let mut v = View::new(s, m);
    let mut before: libc::termios = unsafe { std::mem::zeroed() };
    let mut pipe = [0i32; 2];
    unsafe {
        libc::tcgetattr(0, &mut before);
        let mut raw = before;
        libc::cfmakeraw(&mut raw);
        libc::tcsetattr(0, libc::TCSADRAIN, &raw);
        libc::pipe(pipe.as_mut_ptr());
        for fd in pipe {
            libc::fcntl(fd, libc::F_SETFL, libc::O_NONBLOCK);
            libc::fcntl(fd, libc::F_SETFD, libc::FD_CLOEXEC);
        }
        WAKE.store(pipe[1], Relaxed);
        for sig in [libc::SIGWINCH, libc::SIGTERM, libc::SIGHUP, libc::SIGINT] {
            libc::signal(sig, on_signal as extern "C" fn(i32) as libc::sighandler_t);
        }
    }
    let usual = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |why| {
        write_all(b"\x1b[?1003l\x1b[?1006l\x1b_Ga=d,d=A,q=2\x1b\\\x1b[?25h\x1b[?1049l");
        unsafe { libc::tcsetattr(0, libc::TCSAFLUSH, &before) };
        usual(why);
    }));
    write_all(b"\x1b[?1049h\x1b[?25l\x1b[?1003h\x1b[?1006h");
    let mut screen = Screen::new(Screen::detect());
    if cfg!(debug_assertions) && std::env::var_os("WHYDISK_TEST_CRASH").is_some() {
        panic!("asked to by a test");
    }
    play(&mut v, &mut screen, pipe[0], still);
    write_all(b"\x1b[?1003l\x1b[?1006l");
    // The terminal may still be reading the last image. Its answer must not end up at the shell's prompt.
    let mut late = vec![];
    while screen.waiting() {
        if wait(Some(Duration::from_millis(50)), -1).0 && read_some(&mut late) == 0 {
            break;
        }
        if late.windows(3).any(|w| w == b"\x1b_G") && late.ends_with(b"\x1b\\") {
            break;
        }
    }
    screen.release();
    if screen.how != How::Blocks {
        write_all(b"\x1b_Ga=d,d=A,q=2\x1b\\");
    }
    write_all(b"\x1b[?25h\x1b[?1049l");
    unsafe { libc::tcsetattr(0, libc::TCSAFLUSH, &before) };
}

fn play(v: &mut View, screen: &mut Screen, signals: i32, still: bool) {
    let (mut started, mut dirty, mut touched) = (Instant::now(), true, false);
    let mut zoom: Option<Zoom> = None;
    let mut tour: Vec<(Instant, Option<usize>)> = vec![]; // last stop first
    let mut held: Vec<u8> = vec![];
    let mut held_since = Instant::now();
    v.reveal = if still { 1.0 } else { 0.0 };
    while QUIT.load(Relaxed) == 0 {
        let mut limit = Some(Duration::from_secs(1));
        if !screen.waiting() {
            let now = Instant::now();
            let mut w: libc::winsize = unsafe { std::mem::zeroed() };
            unsafe { libc::ioctl(1, libc::TIOCGWINSZ, &mut w) };
            let size = ((w.ws_col as usize).max(1), (w.ws_row as usize).max(1));
            let cell = if w.ws_xpixel > 0 && w.ws_ypixel > 0 { (w.ws_xpixel as f64 / size.0 as f64, w.ws_ypixel as f64 / size.1 as f64) } else { (10.0, 20.0) };
            if (size, cell) != (v.size, v.cell) {
                if v.size != (0, 0) && !touched && !still {
                    (started, v.reveal, v.pick) = (now, 0.0, None); // the pane has only now been shown at its real size
                    tour.clear();
                }
                v.resize(size.0, size.1, cell);
                (screen.old, dirty) = (None, true);
            }
            let mut moving = false;
            if v.reveal < 1.0 {
                v.reveal = ((now - started).as_secs_f64() / 2.2).min(1.0);
                moving = true;
                if v.reveal >= 1.0 {
                    let stops = v.nodes[0].kids.iter().map(|&k| Some(k)).chain([None]);
                    tour = stops.enumerate().map(|(i, k)| (now + Duration::from_millis(600 + 1500 * i as u64), k)).collect();
                    tour.reverse();
                }
            }
            if let Some(&(_, stop)) = tour.last().filter(|t| t.0 <= now) {
                (v.pick, dirty) = (stop, true);
                tour.pop();
            }
            if let Some(z) = &zoom {
                let t = if still { 1.0 } else { ease((now - z.since).as_secs_f64() / 0.7) };
                let along = |a: f64, b: f64| if t >= 1.0 { b } else { a + (b - a) * t };
                v.dom = (along(z.from.0, z.to.0), along(z.from.1, z.to.1), along(z.from.2, z.to.2));
                moving = true;
                if t >= 1.0 {
                    zoom = None;
                }
            }
            let fading = v.settle(if still { 1.0 } else { 0.35 });
            if moving || fading || dirty || !screen.sharp {
                screen.draw(v, moving);
                dirty = moving || fading;
            }
            limit = if dirty || !screen.sharp {
                if screen.waiting() { Some(Duration::from_secs(1)) } else { Some(Duration::from_millis(33).saturating_sub(now.elapsed())) }
            } else {
                tour.last().map(|t| t.0.saturating_duration_since(Instant::now()))
            };
        }
        if !held.is_empty() {
            limit = Some(limit.unwrap_or(Duration::MAX).min(Duration::from_millis(50)));
        }
        let (keys, woke) = wait(limit, signals);
        if woke {
            let mut b = [0u8; 256];
            unsafe { libc::read(signals, b.as_mut_ptr().cast(), b.len()) };
        }
        let lone_escape = !keys && held == [0x1b];
        if held.is_empty() {
            held_since = Instant::now();
        }
        if keys && read_some(&mut held) == 0 {
            return; // the terminal is gone
        }
        if held.len() > 1 && held_since.elapsed() > Duration::from_secs(1) {
            held.clear(); // the rest is not coming, and must not swallow what is typed next
            continue;
        }
        if !keys && !lone_escape {
            continue;
        }
        let data = std::mem::take(&mut held);
        let mut at = 0;
        while at < data.len() {
            let input = match next_input(&data[at..]) {
                Some((input, used)) => {
                    at += used;
                    input
                }
                None if lone_escape => {
                    at = data.len();
                    Some(Input::Key(0x1b))
                }
                None => {
                    held = data[at..].to_vec();
                    break;
                }
            };
            let Some(input) = input else { continue };
            if let Input::Reply(text) = &input {
                screen.reply(text);
                continue;
            }
            let moved = matches!(input, Input::Mouse { button, .. } if button & 32 != 0);
            if v.reveal < 1.0 && input != Input::Key(b'q') && input != Input::Key(3) {
                if matches!(input, Input::Mouse { .. }) {
                    continue; // don't let the mouse passing over cut the opening short
                }
                v.reveal = 1.0;
            }
            tour.clear();
            (dirty, touched) = (true, true);
            if !moved && !matches!(input, Input::Mouse { press: false, .. }) {
                v.message.clear(); // the next key or click clears the last message
            }
            match input {
                Input::Mouse { button, col, row, press } => {
                    let (what, middle) = (v.at(col, row), v.in_middle(col, row));
                    if moved {
                        if zoom.is_none() {
                            v.pick = what;
                        }
                    } else if press && [2, 8, 16].contains(&button) {
                        // right-click, or a click with Option or Control
                        if what.is_some() || v.focus != 0 {
                            v.finder(what.unwrap_or(v.focus));
                        }
                    } else if press && button == 0 {
                        match what {
                            Some(n) => go(v, &mut zoom, if v.nodes[n].kids.is_empty() { v.nodes[n].parent } else { n }),
                            None if middle => go(v, &mut zoom, v.nodes[v.focus].parent),
                            None => {}
                        }
                    }
                }
                Input::Step(by) => step(v, by),
                Input::Key(b'\t') => step(v, 1),
                Input::Key(b'\r' | b'\n' | b' ') => {
                    if let Some(p) = v.pick {
                        go(v, &mut zoom, p);
                    }
                }
                Input::Key(0x7f | 0x08 | 0x1b | b'b') => go(v, &mut zoom, v.nodes[v.focus].parent),
                Input::Key(b'o') => v.finder(v.pick.unwrap_or(v.focus)),
                Input::Key(b'r') if !still => {
                    (v.focus, v.pick, v.dom, v.reveal, zoom, started) = (0, None, (0.0, 1.0, 0.0), 0.0, None, Instant::now());
                }
                Input::Key(b'q' | 3) => return,
                _ => {}
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::groups::Rules;

    fn view() -> View {
        let s = crate::demo::snapshot();
        View::new(&s, &Map::new(&s, &Rules::new(&crate::text::home(), "").unwrap()))
    }

    #[test]
    fn every_size_and_folder_draws() {
        let mut v = view();
        for (w, h) in [(104, 63), (150, 56), (80, 24), (60, 40), (44, 14), (43, 13), (20, 6), (5, 3), (1, 1), (300, 20), (45, 90)] {
            v.resize(w, h, (10.0, 20.0));
            for id in (0..v.nodes.len()).filter(|i| i % 7 == 0 || *i < 12) {
                let n = &v.nodes[id];
                (v.focus, v.dom, v.pick) = (id, (n.x0, n.x1.max(n.x0 + 1e-9), n.depth as f64), n.kids.first().copied());
                for blocks in [false, true] {
                    let f = v.frame(blocks, true);
                    assert_eq!(f.len(), w * h);
                    for row in f.chunks(w) {
                        let used: usize = row.iter().filter(|c| c.ch != '\0').map(|c| columns(c.ch)).sum();
                        assert_eq!(used, w, "wide characters must not push a row out of line");
                    }
                }
            }
        }
    }

    #[test]
    fn rings_add_up_and_the_mouse_finds_slices() {
        let mut v = view();
        for n in v.nodes.iter().filter(|n| !n.kids.is_empty()) {
            let sum: u64 = n.kids.iter().map(|&k| v.nodes[k].size).sum();
            assert!(sum.abs_diff(n.size) as f64 <= 0.005 * n.size as f64 + 1048576.0, "{}: {} of {}", n.name, sum, n.size);
        }
        v.resize(104, 63, (14.0, 28.0));
        v.frame(false, true);
        assert!(v.in_middle(v.left + v.d / 2, v.top + v.d / 4));
        assert_eq!(v.at(v.left + v.d / 2, v.top + v.d / 4), None);
        let r = v.r0 + v.ring / 2.0; // just right of the top, in the first ring
        let hit = v.at((v.left as f64 + v.r + 2.0) as usize, (v.top as f64 + (v.r - r) / 2.0) as usize);
        assert_eq!(hit, Some(v.nodes[0].kids[0]));
        let (row, &first) = v.hits.iter().min().unwrap();
        assert_eq!(v.at(10, *row), Some(first));
    }

    #[test]
    fn names_cannot_write_to_the_terminal() {
        let mut v = view();
        v.nodes[1].path = "/x/\x1b]0;PWNED\x07".into();
        let id = v.add("\x1b]0;PWNED\x07", 5, "", 0, 1);
        (v.pick, v.focus) = (Some(1), 1);
        v.color.push(SURFACE);
        v.resize(104, 63, (10.0, 20.0));
        let f = v.frame(true, true);
        let out = encode(&v, &f, None, &mut HashMap::new(), true);
        assert!(!v.nodes[id].name.contains('\x1b'));
        // The letters may be printed; the escape that makes them a command may not.
        assert!(!out.windows(4).any(|w| w == b"\x1b]0;") && !out.contains(&7));
        assert!(v.url(1).is_ascii());
    }

    #[test]
    fn colors_for_older_terminals() {
        assert_eq!(paint(48, [25, 25, 25], true), "\x1b[48;2;25;25;25m");
        assert_eq!(paint(48, [25, 25, 25], false), "\x1b[48;5;234m");
        assert_eq!(paint(38, [255, 0, 0], false), "\x1b[38;5;196m");
        let kinds: std::collections::HashSet<String> = GROUPS.iter().map(|g| paint(38, g.1, false)).collect();
        assert_eq!(kinds.len(), GROUPS.len(), "every group keeps a color of its own");
    }

    #[test]
    fn input_is_read_even_in_pieces() {
        assert_eq!(next_input(b"\x1b_q"), Some((None, 2)));
        assert_eq!(next_input(b"\x1b[<2;10;5M"), Some((Some(Input::Mouse { button: 2, col: 9, row: 4, press: true }), 10)));
        assert_eq!(next_input(b"\x1b_Gi=1;OK\x1b\\q"), Some((Some(Input::Reply("i=1;OK".into())), 11)));
        assert_eq!(next_input(b"\x1b[B"), Some((Some(Input::Step(1)), 3)));
        for cut in [&b"\x1b"[..], b"\x1b[<2;1", b"\x1b_Gi=1;O", b"\x1b[", b"\x1bO"] {
            assert_eq!(next_input(cut), None);
        }
        assert_eq!(next_input(b"\x1b[<99999999999999999999999;1;1M").unwrap().0, None);
        assert_eq!((base64(b"a"), base64(b"ab"), base64(b"abc")), ("YQ==".into(), "YWI=".into(), "YWJj".into()));
    }
}
