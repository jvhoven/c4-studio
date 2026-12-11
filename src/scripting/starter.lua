-- C4 Studio config. Runs at startup and again every time you save this file.
-- Errors show at the bottom of the window. Everything here is optional.
--
-- Keys use GPUI notation: "ctrl-shift-k", "alt-enter", "g g" (a sequence).
-- "secondary" means Cmd on macOS and Ctrl elsewhere.
-- Modes: "global" works everywhere, "canvas" only on the diagram (so plain
-- keys don't get in the way while you type in a field).

-- Rebind built-in commands. c4.commands() lists their ids.
-- c4.keymap.set("canvas", "g g", "go_to_landscape")
-- c4.keymap.set("global", "secondary-shift-e", "export_dsl")
-- c4.keymap.del("canvas", "tab")

-- Your own command. It's always in the command palette (Cmd/Ctrl+Shift+P);
-- key, menu and description are optional.
-- c4.command("Mark as AWS Lambda", {
--   description = "Sets the technology and icon of the selected box",
--   key = "secondary-shift-l",
--   menu = "Tools",
--   run = function(ctx)
--     local el = ctx.selection()
--     if not el or el.type ~= "element" then return ctx.notify("Select a box first") end
--     el.technology = "AWS Lambda"
--     el.icon = "aws/lambda" -- needs the AWS pack: c4 icons import aws <folder>
--   end,
-- })

-- Fill in what's missing on every container of the open system.
-- c4.command("Default Technologies", {
--   run = function(ctx)
--     for _, el in ipairs(ctx.elements({ kind = "container", parent = ctx.focus() })) do
--       if el.technology == "" then el.technology = "TBD" end
--     end
--   end,
-- })

-- Keep a Mermaid copy of the landscape next to the model on every save.
-- c4.on("save", function(ctx, path)
--   ctx.export("mermaid", "architecture.mmd")
-- end)
