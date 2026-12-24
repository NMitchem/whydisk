# whydisk: the details

Why is my Mac's disk full? The whole disk, explained in the terminal, for you and your coding agent.

![whydisk showing an invented Mac: a ring chart with slices for code, AI tools, containers, macOS, Xcode, apps and files](../assets/whydisk.gif)

- **Everything adds up.** Your files, Docker, simulators, swap, macOS itself, and the part macOS won't let anyone look into.
- **It says what things are for.** Folders of common tools are recognised, and any folder with a `.git` in it is code.
- **It knows what deleting would give back.** macOS often stores copies of a file once, so a 16 GB folder can free 2 GB.
  whydisk shows both numbers.
- **It knows what a tool can make again**, such as build output, and what to look at first, such as AI models.
- **It remembers.** Each scan is compared with the one before, so you can see what grew.
- **It only looks.** It never deletes, moves or uploads anything, and runs only when you run it.

## Install

macOS 14 or newer. This is one program with nothing else to install:

```sh
mkdir -p ~/.local/bin
curl -fsSL https://github.com/NMitchem/whydisk/releases/latest/download/whydisk-macos.tar.gz | tar xz -C ~/.local/bin whydisk
```

If your shell then says `command not found`, add `export PATH="$HOME/.local/bin:$PATH"` to `~/.zshrc` and open a new window.

Or build it with Rust: `cargo install --git https://github.com/NMitchem/whydisk`

To look around before scanning your own disk, run `whydisk view --demo`.

## Use

```sh
whydisk              # scan, then list what the space is for and what changed
whydisk view         # open the chart of the last scan (--scan: scan first)
whydisk ls ~/Library # the biggest things in a folder, from the last scan
whydisk spare        # what could go, and what losing it costs
whydisk --last       # the last scan's list again
whydisk --json       # the same as data
```

Scanning 4 million files took half a minute to a minute on a busy laptop. Everything else reads the saved scan and is instant.

In the chart:

| | |
| --- | --- |
| Hover, or arrow keys | Look at a slice |
| Click, or Enter | Go in |
| Click the middle, or Escape | Go back out |
| Right-click, or `o` | Show in Finder |
| `r` / `q` | Replay / quit |

It draws real pixels in terminals with the kitty graphics protocol and colored blocks in the rest. I use it in
[Rex](https://www.superlogical.com/rex). Ghostty, kitty and WezTerm have the same protocol, but I haven't tested them.

macOS may ask whether your terminal can open folders such as Documents. To see everything it can show, give your terminal
app Full Disk Access in System Settings → Privacy & Security. What stays locked gets its own slice.

## For coding agents

```sh
whydisk skill install
```

This adds a skill for Claude Code, Codex and other agents, so "my disk is full again" is answered from one scan. The agent
sees the whole disk first, then what grew, then what could go and what losing it would cost. The skill tells it to delete
nothing until you say yes to that item. `whydisk skill remove` takes it away again.

## In Rex

The skill lets your agent open the chart in a pane beside it. This repository is also a Rex plugin that adds **Where My Disk
Went** to the command palette:

```sh
git clone https://github.com/NMitchem/whydisk ~/.config/rex/plugins/whydisk
```

```lua
-- ~/.config/rex/init.lua, then run: rex config reload
require("plugins.whydisk").setup{ key = "cmd+shift+d" }
```

The key is optional.

## What could go

`whydisk spare` lists two kinds of things, with what each would free, what losing it costs, and its owner's own command for
clearing it:

- **Made again by a tool.** Build output and packages that sit beside the file that makes them, and caches whose owner
  documents them as such.
- **Look first.** Slow to replace, or perhaps the only copy: AI models, simulators, Docker volumes, app archives, app caches,
  the Trash, and other folders that carry a [cache label](https://bford.info/cachedir).

It can't tell whether something is in use, and it never deletes anything.

If Time Machine keeps snapshots on your disk, deleted files hold on to their space until the snapshots expire. The report says
when that applies.

## Your own settings

In `~/.config/whydisk/config.toml` you can name folders that must stay, and folders that belong together:

```toml
keep = ["~/clients", "/tmp/bench-*"]   # never listed by whydisk spare. Must come first.

[[group]]
name = "Client work"
paths = ["~/work", "/tmp/client-*"]
inside = "Code"
```

`inside` picks the slice it belongs to. `whydisk groups` lists them. The most specific path wins, and changes show up at once,
in saved scans too.

## How it counts

- **size** is space on disk. A file with several names or clones counts once, in the folder that holds the oldest copy.
- **frees** comes from macOS's own figure for what each file doesn't share. Two copies that share everything free nothing
  alone, so the space is credited to the folder that holds them both.
- iCloud files that aren't downloaded count as nothing, and looking doesn't download them.
- Other volumes and external disks are left out.
- The last 12 scans are kept in `~/Library/Application Support/whydisk`, readable only by you.

## Limits

- Things under 20 MB are counted in their folder but not listed.
- Files that share only part of their storage with an edited copy count in full. When that could matter, the report says how much.
- Docker's own figures are shown only when Docker runs on this Mac.
- A size with a "+" is a minimum, because part of the folder could not be read.
- The snapshot figures follow Apple's documentation but haven't been tried on a Mac that has snapshots.
- What macOS locks can be named only roughly: on-device AI models, the Spotlight index, and the filesystem's own records.
- I use it on macOS 27 with Apple silicon. Its tests also run on macOS 15 and on Intel Macs.

MIT license.
