-- 2min interface. Edit this file, or press the hotkey and type "@" plus what you want.
local function theme(dark)
  if dark then
    return { text = "#ffffff", muted = "#ffffff99", accent = "#0a84ff", hover = "#ffffff1f" }
  end
  return { text = "#1d1d1f", muted = "#1d1d1f99", accent = "#0a6cff", hover = "#0000001a" }
end

local function result_row(ui, t, item, index, selected)
  local on = index == selected
  return ui.row{
    on_press = { run = index },
    width = "fill", padding = { 8, 12 }, gap = 12, align = "center",
    radius = 12, bg = on and t.hover or nil,
    item.icon and ui.icon{ src = item.icon, size = 32 }
      or ui.box{ width = 32, height = 32, radius = 8, bg = t.accent, align = "center",
                 ui.text{ text = item.glyph or "•", color = "#ffffff", size = 16 } },
    ui.column{
      width = "fill", gap = 2,
      ui.text{ text = item.title, size = 15, color = t.text, wrap = false },
      item.subtitle and ui.text{ text = item.subtitle, size = 12, color = t.muted, wrap = false },
    },
    on and ui.text{ text = "↵", size = 13, color = t.muted },
  }
end

local function agent_panel(ui, t, s)
  local a = s.agent
  local message = a.running and a.status or a.reply
  if message == "" then
    message = "Describe a change and press ↵.  @undo reverts the last one."
  end
  return ui.row{
    width = "fill", padding = { 10, 12 }, gap = 10, align = "center",
    ui.box{ width = 8, height = 8, radius = 4, bg = a.running and t.accent or t.muted },
    ui.text{ text = message, size = 13, color = t.muted, width = "fill" },
  }
end

return {
  hotkey = "super+space",
  width = 680,
  glass = { style = "regular", radius = 26 },

  view = function(s, ui)
    local t = theme(s.dark)
    local rows = {}
    for i, item in ipairs(s.results) do
      rows[i] = result_row(ui, t, item, i, s.selected)
    end
    return ui.column{
      width = "fill", padding = 10, gap = 6,
      ui.input{ placeholder = "Search, or @ to change me", size = 24, padding = { 8, 12 },
                color = t.text, muted = t.muted, accent = t.accent },
      s.mode == "agent" and agent_panel(ui, t, s),
      #rows > 0 and ui.column{ width = "fill", gap = 2, rows },
    }
  end,
}
