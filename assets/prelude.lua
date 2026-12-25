-- Builders for the interface tree. Positional values become children; false and nil are skipped,
-- and plain lists are flattened, so `cond and ui.text{...}` and `rows` both work inline.
local ui = {}
local function collect(into, list)
  for i = 1, table.maxn(list) do
    local child = list[i]
    if type(child) == "string" or type(child) == "number" then
      table.insert(into, { type = "text", text = tostring(child) })
    elseif type(child) == "table" then
      if child.type then table.insert(into, child) else collect(into, child) end
    end
  end
end
for _, kind in { "column", "row", "box", "text", "input", "icon", "space", "scroll" } do
  ui[kind] = function(props)
    if type(props) == "string" or type(props) == "number" then props = { text = tostring(props) } end
    props = props or {}
    local node, children = { type = kind }, {}
    for key, value in pairs(props) do
      if type(key) ~= "number" then node[key] = value end
    end
    collect(children, props)
    if #children > 0 then node.children = children end
    return node
  end
end
return ui
