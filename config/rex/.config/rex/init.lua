-- Rex's config. Most of it comes from rex-acp, which writes
-- ~/.config/rex/rex-acp.lua (`rex-acp rex-setup`) and keeps it up to date.
-- See rex-acp's README, "Set up Rex".
do
  local acp = loadfile(os.getenv("HOME") .. "/.config/rex/rex-acp.lua")
  if acp ~= nil then acp() end
end

-- After a server restart Rex resumes each Claude Code conversation in its pane
-- (Program Resume), from a fresh shell. It gives back only the variables a rule
-- keeps, so these are the ones `c` sets (config/zsh's eager/47-ai.zsh): without
-- them a resumed agent loses Code Mode or its workspace, or gets your gitlab.com
-- credential helper back. A Rex too old to resume programs has no rex.set.
for _, name in ipairs(rex.set and {
  "CLAUDE_CODE_EXPERIMENTAL_CODE_MODE",
  "DO_NOT_TRACK",
  "ANTHROPIC_PROFILE",
  "GIT_CONFIG_COUNT",
} or {}) do
  rex.set("resume.trust.claude.env." .. name, "keep")
end

-- Starts one of this repo's programs, named by $1, on the machine the pane is
-- on. Its home can differ from this one's, so only that machine's shell can
-- say where the program is.
local start = [=[
program="$HOME/.cargo/bin/$1"
shift
[ -x "$program" ] && exec "$program" "$@"
printf '%s is not installed on %s. Press return to close.' "$program" "$(hostname)"
read -r _
]=]

-- Opens `program` with `args` in a floating pane over the tab, or closes the
-- pane of that label if it is there, so one key does both. Keys run this file on
-- the Mac they are pressed on, but its rex.session calls go to the server that
-- has the tab, so over a remote session the program runs on that machine.
local function toggle(label, program, args, cwd)
  local view, err = rex.session.view{}
  if err ~= nil then error(err, 0) end
  for _, window in ipairs(view.windows) do
    for _, layer in ipairs(window.layers) do
      local block = layer.blocks[1]
      if window.window_id == view.active_window_id and layer.kind == "floating"
          and block ~= nil and block.label == label then
        local _, why = rex.session.close_layer{ layer_id = layer.layer_id }
        if why ~= nil then error(why, 0) end
        return
      end
    end
  end
  local command = { "/bin/sh", "-c", start, "rex-pane", program }
  for _, arg in ipairs(args) do table.insert(command, arg) end
  local _, why = rex.session.new_layer{
    bounds = { 0.03, 0.04, 0.94, 0.92 },
    focus  = true,
    layout = rex.layout.block{
      flavor  = "com.superlogical.terminal.shell",
      label   = label,
      options = { command = command, cwd = cwd, shell = "none" },
    },
  }
  if why ~= nil then error(why, 0) end
end

local home = os.getenv("HOME")

-- What agents' work went to, as charts (this repo's scripts/tally).
rex.action{
  name     = "tally",
  title    = "Tally",
  keywords = "claude usage cost limits issues trends charts analytics",
  run      = function()
    toggle("Tally", "tally", {})
  end,
}
rex.bind("cmd+u", "tally")

-- The tasks of the project the focused pane is in, as a tree (this repo's
-- scripts/grove). p in it switches to another of the projects cmd+b lists.
rex.action{
  name     = "grove",
  title    = "Grove",
  keywords = "issues tasks epics tree blockers gitlab github project work",
  run      = function(ctx)
    -- This Mac's projects and home mean nothing on another machine, which
    -- ctx.server names when the tab is there.
    local here = ctx.server == nil
    local args = {}
    local list = here and loadfile(home .. "/.config/rex/projects.lua")
    local read, projects = pcall(list or function() end)
    if read and type(projects) == "table" then
      for _, project in ipairs(projects) do
        local dir = project.dir:gsub("^~", function() return home end)
        table.insert(args, "--project")
        table.insert(args, project.label .. "=" .. dir)
      end
    end
    -- Without a folder it starts at home, where grove asks for a project.
    local about = rex.block.call("com.superlogical.terminal", "process", {})
    local front = about and about.foreground
    toggle("Grove", "grove", args, front and front.cwd or (here and home or nil))
  end,
}
rex.bind("cmd+i", "grove")
