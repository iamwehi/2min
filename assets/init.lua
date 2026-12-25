-- 2min interface. Edit this file, or press the hotkey and type "@" plus what you want.
local function theme(dark, agent)
  local t = dark
    and { text = "#ffffff", muted = "#ffffff99", accent = "#0a84ff", hover = "#ffffff1f" }
    or { text = "#1d1d1f", muted = "#1d1d1f99", accent = "#0a6cff", hover = "#0000001a" }
  if agent then
    t.muted = dark and "#ffffffbf" or "#1d1d1fbf"
    t.accent = dark and "#9d6bff" or "#6d35e0"
    t.field = dark and "#9d6bff33" or "#6d35e01f"
    t.line = dark and "#b794ff99" or "#6d35e080"
  end
  return t
end

-- The panel turns violet for "@", and more so while the agent works.
local function agent_tint(s)
  if s.agent.running then return s.dark and "#6a2cff99" or "#9a6bff80" end
  return s.dark and "#5a2bd666" or "#a985ff4d"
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
    message = #s.results > 0 and "Pick a session to continue, or type a new request."
      or "Type a request and press ↵.  undo reverts the last change."
  end
  return ui.row{
    width = "fill", padding = { 8, 12 }, gap = 10, align = "center",
    ui.box{ width = 8, height = 8, radius = 4, bg = a.running and t.accent or t.muted },
    ui.text{ text = message, size = 13, color = a.running and t.text or t.muted, width = "fill" },
  }
end

-- An open session: the whole conversation, newest at the bottom.
local function session_view(ui, t, s)
  local a, turns = s.agent, {}
  local last = s.session.turns[#s.session.turns]
  for i, turn in ipairs(s.session.turns) do
    local working = turn == last and a.running
    turns[i] = ui.column{
      width = "fill", gap = 10,
      ui.row{
        width = "fill",
        ui.space{ width = "fill" },
        ui.box{ max_width = 480, padding = { 8, 14 }, radius = 16, bg = t.field,
                ui.text{ text = turn.prompt, size = 14, color = t.text } },
      },
      ui.row{
        width = "fill", padding = { 0, 60, 0, 4 }, gap = 10, align = "center",
        working and ui.box{ width = 8, height = 8, radius = 4, bg = t.accent },
        ui.text{ text = working and a.status or turn.reply ~= "" and turn.reply or "Not finished",
                 size = 14, color = (working or turn.reply == "") and t.muted or t.text, width = "fill" },
      },
    }
  end
  return ui.column{
    width = "fill", height = "fill", padding = { 6, 12 }, gap = 12,
    ui.row{
      width = "fill", gap = 10, align = "center",
      ui.text{ text = s.session.title, size = 16, weight = "semibold", color = t.text, width = "fill", wrap = false },
      ui.text{ text = "esc  all sessions", size = 12, color = t.muted },
    },
    ui.scroll{ width = "fill", height = "fill", anchor = "end", ui.column{ width = "fill", gap = 18, turns } },
    not a.running and a.reply ~= "" and a.reply ~= last.reply
      and ui.text{ text = a.reply, size = 13, color = t.muted },
  }
end

local function badge(ui, t, s)
  return ui.box{
    padding = { 4, 10 }, radius = 11, bg = t.accent,
    ui.text{ text = s.agent.running and "Working" or "Agent", size = 12, weight = "semibold", color = "#ffffff" },
  }
end

return {
  hotkey = "super+space",
  width = 680,
  glass = function(s)
    return { style = "regular", radius = 26, tint = s.mode == "agent" and agent_tint(s) or nil }
  end,

  view = function(s, ui)
    local agent = s.mode == "agent"
    local t = theme(s.dark, agent)
    local rows = {}
    for i, item in ipairs(s.results) do
      rows[i] = result_row(ui, t, item, i, s.selected)
    end
    return ui.column{
      width = "fill", height = s.session and s.height or nil, padding = 10, gap = 6,
      -- One row for both modes: moving the input elsewhere in the tree would drop its focus.
      ui.row{
        width = "fill", padding = { 0, 12, 0, 0 }, gap = 10, align = "center",
        radius = 16, bg = t.field, border = { color = t.line or "#00000000", width = 1 },
        ui.input{ placeholder = s.mode == "agent" and "Describe a change" or "Search, or @ to change me", size = 24, padding = { 8, 12 },
                  color = t.text, muted = t.muted, accent = t.accent },
        agent and badge(ui, t, s),
      },
      agent and not s.session and agent_panel(ui, t, s),
      s.session and session_view(ui, t, s),
      #rows > 0 and ui.column{ width = "fill", gap = 2, rows },
    }
  end,
}
