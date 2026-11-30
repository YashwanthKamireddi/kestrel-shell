-- (After the palette above.) tokyonight draws everything from `palette` (registered as its
-- `kestrel` style, so its diffs, selections, borders, lualine, bufferline and terminal colours
-- are worked out from it), see-through while the desktop is frosted. kestrel's accent marks
-- only what is on, as the shell does (docs/DESIGN.md): the cursor's line number, the search,
-- the selection, a jump label, the match typed.

local ok, tokyonight = pcall(require, "tokyonight")
if not ok then
  vim.notify("kestrel: the colour scheme is drawn by tokyonight.nvim, which is not installed", vim.log.levels.WARN)
  vim.cmd("highlight clear")
  vim.g.colors_name = "kestrel"
  return
end

require("tokyonight.colors").styles.kestrel = function()
  return vim.deepcopy(palette)
end

-- Kept as tokyonight's options (`setup`), so what reads them later (its lualine theme) sees
-- kestrel's style and material too.
tokyonight.setup({
  style = "kestrel",
  transparent = see_through,
  styles = {
    sidebars = see_through and "transparent" or "dark",
    floats = see_through and "transparent" or "dark",
  },
  on_highlights = function(hl, c)
    hl.CursorLineNr = { fg = k.accent, bold = true }
    hl.Visual = { bg = k.accent_soft }
    hl.Search = { fg = k.on_accent, bg = k.accent }
    hl.IncSearch = { fg = k.on_accent, bg = k.accent, bold = true }
    hl.CurSearch = { link = "IncSearch" }
    hl.MatchParen = { fg = k.accent, bold = true, underline = true }
    hl.FlashLabel = { fg = k.on_accent, bg = k.accent, bold = true }
    hl.SnacksPickerMatch = { fg = k.accent, bold = true }
    hl.BlinkCmpLabelMatch = { fg = k.accent, bold = true }
    hl.TelescopeMatching = { fg = k.accent, bold = true }
    -- Floats keep an edge on the glass (their background is the terminal's).
    if see_through then
      hl.FloatBorder = { fg = c.dark3 }
      hl.WhichKeyBorder = { fg = c.dark3 }
    end
    -- The start screen in the desktop's own look: ink, the keys in the accent (tokyonight
    -- draws its logo lilac, its rows cyan and its keys orange).
    hl.SnacksDashboardHeader = { fg = c.fg_dark }
    hl.SnacksDashboardIcon = { fg = c.dark5 }
    hl.SnacksDashboardDesc = { fg = c.fg }
    hl.SnacksDashboardKey = { fg = k.accent }
    hl.SnacksDashboardSpecial = { fg = k.accent }
    hl.SnacksDashboardFooter = { fg = c.dark3 }
    hl.SnacksDashboardDir = { fg = c.dark3 }
    hl.SnacksDashboardFile = { fg = c.fg }
    -- File icons in ink, as the shell's are (mini.icons gives each type its own colour:
    -- salmon, orange, yellow, scattered through every list).
    for _, name in ipairs({ "Azure", "Blue", "Cyan", "Green", "Grey", "Orange", "Purple", "Red", "Yellow" }) do
      hl["MiniIcons" .. name] = { fg = c.fg_dark }
    end
    -- Headings are words in strength, not colour bands (render-markdown's backgrounds and
    -- tokyonight's six heading colours): ink, bold; bullets and rules quiet.
    for i = 1, 6 do
      -- Ink on no background, not just no background: a group with nothing in it counts as
      -- unset, and render-markdown's own default (H1Bg -> DiffText, a coloured band) took it.
      hl["RenderMarkdownH" .. i .. "Bg"] = { fg = c.fg, bg = c.none }
      hl["RenderMarkdownH" .. i] = { fg = c.fg, bold = true }
      hl["@markup.heading." .. i .. ".markdown"] = { fg = c.fg, bold = true }
      hl["@markup.heading." .. i .. ".marker.markdown"] = { fg = c.dark5, bold = true }
    end
    hl["@markup.heading"] = { fg = c.fg, bold = true }
    hl.RenderMarkdownBullet = { fg = c.dark5 }
    hl.RenderMarkdownTableHead = { fg = c.dark3 }
    hl.RenderMarkdownTableRow = { fg = c.dark3 }
    hl.RenderMarkdownTableFill = { fg = c.dark3 }
    hl.RenderMarkdownDash = { fg = c.dark3 }
    hl.RenderMarkdownCode = { bg = c.bg_highlight }
    hl.RenderMarkdownCodeInline = { fg = c.fg, bg = c.bg_highlight }
    -- The row the picker is on: a neutral step, as a chosen row in the shell (not violet).
    hl.SnacksPickerListCursorLine = { bg = c.fg_gutter }
    hl.SnacksPickerPreviewCursorLine = { bg = c.bg_highlight }
    -- A doc comment is a comment, with or without a tree-sitter parser (Vim's own syntax
    -- files mark it SpecialComment, which tokyonight leaves to Special: bright cyan prose).
    hl.SpecialComment = { fg = c.comment, italic = true }
  end,
})
tokyonight.load()

-- The status line's theme (`lualine/themes/kestrel.lua`) is worked out again from this palette.
vim.g.kestrel_see_through = see_through
vim.g.kestrel_accent = { k.accent, k.on_accent }
package.loaded["lualine.themes.kestrel"] = nil

-- tokyonight names itself; kestrel reloads only the Neovims showing kestrel's scheme.
vim.g.colors_name = "kestrel"
