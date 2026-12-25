-- Adds a web search row under your results.
return {
  search = function(query)
    if #query < 2 then return {} end
    return { {
      title = "Search the web for “" .. query .. "”",
      subtitle = "DuckDuckGo",
      glyph = "⌕",
      action = { open = "https://duckduckgo.com/?q=" .. url_encode(query) },
    } }
  end,
}
