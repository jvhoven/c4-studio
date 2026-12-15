# Customizing C4 Studio with Lua

C4 Studio runs a Lua file at startup, the same way Neovim runs `init.lua`. Use it to change shortcuts, add your own commands to the command palette and the menus, and run code when a model is opened or saved.

## Where the file lives

| | |
|---|---|
| macOS and Linux | `~/.config/c4studio/init.lua` (or `$XDG_CONFIG_HOME/c4studio/init.lua`) |
| Windows | `%APPDATA%\c4studio\init.lua` |
| Anywhere | Set `C4STUDIO_CONFIG` to a file path |

**Help → Edit Config (init.lua)** (`Ctrl+,`) opens the file in your default editor. If the file doesn't exist yet, it creates one with commented examples first. C4 Studio reloads the file every time you save it. **Help → Reload Config** reloads it by hand.

If `init.lua` has an error, the message shows at the bottom of the window with its line number, for example `init.lua:12: unknown key "enterr"`. Everything registered before the broken line still applies.

The Lua is Lua 5.4. Every command, hook and config load stops after 3 seconds, so an endless loop can't freeze the app.

## Keys

Key strings use GPUI's notation:

- Modifiers come first, joined with `-`: `ctrl-shift-k`, `alt-enter`, `cmd-e`.
- `secondary` means Cmd on macOS and Ctrl on Windows and Linux. Use it for shortcuts that should feel native everywhere: `secondary-shift-l`.
- Named keys are `enter`, `escape`, `tab`, `backspace`, `delete`, `space`, `up`, `down`, `left`, `right`, `home`, `end`, `pageup`, `pagedown`, `insert` and `f1` to `f24`. Every other key is its character: `a`, `1`, `=`, `/`.
- A space makes a sequence: `"g g"` means press `g` twice.

Each binding also has a mode:

- `"global"` works everywhere, including while you type in a field.
- `"canvas"` works only when the diagram has focus. Use this for keys without a modifier, so typing a name never runs a command.

## Rebinding built-in commands

```lua
c4.keymap.set("canvas", "g g", "go_to_landscape")
c4.keymap.set("global", "secondary-shift-e", "export_dsl")
c4.keymap.del("canvas", "tab")            -- Tab no longer selects the next box
```

`c4.keymap.set(mode, keys, command)` adds a key to a built-in command. The command keeps its other keys. A key you bind takes over from whatever had it before in the same mode.

`c4.keymap.del(mode, keys)` removes a key.

The menus and the shortcuts overlay always show your current keys.

Built-in command ids are the menu labels in snake case. Some examples:

- `save`
- `undo`
- `fit_view`
- `add_item_1` to `add_item_4` (the palette slots)
- `nudge_left`
- `go_up`
- `show_shortcuts`
- `open_config`

`c4.commands()` returns all of them as `{ id = …, label = … }` tables:

```lua
for _, c in ipairs(c4.commands()) do print(c.id, c.label) end
```

You can also bind a key straight to a function:

```lua
c4.keymap.set("global", "ctrl-k", function(ctx)
  ctx.notify("You pressed Ctrl+K")
end)
```

## Your own commands

Every command you add appears in the **command palette** (`Cmd+Shift+P` on macOS, `Ctrl+Shift+P` elsewhere), where you find it by typing part of its name. A shortcut and a menu entry are optional.

```lua
c4.command("Mark as AWS Lambda", {
  description = "Sets the technology and icon of the selected box",  -- optional, shown in the palette
  key = "secondary-shift-l",   -- optional; a string or a list of strings
  mode = "global",             -- optional
  menu = "Tools",              -- optional; leave it out to keep the command in the palette only
  run = function(ctx)
    local el = ctx.selection()
    if not el or el.type ~= "element" then return ctx.notify("Select a box first") end
    el.technology = "AWS Lambda"
    el.icon = "aws/lambda"
  end,
})
```

With `menu`, the command also appears in that menu. Naming an existing menu, such as `"Arrange"`, adds the command at its end. A new name, such as `"Tools"`, creates a menu. Commands with a key are listed in the shortcuts overlay too.

In the palette, commands you ran recently are listed first. The palette's own shortcut can be changed like any other: `c4.keymap.set("global", "secondary-k", "command_palette")`.

If you leave `mode` out, a key with a modifier is global and a plain key is canvas-only.

One command run is one undo step, however much it changes. If the command raises an error, none of its changes are kept.

## Hooks

```lua
c4.on("save", function(ctx, path)
  ctx.export("mermaid", "architecture.mmd")   -- written next to the model file
end)

c4.on("open", function(ctx, path)
  ctx.notify("Opened " .. ctx.workspace.name)
end)
```

| Event | When | Argument |
|---|---|---|
| `open` | after a model file is opened | its path |
| `save` | after the model is saved | its path |

Hooks get the same `ctx` as commands. Any edit a hook makes is one undo step, like a command's edits.

## The `ctx` object

Commands and hooks receive `ctx`. Through it they read and change the model.

### Reading the model

| | |
|---|---|
| `ctx.selection()` | The selected element or relationship, or `nil` |
| `ctx.focus()` | The system, container or component whose diagram is open, or `nil` on the landscape |
| `ctx.get(ref)` | An element by id, name or path (`"Shop/API"`), or `nil` |
| `ctx.elements(filter)` | Elements matching `{ kind =, parent =, name =, external = }`; every field is optional, and `name` matches part of the name |
| `ctx.relationships(of)` | All relationships, or only those that cross the edge of element `of` |
| `ctx.workspace` | `.name`, `.description` (both settable) and `.path` |

### Changing the model

| | |
|---|---|
| `ctx.add(kind, name, opts)` | Adds an element. `kind` is `person`, `system`, `container`, `component` or `code`. `opts` can set `parent`, `description`, `technology`, `external`, `database` and `icon`. Returns the element |
| `ctx.connect(a, b, opts)` | Adds the relationship "a uses b". `opts` can set `description` and `technology` |
| `ctx.remove(x)` | Removes an element (with everything inside it) or a relationship |

### Navigation, messages and export

| | |
|---|---|
| `ctx.select(x)` | Selects an element or relationship (`nil` deselects), opening the diagram it's on |
| `ctx.open(x)` | Opens a system's or container's diagram (`nil` opens the landscape) |
| `ctx.notify(msg)` | Shows a message at the bottom of the window |
| `ctx.layout()` | Arranges the boxes of the open diagram top to bottom along the relationships, like Arrange → Auto Layout. Returns `true` when anything moved |
| `ctx.export(format, path)` | Returns the model as `"mermaid"` (the open diagram), `"dsl"` or `"json"`. With a path, also writes the file there. A relative path is relative to the model file |

Wherever an element is expected, you can pass the element itself, its id, its name or its path.

### Elements

Elements are live: reading a field always gives the current value, and setting a field changes the model.

| Field | |
|---|---|
| `id`, `kind`, `path` | read-only |
| `name`, `description`, `technology` | strings |
| `external` | `true` or `false` (people and systems only) |
| `database` | `true` draws a cylinder |
| `icon` | `"pack/name"` or `nil` |
| `parent` | the element it sits in, or `nil` |

| Method | |
|---|---|
| `el:children()` | The elements inside it |
| `el:relationships()` | The relationships that cross its edge |
| `el:connect(other, opts)` | Same as `ctx.connect(el, other, opts)` |
| `el:update{ … }` | Sets several fields at once |
| `el:remove()` | Removes it |
| `el:select()` | Selects it |
| `el:open()` | Opens its diagram |

### Relationships

Relationships have:

- `id`
- `source` and `target` (both elements)
- `description` and `technology` (both settable)

## Other `c4` fields

| | |
|---|---|
| `c4.version` | The app version |
| `c4.platform` | `"macos"`, `"windows"` or `"linux"` |
| `c4.config_path` | Where `init.lua` was loaded from |
| `c4.notify(msg)` | Works while the config loads too |

## Examples

### Give every container on the open diagram a technology

```lua
c4.command("Fill In Technologies", {
  run = function(ctx)
    for _, el in ipairs(ctx.elements({ kind = "container", parent = ctx.focus() })) do
      if el.technology == "" then el.technology = "TBD" end
    end
  end,
})
```

### Add a cache next to the selected container

```lua
c4.command("Add Cache", {
  key = "secondary-shift-r",
  run = function(ctx)
    local api = ctx.selection()
    if not api or api.kind ~= "container" then return ctx.notify("Select a container") end
    local cache = ctx.add("container", api.name .. " Cache",
      { parent = api.parent, technology = "Redis", database = true })
    api:connect(cache, { description = "Caches data in" })
    cache:select()
  end,
})
```

### Vim-style navigation on the diagram

```lua
c4.keymap.set("canvas", "j", "select_next")
c4.keymap.set("canvas", "k", "select_previous")
c4.keymap.set("canvas", "l", "open_selected")
c4.keymap.set("canvas", "h", "go_up")
c4.keymap.set("canvas", "g g", "go_to_landscape")
```
