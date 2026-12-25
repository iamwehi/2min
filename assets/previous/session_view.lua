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

