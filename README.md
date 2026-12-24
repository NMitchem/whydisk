# whydisk

Why is my Mac's disk full? The whole disk as a chart you can walk through, in [Rex](https://www.superlogical.com/rex) and other
terminals.

![whydisk showing an invented Mac: a ring chart with slices for code, AI tools, containers, macOS, Xcode, apps and files](assets/whydisk.gif)

Point at a slice to see what it is, click to go in, click the middle to come back. It says what each folder is for, what grew since
last time, and what deleting would really free. It never deletes or uploads anything.

## Install

macOS 14 or newer:

```sh
mkdir -p ~/.local/bin
curl -fsSL https://github.com/NMitchem/whydisk/releases/latest/download/whydisk-macos.tar.gz | tar xz -C ~/.local/bin whydisk
whydisk view --demo
```

Or with Rust: `cargo install --git https://github.com/NMitchem/whydisk`

## Use

```sh
whydisk              # scan, then list what the space is for and what grew
whydisk view         # the chart
whydisk spare        # what could go, and what losing it costs
whydisk skill install    # teach your coding agent to answer "my disk is full"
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
