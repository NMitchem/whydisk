-- Rex plugin: adds "Where My Disk Went" and "Where My Disk Went: Scan Again" to the command palette.
--
--   require("plugins.whydisk").setup{ key = "cmd+shift+d" }
--
-- Options:
--   key      a key that opens the last scan (default: none)
--   ratio    the share of the pane the chart takes, from 0 to 1 (default: 0.6)
--   command  how to run whydisk, if it isn't on your shell's PATH (default: "whydisk")
local M = {}

function M.setup(opts)
  opts = opts or {}

  local function open(ctx, ...)
    if not ctx.block_id then error("Focus a pane first", 0) end
    local result, err = rex.session.new_split{
      anchor_id = ctx.block_id,
      direction = "horizontal",
      side      = "after",
      ratio     = 1 - (opts.ratio or 0.6),
      focus     = true,
      layout    = rex.layout.block{
        flavor  = "com.superlogical.terminal.shell",
        label   = "Disk",
        options = { command = { opts.command or "whydisk", "view", ... } },
      },
    }
    if not result then error(err, 0) end
  end

  rex.action{
    name        = "whydisk",
    title       = "Where My Disk Went",
    description = "Show the last scan of this Mac's disk as a ring chart",
    category    = "Tools",
    keywords    = "disk space storage usage full",
    run         = function(ctx) open(ctx) end,
  }

  rex.action{
    name        = "whydisk_scan",
    title       = "Where My Disk Went: Scan Again",
    description = "Scan the whole disk, which takes about a minute, then show it",
    category    = "Tools",
    keywords    = "disk space storage usage full rescan",
    run         = function(ctx) open(ctx, "--scan") end,
  }

  if opts.key then rex.bind(opts.key, "whydisk") end
end

return M
