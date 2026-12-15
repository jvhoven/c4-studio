---
name: c4-model
description: Read, draw and update C4 architecture models (.c4.json files from C4 Studio) with the `c4` CLI, and customize the C4 Studio app with Lua (init.lua shortcuts, command palette commands, hooks). Use when asked to diagram a system's architecture, document it as C4, answer questions about a .c4.json model, or add commands, keybindings or automation to C4 Studio.
---

# C4 models with the `c4` CLI

C4 Studio stores a software architecture model in one `.c4.json` file. The `c4`
command line tool reads and edits that file. The desktop app (`c4studio`) shows
it as diagrams and reloads it automatically when the file changes, so the person
can watch while you work. Never edit the JSON by hand; always go through `c4`.

## Setup

- Point every command at the model: `export C4_FILE=path/to/model.c4.json`, or
  pass `-f path` each time.
- If `c4` isn't on PATH, build it from the C4 Studio repo:
  `cargo build --release -p c4-cli` (binary at `target/release/c4`).
- Add `--json` to any command for machine-readable output.

## The C4 levels

| Kind        | Lives in            | Means                                                     |
|-------------|---------------------|-----------------------------------------------------------|
| `person`    | top level           | A user or role                                            |
| `system`    | top level           | A software system; `--external` if someone else owns it   |
| `container` | a system            | Something that runs or stores data: app, API, DB, queue    |
| `component` | a container         | A module inside a container: controller, service, handler |
| `code`      | a component         | Level 4: a class, interface or function; put "Class", "Interface" etc. in `-t` |

Relationships connect any two elements that aren't nested in each other. Draw
them at the most detailed level you know (component → container, say): the
diagrams lift them to each level automatically.

## Naming elements

Anywhere an element is expected you can use its id (`container-508dcd2e`), its
name if unique (`"Ticket API"`), or a path (`"Ticketing/Ticket API"`).
Relationships take an id or `"Source -> Target"`. Errors suggest close matches.

## Reading a model

```sh
c4 show                    # whole model as a tree, with ids
c4 show "Ticketing"        # one system and everything inside it
c4 view                    # Level 1: what the landscape diagram shows
c4 view "Ticketing"        # Level 2: containers of a system, plus what's around it
c4 view "Ticket API"       # Level 3: components of a container
c4 view "Pay Handler"      # Level 4: code inside a component
c4 get "Ticket API"        # fields, children, incoming/outgoing relationships
c4 list --kind container --in "Ticketing"
c4 validate                # errors exit 1; warnings flag missing descriptions etc.
c4 export --format mermaid --view "Ticketing"   # Mermaid C4 for a doc or PR
c4 export --format dsl -o model.dsl             # Structurizr DSL
```

After adding or connecting several elements, run `c4 layout` (all diagrams, or `c4 layout "Ticketing"` for one) so the boxes are arranged top to bottom along the relationships. It replaces any positions already set, so skip it when the user has placed boxes by hand.

Answer questions from `view`/`get` output instead of guessing.

## Drawing a model

Work top-down, one level at a time:

```sh
c4 init --name "Ticketing" -d "Concert ticket sales"
c4 add person "Fan" -d "Buys concert tickets"
c4 add system "Ticketing" -d "Sells tickets and issues QR codes"
c4 add system "Stripe" -d "Card payments" --external
c4 add container "Ticket API" --in Ticketing -t "AWS Lambda, Rust" -d "Reserves seats and issues tickets"
c4 add container "Orders" --in Ticketing -t "DynamoDB" -d "Orders and seat holds" --database
c4 add component "Pay Handler" --in "Ticket API" -t "Lambda handler" -d "Confirms payment"
c4 connect Fan "Ticket API" -d "Buys tickets with" -t HTTPS
c4 connect "Pay Handler" Stripe -d "Charges cards with" -t HTTPS
c4 validate
```

Then fix with `c4 update ELEMENT [--name] [-d] [-t] [--external true|false]
[--shape box|database] [--icon ICON|none]`, `c4 update-rel REL [-d] [-t]
[--reverse]`, `c4 remove ELEMENT` (removes what's inside it too) and
`c4 disconnect REL`. `add` refuses duplicates; use `update` instead.

Good models:
- Give every element a one-line description of what it does, and every
  container and component a technology.
- Word relationships as what the source does: "Reads orders from",
  "Sends emails using". Add a protocol with `-t`.
- Mark databases, buckets and tables with `--database`.
- Level 4 (`code`) is optional and only worth it for the few components the
  reader needs to see inside. Exports: Mermaid draws it as a class diagram;
  Structurizr DSL has no code level, so those elements are left out and their
  relationships are written against the components that hold them.
- Keep a diagram to about 5–12 boxes; split bigger systems into more containers
  or components rather than piling up elements.
- When documenting an existing codebase, read it first (deploy configs, service
  entry points, clients for other services), then model what is actually there.
- Finish with `c4 validate` and fix any errors and warnings.

## Icons

Any element can show an icon, written `pack/name`. A built-in `c4` pack
(api, database, queue, function, cache, gateway, storage, user, …) is always
there; vendor packs such as AWS are imported from their SVG downloads.

```sh
c4 icons packs                     # installed packs and where they live
c4 icons search lambda             # find icon ids
c4 add container "Thumbnailer" --in Media -t "AWS Lambda" --icon aws/lambda
c4 update "Orders" --icon aws/dynamodb
c4 icons import aws ~/Downloads/Asset-Package   # unzipped AWS Architecture Icons
```

Always pick icons from `c4 icons search` results; a wrong id is refused with
suggestions. Imports go to `.c4-icons/` next to the model (shared with the repo)
or, with `--user`, to the user's data folder. If the person wants AWS, Azure or
GCP icons and the pack isn't installed, ask them to download the provider's
official icon set and run the import; don't invent icons.

## Customizing the app with Lua

C4 Studio runs an `init.lua` at startup and reloads it when the file is saved,
like Neovim. It can rebind keys, add commands to the command palette
(Cmd/Ctrl+Shift+P) and menus, and run code when a model is opened or saved.
Read `references/lua.md` for the full API before writing one.

- Find the file with `c4studio --config-path`. Typically it is
  `~/.config/c4studio/init.lua` on macOS and Linux, and
  `%APPDATA%\c4studio\init.lua` on Windows. On macOS the binary is
  `/Applications/C4 Studio.app/Contents/MacOS/c4studio`.
- It's the person's file: add to it and keep what's there. Don't rewrite it.
- Check your work without opening a window:
  `c4studio --check-config [path]` lists the commands, keys and hooks it
  registers, or prints the error with its line and exits 1.
- Built-in command ids for `c4.keymap.set` come from `c4studio --list-commands`.

```lua
c4.keymap.set("canvas", "g g", "go_to_landscape")    -- "canvas": only on the diagram
c4.command("Mark as Lambda", {                       -- always in the command palette
  description = "Sets the technology of the selected box",
  key = "secondary-shift-l",                         -- optional; secondary = Cmd/Ctrl
  menu = "Tools",                                    -- optional
  run = function(ctx)
    local el = ctx.selection()
    if not el or el.type ~= "element" then return ctx.notify("Select a box first") end
    el.technology = "AWS Lambda"
  end,
})
c4.on("save", function(ctx, path) ctx.export("mermaid", "architecture.mmd") end)
```

Prefer `ctx` inside commands for interactive edits. Use the `c4` CLI for
one-off changes to a model file.

## Notes

- Every edit is saved immediately and atomically; there's no separate save step.
- The app keeps its own undo history and reloads your changes, unless the person
  has unsaved edits open, in which case it warns them instead of overwriting.
- Box positions are the app's concern; new elements are placed automatically.
