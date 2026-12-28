-- Rex's config. Most of it comes from rex-acp, which writes
-- ~/.config/rex/rex-acp.lua (`rex-acp rex-setup`) and keeps it up to date.
-- See rex-acp's README, "Set up Rex".
do
  local acp = loadfile(os.getenv("HOME") .. "/.config/rex/rex-acp.lua")
  if acp ~= nil then acp() end
end

-- What Claude Code was used for, as charts in a floating pane over the tab.
-- The key opens it and closes it again, as does q in it. The program is this
-- repo's scripts/claude-statusline.
rex.action{
  name     = "claude_usage",
  title    = "Claude Usage",
  keywords = "claude usage cost limits issues trends charts analytics",
  run      = function()
    local view, err = rex.session.view{}
    if err ~= nil then error(err, 0) end
    for _, window in ipairs(view.windows) do
      for _, layer in ipairs(window.layers) do
        local block = layer.blocks[1]
        if window.window_id == view.active_window_id and layer.kind == "floating"
            and block ~= nil and block.label == "Claude usage" then
          local _, why = rex.session.close_layer{ layer_id = layer.layer_id }
          if why ~= nil then error(why, 0) end
          return
        end
      end
    end
    local _, why = rex.session.new_layer{
      bounds = { 0.03, 0.04, 0.94, 0.92 },
      focus  = true,
      layout = rex.layout.block{
        flavor  = "com.superlogical.terminal.shell",
        label   = "Claude usage",
        options = {
          shell   = "none",
          command = { os.getenv("HOME") .. "/.cargo/bin/claude-statusline", "usage" },
        },
      },
    }
    if why ~= nil then error(why, 0) end
  end,
}
rex.bind("cmd+u", "claude_usage")
