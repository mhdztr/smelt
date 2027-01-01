-- Example smelt Lua IDM filter.
-- Usage: smelt convert notes.md -t html --filter examples/uppercase-headings.lua

local function uppercase_inlines(inlines)
  for _, node in ipairs(inlines) do
    if node.Text then
      node.Text = string.upper(node.Text)
    elseif node.Strong then
      uppercase_inlines(node.Strong)
    elseif node.Emph then
      uppercase_inlines(node.Emph)
    elseif node.Strikethrough then
      uppercase_inlines(node.Strikethrough)
    elseif node.Link then
      uppercase_inlines(node.Link.inlines)
    end
  end
end

function filter(doc)
  for _, block in ipairs(doc.blocks or {}) do
    if block.Heading then
      uppercase_inlines(block.Heading.inlines)
    end
  end
  return doc
end
