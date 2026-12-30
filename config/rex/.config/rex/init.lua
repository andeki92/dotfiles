-- Rex's config. Most of it comes from rex-acp, which writes
-- ~/.config/rex/rex-acp.lua (`rex-acp rex-setup`) and keeps it up to date.
-- See rex-acp's README, "Set up Rex".
do
  local acp = loadfile(os.getenv("HOME") .. "/.config/rex/rex-acp.lua")
  if acp ~= nil then acp() end
end

-- Opens `options` as a terminal in a floating pane over the tab, or closes the
-- pane of that label if it is there, so one key does both.
local function toggle(label, options)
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
  options.shell = "none"
  local _, why = rex.session.new_layer{
    bounds = { 0.03, 0.04, 0.94, 0.92 },
    focus  = true,
    layout = rex.layout.block{
      flavor  = "com.superlogical.terminal.shell",
      label   = label,
      options = options,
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
    toggle("Tally", { command = { home .. "/.cargo/bin/tally" } })
  end,
}
rex.bind("cmd+u", "tally")

-- The tasks of the project the focused pane is in, as a tree (this repo's
-- scripts/grove). p in it switches to another of the projects cmd+b lists.
rex.action{
  name     = "grove",
  title    = "Grove",
  keywords = "issues tasks epics tree blockers gitlab github project work",
  run      = function()
    local command = { home .. "/.cargo/bin/grove" }
    local list = loadfile(home .. "/.config/rex/projects.lua")
    local read, projects = pcall(list or function() end)
    if read and type(projects) == "table" then
      for _, project in ipairs(projects) do
        local dir = project.dir:gsub("^~", function() return home end)
        table.insert(command, "--project")
        table.insert(command, project.label .. "=" .. dir)
      end
    end
    -- Without a folder it starts at home, where grove asks for a project.
    local about = rex.block.call("com.superlogical.terminal", "process", {})
    local front = about and about.foreground
    toggle("Grove", { command = command, cwd = front and front.cwd or home })
  end,
}
rex.bind("cmd+i", "grove")
