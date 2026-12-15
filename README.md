# C4 Studio

A desktop editor for [C4 model](https://c4model.com) software architecture diagrams, written in Rust on **GPUI**, the GPU-accelerated UI framework behind the Zed editor.

You draw one model and look at it at different zoom levels:

| Level | Diagram | Shows |
|---|---|---|
| 1 | System Context | People and software systems |
| 2 | Containers | The apps, services and databases inside one system |
| 3 | Components | The modules inside one container |
| 4 | Code | The classes, interfaces and functions inside one component |

Double-click a system, container or component to go one level down. The breadcrumb at the top (or **Esc**) takes you back up.

## Features

- **One model, many diagrams.** Relationships you draw between components automatically show up one level higher, between their containers or systems ("implied relationships"). Duplicates are merged.
- **Context comes along.** A container diagram shows the people and outside systems connected to that system's containers, outside a dashed boundary.
- **Direct manipulation.** Drag boxes to move them. Drag the **+** handle, or Shift-drag a box, onto another box to connect them. Click a line or its label to edit it.
- **Readable arrows.** Relationships are drawn as elbows that leave a box on the side facing their target, each with its own attachment point, routed around the boxes in between and kept apart from each other. Labels sit where they cover nothing. Hover or select a box and its arrows light up while the rest fade back. View → Toggle Straight Arrows switches to plain straight lines.
- **Inspector.** Edit the name, description and technology. Mark elements as external, draw containers as databases, reverse or delete relationships, and see every relationship of an element and of the things inside it.
- **Model tree.** Every element in a hierarchy. Click to jump to the diagram it's in.
- **Undo/redo** for everything, including typing.
- **Files.** Saves as readable JSON (`*.c4.json`). **Export DSL** writes [Structurizr DSL](https://docs.structurizr.com/dsl), with views and styles, so you can hand a model to the wider C4 tooling.
- **Icons.** Put an icon on any box: a built-in pack of line icons, plus vendor packs (AWS, Azure, GCP…) you import from their official SVG downloads. Pick them in the inspector or with the CLI.
- **`c4` command line tool and agent skill.** Read and edit a model from the terminal or let an AI agent do it. The app reloads the file live while it changes, so you can watch an agent draw.
- Pan, zoom (scroll, or Ctrl+scroll on a trackpad) and fit to screen. Bundled Inter font, so it looks the same on macOS, Windows and Linux.

## Download

Ready-made builds for **macOS** (Apple silicon, macOS 12+; Intel Macs aren't supported) and **Windows** (x64) are on the [Releases page](https://github.com/jvhoven/c4-studio/releases):

- `C4-Studio-<version>-macos.dmg`: open it and drag **C4 Studio** to Applications.
- `c4-<version>-macos-arm64.tar.gz`: the `c4` command line tool and the agent skill.
- `C4-Studio-<version>-windows-x64.zip`: `c4studio.exe`, `c4.exe` and the agent skill.

On macOS you can also use Homebrew:

```sh
brew install --cask jvhoven/tap/c4-studio   # the app
brew install jvhoven/tap/c4                 # the command line tool
```

`brew upgrade` picks up new releases. The cask clears the download quarantine, so the app opens without the right-click step below.

Builds aren't signed by default. On macOS, the first time, right-click the app and choose **Open** (or run `xattr -dr com.apple.quarantine "/Applications/C4 Studio.app"`). On Windows, SmartScreen may ask you to confirm with **More info → Run anyway**.

### How releases are made

`.github/workflows/build.yml` runs the tests on Linux for every push to `main` and every pull request. The macOS and Windows packages are only built for version tags, because those build machines are slower to get and use more Actions minutes. To build them without releasing, use **Actions → Build → Run workflow**; the packages appear under the run's **Artifacts**. Push a version tag to publish a release:

```sh
git tag -a v1.5.0 -m "C4 Studio 1.5.0"
git push origin v1.5.0
```

The release job also publishes the macOS downloads to [jvhoven/homebrew-tap](https://github.com/jvhoven/homebrew-tap) and updates the cask and formula there from the templates in `packaging/homebrew/` (via `scripts/update-tap.sh`). Homebrew can't download from a private repository, which is why the files go to the public tap. This needs a repository secret `TAP_TOKEN`: a fine-grained token with **Contents: read and write** on the tap repo. Without it the tap step is skipped.

The packaging scripts also run locally: `scripts/package-macos.sh` on a Mac with Xcode, `scripts/package-windows.ps1` on Windows. To sign the macOS app with a Developer ID, add the repository secrets `MACOS_CERTIFICATE` (base64 of a `.p12` export), `MACOS_CERTIFICATE_PASSWORD` and `MACOS_SIGNING_IDENTITY` (such as `Developer ID Application: Your Name (TEAMID)`).

## Build and run

Needs a **recent stable Rust**. GPUI 0.3 uses standard-library features stabilised in 2026. If the build stops with `use of unstable library feature`, run `rustup update`.

```sh
cargo run --release                      # opens with an empty model
cargo run --release -- path/to/model.c4.json
cargo test --workspace                   # model, layout, export and icon tests
cargo build --release -p c4-cli          # the `c4` command line tool
```

On **Linux** you also need the X11/Wayland and Vulkan development packages. On Debian or Ubuntu:

```sh
sudo apt install libxkbcommon-dev libxkbcommon-x11-dev libwayland-dev \
                 libvulkan-dev libfontconfig-dev libfreetype-dev
```

On macOS you need Xcode (for Metal). Windows needs no extras.

### Building the Windows .exe from WSL

GPUI's Windows renderer embeds HLSL shaders that only Microsoft's `fxc.exe` can compile, so a plain cross-compile stops with "Release builds for Windows compile shaders with fxc.exe". `scripts/build-windows-from-wsl.sh` gets around this. WSL can run Windows programs, so the script compiles the shaders with the `fxc.exe` from your Windows SDK, then builds with [cargo-xwin](https://github.com/rust-cross/cargo-xwin).

One-time setup in WSL:

```sh
rustup target add x86_64-pc-windows-msvc
cargo install --locked cargo-xwin
sudo apt install clang lld llvm
```

On the Windows side you need the Windows SDK, which comes with the Visual Studio Build Tools, for `fxc.exe`. If it's installed somewhere unusual, set `GPUI_FXC_PATH`.

Then, from the project folder in WSL:

```sh
scripts/build-windows-from-wsl.sh          # release build
scripts/build-windows-from-wsl.sh --debug  # debug build
```

It prints the Windows path of `c4studio.exe`. The first run of cargo-xwin downloads Microsoft's CRT and SDK headers, which means accepting their license.

## The `c4` command line tool

`c4` works on the same `.c4.json` files. Point it at one with `-f` or `C4_FILE`, refer to elements by name, path (`"Shop/Store API"`) or id, and add `--json` for machine-readable output.

```sh
export C4_FILE=shop.c4.json
c4 init --name "Shop"
c4 add person "Customer" -d "Buys books"
c4 add system "Shop" -d "Online bookshop"
c4 add container "Store API" --in Shop -t "AWS Lambda" --icon aws/lambda
c4 add container "Orders" --in Shop -t "DynamoDB" --database
c4 connect Customer "Store API" -d "Places orders with" -t HTTPS
c4 show                    # the whole model as a tree
c4 view Shop               # what the container diagram shows, with lifted relationships
c4 get "Store API"         # details, children and relationships
c4 validate                # errors and missing descriptions or technologies
c4 export --format mermaid --view Shop    # or --format dsl / json
c4 layout                  # arrange every diagram top to bottom (or: c4 layout Shop)
```

Run `c4 help <command>` for the rest (`update`, `remove`, `update-rel`, `disconnect`, `list`, `icons`). Every edit is saved immediately. If the file is open in C4 Studio, the app picks the change up within a second. If you have unsaved edits in the app, it warns you instead of overwriting them.

### Agent skill

`.claude/skills/c4-model/SKILL.md` teaches an agent (Claude Code, or anything that reads skills) to use `c4`: how the levels work, how to read a model, how to draw one top-down, how to pick icons, and how to customize the app with `init.lua` (the Lua reference ships with it). Claude Code finds it automatically when you work in this repo.

To install it anywhere else, use the [skills CLI](https://github.com/vercel-labs/skills) (needs Node.js):

```sh
# Into the current project, for the agents it finds there
npx skills add jvhoven/c4-studio --skill c4-model

# For your user, in every project
npx skills add jvhoven/c4-studio --skill c4-model -g
```

The skill drives the `c4` command line tool, so put `c4` on your `PATH` too: it's in the release downloads, or build it with `cargo install --path crates/c4-cli`.

## Icon packs

The built-in `c4` pack (api, database, queue, function, cache, gateway, storage, user and more) is always there. To add a vendor pack, download its official icon set, unzip it, and import the folder:

```sh
c4 icons import aws ~/Downloads/Asset-Package_07312025      # AWS Architecture Icons
c4 icons import azure ~/Downloads/Azure_Public_Service_Icons
c4 icons import gcp ~/Downloads/google-cloud-icons --user
c4 icons search lambda                                      # -> aws/lambda, ...
```

Import cleans up the vendors' file names (`Arch_AWS-Lambda_48.svg` becomes `aws/lambda`) and keeps one size per icon. By default the pack goes in a `.c4-icons/` folder next to the model, so you can commit it with the repo. `--user` installs it for every model instead (`~/.local/share/c4studio/icons` on Linux, `%APPDATA%\c4studio\icons` on Windows, `~/Library/Application Support/c4studio/icons` on macOS). `C4_ICONS_DIR` adds one more place to look. A pack is just a folder of SVGs, so you can make your own too.

## Keyboard shortcuts

Every command is in the menu bar with its shortcut: the native menu bar on macOS, and **File · Edit · Add · Arrange · View · Navigate · Help** (plus any menus your `init.lua` adds) at the top of the window on Windows and Linux. **Help → Keyboard Shortcuts** (`Ctrl+/` or `F1`) shows them all at once. `Ctrl` is `Cmd` on macOS.

| | |
|---|---|
| Add from the palette | `1` – `4` (what they add depends on the level you're on) |
| Rename the selection | `F2` (new boxes start in rename mode) |
| Select next / previous box | `Tab` / `Shift+Tab` |
| Move the selected box | Arrow keys; with `Shift`, five times further |
| Auto layout | `Ctrl+Shift+L`, or Arrange → Auto Layout: arranges the open diagram top to bottom along the relationships |
| Open a system, container or component | `Enter`, or double-click |
| Go up a level / to the landscape | `Ctrl+↑` / `Ctrl+Shift+↑` |
| Deselect, then go up | `Esc` |
| Delete | `Delete` or `Backspace` |
| Command palette: search every command, including your own | `Ctrl+Shift+P` |
| Undo / Redo | `Ctrl+Z` / `Ctrl+Shift+Z` (also `Ctrl+Y` on Windows and Linux) |
| New / Open / Save / Save as | `Ctrl+N` / `Ctrl+O` / `Ctrl+S` / `Ctrl+Shift+S` |
| Export Structurizr DSL | `Ctrl+E` |
| Copy this diagram as Mermaid | `Ctrl+Shift+C` |
| Zoom in / out / 100% / fit | `Ctrl+=` / `Ctrl+-` / `Ctrl+1` / `Ctrl+0` |

Errors and warnings (a file that won't save, a mistake in `init.lua`, a failing script) show as a red or yellow message at the bottom of the window. They're also kept in the **Errors** menu in the top bar, which shows a count of new errors.

Single keys (digits, arrows, `Enter`, `Tab`, `Delete`) only act on the diagram, so they never get in the way while you type in a field. Shortcuts are defined in one table in `src/shortcuts.rs`, which also builds the menus and the shortcuts overlay.

## Customizing with Lua

Like Neovim, C4 Studio runs an `init.lua` at startup. It lives at `~/.config/c4studio/init.lua` on macOS and Linux and at `%APPDATA%\c4studio\init.lua` on Windows. **Help → Edit Config** (`Ctrl+,`) opens it, creating a commented starter file if needed. Changes apply as soon as you save the file.

```lua
-- Rebind built-in commands
c4.keymap.set("canvas", "g g", "go_to_landscape")
c4.keymap.del("canvas", "tab")

-- Add your own command to the command palette (Ctrl+Shift+P),
-- optionally with a shortcut and a menu entry
c4.command("Mark as AWS Lambda", {
  description = "Sets the technology of the selected box",
  key = "secondary-shift-l",          -- secondary = Cmd on macOS, Ctrl elsewhere
  menu = "Tools",
  run = function(ctx)
    local el = ctx.selection()
    if el and el.type == "element" then el.technology = "AWS Lambda" end
  end,
})

-- Run code on events
c4.on("save", function(ctx, path) ctx.export("mermaid", "architecture.mmd") end)
```

`c4studio --check-config` checks the file without opening a window, and `c4studio --list-commands` prints the built-in command ids. Each command run is one undo step. A command that fails changes nothing, and its error shows in the window with the `init.lua` line it came from. The full API is in [docs/lua.md](docs/lua.md).

## Code layout

```
crates/c4-core/     The model as a library, shared by the app and the CLI
  model.rs          C4 model, level logic (which elements and lifted relationships each
                    diagram shows), auto-placement, geometry helpers
  ops.rs            Load/save, name and path lookup, nesting rules, validation
  icons.rs          Icon packs: built-in pack, discovery, vendor import, search
  dsl.rs            Structurizr DSL export
  mermaid.rs        Mermaid C4 export
  sample.rs         Bookshop model used as a test fixture
crates/c4-cli/      The `c4` command line tool
src/editor.rs       The window: canvas, palette, model tree, inspector, files, undo, live reload
src/palette.rs      Command palette: its items and fuzzy search
src/shortcuts.rs    Every command and its keys: bindings, menus, shortcuts overlay, plus
                    what init.lua adds or rebinds
src/scripting/      Lua (mlua, Lua 5.4): loads init.lua, the c4.* API, the ctx object
                    commands and hooks get (prelude.lua), the starter config
src/text_input.rs   Single-line text field (adapted from GPUI's input example)
src/theme.rs        Colours
.claude/skills/     The agent skill
scripts/            Packaging for macOS and Windows, Windows cross-compile from WSL
packaging/          macOS Info.plist and icon, Windows icon resource
.github/workflows/  CI: tests, macOS and Windows packages, releases
assets/icon/        App icon sources (SVG). `scripts/make-icons.py` renders them into
                    packaging/macos/AppIcon.icns and packaging/windows/c4studio.ico
build.rs            Embeds the icon in the Windows .exe
assets/fonts/       Inter (SIL Open Font License, see LICENSE-Inter.txt)
```

Diagram boxes are GPUI `div`s. Lines, arrowheads, the dot grid and database cylinders are painted on a GPUI `canvas`. Icons are SVGs drawn with GPUI's `img`. Positions are stored per diagram, so a box can sit in different places on different levels.

## License

C4 Studio is free software: you can redistribute it and/or modify it under the terms of the [GNU General Public License](LICENSE) as published by the Free Software Foundation, either version 3 of the License, or (at your option) any later version. It is distributed in the hope that it will be useful, but without any warranty; see the license for details.

The bundled Inter font is under the SIL Open Font License (`assets/fonts/LICENSE-Inter.txt`). Dependencies keep their own licenses (mostly MIT and Apache-2.0).

## Ideas for next steps

- Dynamic and deployment diagrams
- PNG/SVG export
- Import from Structurizr DSL
- Automatic layout
- Element tags and custom colours
- More Lua events (selection changed, element added) and a plugin folder
