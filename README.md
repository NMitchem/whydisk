# whydisk

See what is filling your Mac's disk, and what you could delete to free space. A chart for your terminal and
[Rex](https://www.superlogical.com/rex), and answers for Claude Code.

![whydisk showing an invented Mac: a ring chart with slices for code, AI tools, containers, macOS, Xcode, apps and files](assets/whydisk.gif)

Cleaners delete for you, and disk analyzers list folder sizes. whydisk tells you what the space is *for*:

- **All of it.** Docker, Xcode, AI models and macOS itself, adding up to the whole disk.
- **What deleting really frees.** macOS stores many copies once, so a 16 GB folder may free only 2 GB.
- **What grew** since last time.
- **Nothing is deleted or uploaded.** You decide.

## Install

macOS 14 or newer:

```sh
brew install nmitchem/tap/whydisk
whydisk view --demo
```

Without Homebrew:

```sh
mkdir -p ~/.local/bin
curl -fsSL https://github.com/NMitchem/whydisk/releases/latest/download/whydisk-macos.tar.gz | tar xz -C ~/.local/bin whydisk
```

Or with Rust: `cargo install --git https://github.com/NMitchem/whydisk`

Or tell Claude Code: *Install github.com/NMitchem/whydisk and tell me why my disk is full.*

## Use

```sh
whydisk              # scan, then list what the space is for and what grew
whydisk view         # the chart
whydisk spare        # what could go, and what losing it costs
whydisk skill install    # teach Claude Code or Codex to answer "my disk is full"
```

## In Rex

```sh
git clone https://github.com/NMitchem/whydisk ~/.config/rex/plugins/whydisk
```

```lua
-- ~/.config/rex/init.lua, then run: rex config reload
require("plugins.whydisk").setup{ key = "cmd+shift+d" }
```

With [Amber](https://github.com/rawnly/amber): `{ "NMitchem/whydisk", opts = { key = "cmd+shift+d" } }`

How it counts, settings, limits and permissions: [docs/details.md](docs/details.md).

MIT license.
