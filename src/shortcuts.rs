//! Every command with a keyboard shortcut, in one table. The same table binds
//! the keys, builds the menu bar (native on macOS, drawn in the window
//! elsewhere) and fills the Keyboard Shortcuts overlay, so they can't drift
//! apart. User customizations from `init.lua` ([`Custom`]) are merged in
//! before any of that happens.

use std::rc::Rc;

use gpui::{Action, App, Global, KeyBinding, KeyBindingContextPredicate, Keystroke, Menu, MenuItem, OperatingSystem};

use crate::{editor::*, scripting::RunScript};

pub const MAC: bool = cfg!(target_os = "macos");

/// Key context of the diagram canvas. Plain keys (digits, arrows, Enter,
/// Tab, Delete) only work there, so they never interfere with typing.
pub const CANVAS: &str = "Canvas";

/// A key (or key sequence, like "g g") and where it works.
#[derive(Clone, Debug, PartialEq)]
pub struct Key {
    /// GPUI notation, with `secondary` for Cmd (macOS) / Ctrl (elsewhere).
    pub binding: String,
    /// `None`: everywhere in the window. `Some(CANVAS)`: only on the diagram.
    pub context: Option<&'static str>,
}

pub struct Command {
    pub label: String,
    /// The first key is the one shown in menus.
    pub keys: Vec<Key>,
    pub action: Box<dyn Action>,
    /// How many of `keys` the shortcuts overlay lists. The rest still work.
    pub shown: usize,
    /// A line of explanation, shown in the command palette.
    pub detail: Option<String>,
}

pub enum Entry {
    Command(Command),
    Separator,
}

pub struct Group {
    pub title: String,
    pub entries: Vec<Entry>,
    /// False for commands that live only in the command palette.
    pub in_menu: bool,
}

/// Title of the group of `init.lua` commands that have no menu.
pub const PALETTE_ONLY: &str = "Commands";

// ----- user customizations ---------------------------------------------------

/// What a user binding runs.
#[derive(Clone, Debug, PartialEq)]
pub enum Target {
    /// A built-in command, by its id (see [`action_id`]), e.g. "go_up".
    Builtin(String),
    /// A Lua function registered by the config.
    Script(usize),
}

#[derive(Clone, Debug)]
pub struct Bind {
    pub key: Key,
    pub target: Target,
}

/// A command defined in Lua that appears in a menu.
#[derive(Clone, Debug)]
pub struct CustomCommand {
    pub label: String,
    /// The menu to add it to. `None`: only the command palette.
    pub menu: Option<String>,
    pub detail: Option<String>,
    pub script: usize,
}

/// Key bindings and commands from the user's `init.lua`.
#[derive(Clone, Debug, Default)]
pub struct Custom {
    pub binds: Vec<Bind>,
    pub unbinds: Vec<Key>,
    pub commands: Vec<CustomCommand>,
}

impl Global for Custom {}

/// The id scripts use for a built-in command: `c4::GoToLandscape` → `go_to_landscape`.
pub fn action_id(action: &dyn Action) -> String {
    let name = action.name();
    let name = name.rsplit("::").next().unwrap_or(name);
    let mut out = String::new();
    let mut prev_lower_or_digit = false;
    for c in name.chars() {
        if c.is_ascii_uppercase() {
            if !out.is_empty() {
                out.push('_');
            }
            out.push(c.to_ascii_lowercase());
            prev_lower_or_digit = false;
        } else if c.is_ascii_digit() {
            if prev_lower_or_digit && !out.ends_with(|ch: char| ch.is_ascii_digit()) {
                out.push('_');
            }
            out.push(c);
            prev_lower_or_digit = true;
        } else {
            out.push(c);
            prev_lower_or_digit = true;
        }
    }
    out
}

/// Every built-in command id with its label, for scripts and error messages.
pub fn builtin_ids() -> Vec<(String, String)> {
    default_groups(&["Item 1", "Item 2", "Item 3", "Item 4"])
        .into_iter()
        .flat_map(|g| g.entries)
        .filter_map(|e| match e {
            Entry::Command(c) => Some((action_id(c.action.as_ref()), c.label)),
            Entry::Separator => None,
        })
        .collect()
}

fn host_os() -> OperatingSystem {
    if MAC {
        OperatingSystem::Mac
    } else if cfg!(windows) {
        OperatingSystem::Windows
    } else {
        OperatingSystem::Linux
    }
}

/// Checks that a key binding parses, e.g. "ctrl-shift-k" or "g g".
pub fn validate_binding(binding: &str) -> Result<(), String> {
    let expanded = key(binding);
    if expanded.trim().is_empty() {
        return Err("empty key".into());
    }
    for part in binding.split_whitespace() {
        check_keystroke(part).map_err(|e| format!("\"{binding}\" isn't a valid key: {e}"))?;
    }
    for part in expanded.split_whitespace() {
        Keystroke::parse_with_os(part, host_os()).map_err(|e| format!("\"{binding}\" isn't a valid key: {e}"))?;
    }
    Ok(())
}

/// GPUI accepts any word as a key, so a typo would bind nothing without a
/// word of warning. This checks the names.
fn check_keystroke(stroke: &str) -> Result<(), String> {
    const MODIFIERS: &[&str] = &["ctrl", "alt", "option", "shift", "cmd", "super", "win", "fn", "secondary", "platform"];
    const NAMED: &[&str] = &[
        "enter", "escape", "tab", "backspace", "delete", "space", "up", "down", "left", "right", "home", "end",
        "pageup", "pagedown", "insert", "menu",
    ];
    // "ctrl--" is ctrl plus the minus key.
    let (mods, key) = match stroke.strip_suffix("--") {
        Some(m) => (m, "-"),
        None => match stroke.rsplit_once('-') {
            Some((m, k)) => (m, k),
            None => ("", stroke),
        },
    };
    if key.is_empty() {
        return Err("it ends in a modifier with no key after it".into());
    }
    for m in mods.split('-').filter(|m| !m.is_empty()) {
        if !MODIFIERS.contains(&m) {
            return Err(format!("unknown modifier \"{m}\" (use ctrl, alt, shift, cmd or secondary)"));
        }
    }
    let function_key = key.strip_prefix('f').and_then(|n| n.parse::<u8>().ok()).is_some_and(|n| (1..=24).contains(&n));
    if key.chars().count() == 1 || function_key || NAMED.contains(&key) {
        Ok(())
    } else {
        Err(format!("unknown key \"{key}\""))
    }
}

// ----- the table -------------------------------------------------------------

fn cmd(label: impl Into<String>, keys: &[&str], context: Option<&'static str>, action: impl Action) -> Entry {
    Entry::Command(Command {
        label: label.into(),
        keys: keys.iter().map(|k| Key { binding: k.to_string(), context }).collect(),
        action: Box::new(action),
        shown: 1,
        detail: None,
    })
}

/// Like [`cmd`], but the overlay lists every key, not just the first.
fn cmd_all(label: impl Into<String>, keys: &[&str], context: Option<&'static str>, action: impl Action) -> Entry {
    let mut e = cmd(label, keys, context, action);
    if let Entry::Command(c) = &mut e {
        c.shown = keys.len();
    }
    e
}

/// The built-in menus, in menu bar order. `add_labels` names the "Add"
/// items for the diagram currently shown (they differ per C4 level).
pub fn default_groups(add_labels: &[&str]) -> Vec<Group> {
    use Entry::Separator;
    let canvas = Some(CANVAS);
    let redo_keys: &[&str] = if MAC { &["secondary-shift-z"] } else { &["secondary-shift-z", "ctrl-y"] };
    let delete_keys: &[&str] = if MAC { &["backspace", "delete"] } else { &["delete", "backspace"] };
    let add_actions: [Box<dyn Action>; 4] = [Box::new(AddItem1), Box::new(AddItem2), Box::new(AddItem3), Box::new(AddItem4)];
    let add_keys = ["1", "2", "3", "4"];

    let mut file = vec![
        cmd("New Workspace", &["secondary-n"], None, NewWorkspace),
        cmd("Open…", &["secondary-o"], None, Open),
        Separator,
        cmd("Save", &["secondary-s"], None, Save),
        cmd("Save As…", &["secondary-shift-s"], None, SaveAs),
        Separator,
        cmd("Export Structurizr DSL…", &["secondary-e"], None, ExportDsl),
        cmd("Copy Diagram as Mermaid", &["secondary-shift-c"], None, CopyMermaid),
    ];
    if !MAC {
        // On macOS, Quit lives in the app menu.
        file.extend([Separator, cmd("Quit", &["secondary-q"], None, Quit)]);
    }

    let add = add_labels
        .iter()
        .zip(add_actions)
        .zip(add_keys)
        .map(|((label, action), key)| {
            Entry::Command(Command {
                label: format!("Add {label}"),
                keys: vec![Key { binding: key.into(), context: canvas }],
                action,
                shown: 1,
                detail: None,
            })
        })
        .collect();

    let g = |title: &str, entries: Vec<Entry>| Group { title: title.into(), entries, in_menu: true };
    vec![
        g("File", file),
        g(
            "Edit",
            vec![
                cmd("Undo", &["secondary-z"], None, Undo),
                cmd_all("Redo", redo_keys, None, Redo),
                Separator,
                cmd("Rename", &["f2"], None, Rename),
                cmd_all("Delete", delete_keys, canvas, DeleteSelection),
                Separator,
                cmd("Select Next", &["tab"], canvas, SelectNext),
                cmd("Select Previous", &["shift-tab"], canvas, SelectPrevious),
                cmd("Deselect", &["escape"], None, Cancel),
            ],
        ),
        g("Add", add),
        g(
            "Arrange",
            vec![
                cmd("Move Left", &["left"], canvas, NudgeLeft),
                cmd("Move Right", &["right"], canvas, NudgeRight),
                cmd("Move Up", &["up"], canvas, NudgeUp),
                cmd("Move Down", &["down"], canvas, NudgeDown),
                Separator,
                cmd("Move Left Further", &["shift-left"], canvas, NudgeLeftFar),
                cmd("Move Right Further", &["shift-right"], canvas, NudgeRightFar),
                cmd("Move Up Further", &["shift-up"], canvas, NudgeUpFar),
                cmd("Move Down Further", &["shift-down"], canvas, NudgeDownFar),
                Separator,
                cmd("Auto Layout", &["secondary-shift-l"], None, AutoLayout),
            ],
        ),
        g(
            "View",
            vec![
                cmd("Command Palette…", &["secondary-shift-p"], None, CommandPalette),
                Separator,
                cmd("Zoom In", &["secondary-=", "secondary-+"], None, ZoomIn),
                cmd("Zoom Out", &["secondary--"], None, ZoomOut),
                cmd("Actual Size", &["secondary-1"], None, ResetZoom),
                cmd("Fit to Screen", &["secondary-0"], None, FitView),
                Separator,
                cmd("Toggle Straight Arrows", &[], None, ToggleArrowStyle),
            ],
        ),
        g(
            "Navigate",
            vec![
                cmd("Open Selected", &["enter"], canvas, OpenSelected),
                cmd("Go Up a Level", &["secondary-up"], canvas, GoUp),
                cmd("Go to Landscape", &["secondary-shift-up"], canvas, GoToLandscape),
            ],
        ),
        g(
            "Help",
            vec![
                cmd_all("Keyboard Shortcuts", &["secondary-/", "f1"], None, ShowShortcuts),
                cmd("Show Errors", &[], None, ShowErrors),
                Separator,
                cmd("Edit Config (init.lua)", &["secondary-,"], None, OpenConfig),
                cmd("Reload Config", &[], None, ReloadConfig),
            ],
        ),
    ]
}

/// The menus with the user's customizations applied.
pub fn groups_with(add_labels: &[&str], custom: &Custom) -> Vec<Group> {
    let mut groups = default_groups(add_labels);

    // A key the user bound or removed stops doing what it did by default.
    let taken = |k: &Key| {
        custom.unbinds.iter().any(|u| same_key(u, k)) || custom.binds.iter().any(|b| same_key(&b.key, k))
    };
    for group in &mut groups {
        for entry in &mut group.entries {
            if let Entry::Command(c) = entry {
                let before = c.keys.len();
                c.keys.retain(|k| !taken(k));
                c.shown = c.shown.min(c.keys.len()).max(usize::from(before > 0 && !c.keys.is_empty()));
                // User keys for this built-in go first, so menus show them.
                let id = action_id(c.action.as_ref());
                let mine: Vec<Key> = custom
                    .binds
                    .iter()
                    .filter(|b| b.target == Target::Builtin(id.clone()))
                    .map(|b| b.key.clone())
                    .collect();
                if !mine.is_empty() {
                    c.shown = (c.shown + mine.len()).clamp(1, 2);
                    c.keys.splice(0..0, mine);
                }
            }
        }
    }

    for command in &custom.commands {
        let keys: Vec<Key> = custom
            .binds
            .iter()
            .filter(|b| b.target == Target::Script(command.script))
            .map(|b| b.key.clone())
            .collect();
        let entry = Entry::Command(Command {
            label: command.label.clone(),
            shown: keys.len().clamp(1, 2),
            keys,
            action: Box::new(RunScript { id: command.script }),
            detail: command.detail.clone(),
        });
        let (title, in_menu) = match &command.menu {
            Some(menu) => (menu.as_str(), true),
            None => (PALETTE_ONLY, false),
        };
        match groups.iter_mut().find(|g| g.in_menu == in_menu && g.title.eq_ignore_ascii_case(title)) {
            Some(group) => {
                // Keep user commands together, below a separator.
                let has_custom = group
                    .entries
                    .iter()
                    .any(|e| matches!(e, Entry::Command(c) if c.action.as_any().is::<RunScript>()));
                if !has_custom && !group.entries.is_empty() {
                    group.entries.push(Entry::Separator);
                }
                group.entries.push(entry);
            }
            None => {
                let help = groups.iter().position(|g| g.title == "Help").unwrap_or(groups.len());
                groups.insert(help, Group { title: title.to_string(), entries: vec![entry], in_menu });
            }
        }
    }
    groups
}

fn same_key(a: &Key, b: &Key) -> bool {
    a.context == b.context && key(&a.binding) == key(&b.binding)
}

/// The menus as they are now, with `init.lua` applied.
pub fn groups(add_labels: &[&str], cx: &App) -> Vec<Group> {
    match cx.try_global::<Custom>() {
        Some(custom) => groups_with(add_labels, custom),
        None => default_groups(add_labels),
    }
}

/// Expands `secondary` to Cmd on macOS and Ctrl elsewhere.
pub fn key(binding: &str) -> String {
    binding.replace("secondary", if MAC { "cmd" } else { "ctrl" })
}

/// Replaces every key binding with the defaults plus the user's.
pub fn bind_keys(cx: &mut App) {
    let custom = cx.try_global::<Custom>().cloned().unwrap_or_default();
    let mut bindings = vec![KeyBinding::new("enter", Commit, Some("TextInput"))];
    let mut add = |k: &Key, action: Box<dyn Action>, cx: &App| {
        let context = k.context.map(|c| Rc::new(KeyBindingContextPredicate::parse(c).unwrap()));
        match KeyBinding::load(&key(&k.binding), action, context, false, None, cx) {
            Ok(binding) => bindings.push(binding),
            Err(err) => log::warn!("skipping key {}: {err}", k.binding),
        }
    };
    for group in groups_with(&["", "", "", ""], &custom) {
        for entry in group.entries {
            if let Entry::Command(c) = entry {
                for k in &c.keys {
                    add(k, c.action.boxed_clone(), cx);
                }
            }
        }
    }
    // Lua functions bound to keys without a menu entry.
    for b in &custom.binds {
        if let Target::Script(id) = b.target
            && !custom.commands.iter().any(|c| c.script == id)
        {
            add(&b.key, Box::new(RunScript { id }), cx);
        }
    }
    // Moving through the command palette's list while typing in its field.
    let palette = Some(crate::palette::CONTEXT);
    bindings.push(KeyBinding::new("up", crate::palette::SelectPrev, palette));
    bindings.push(KeyBinding::new("down", crate::palette::SelectNext, palette));
    bindings.push(KeyBinding::new("pageup", crate::palette::SelectFirst, palette));
    bindings.push(KeyBinding::new("pagedown", crate::palette::SelectLast, palette));
    cx.clear_key_bindings();
    crate::text_input::bind_keys(cx);
    cx.bind_keys(bindings);
}

/// Native macOS menu bar. Other platforms draw [`groups`] in the window.
pub fn set_menus(cx: &mut App, add_labels: &[&str]) {
    let mut menus = vec![Menu::new("C4 Studio").items([
        MenuItem::action("Keyboard Shortcuts", ShowShortcuts),
        MenuItem::action("Edit Config (init.lua)", OpenConfig),
        MenuItem::separator(),
        MenuItem::action("Quit C4 Studio", Quit),
    ])];
    for group in groups(add_labels, cx).into_iter().filter(|g| g.in_menu) {
        menus.push(Menu::new(group.title).items(group.entries.into_iter().map(|e| match e {
            Entry::Separator => MenuItem::separator(),
            Entry::Command(c) => MenuItem::Action {
                name: c.label.into(),
                action: c.action,
                os_action: None,
                checked: false,
                disabled: false,
            },
        })));
    }
    cx.set_menus(menus);
}

/// How a key is written for people: "⌘⇧S" on macOS, "Ctrl+Shift+S" elsewhere.
/// Sequences like "g g" are shown as "G G".
pub fn display(binding: &str) -> String {
    key(binding).split_whitespace().map(display_one).collect::<Vec<_>>().join(" ")
}

fn display_one(binding: &str) -> String {
    let mut parts: Vec<&str> = binding.split('-').collect();
    // "ctrl--" (minus) splits into an empty last part.
    let last = if binding.ends_with("--") {
        parts.truncate(parts.len() - 2);
        "-"
    } else {
        parts.pop().unwrap_or("")
    };
    let key_name = match (last, MAC) {
        ("up", _) => "↑".to_string(),
        ("down", _) => "↓".to_string(),
        ("left", _) => "←".to_string(),
        ("right", _) => "→".to_string(),
        ("enter", true) => "↩".to_string(),
        ("enter", false) => "Enter".to_string(),
        ("tab", true) => "⇥".to_string(),
        ("tab", false) => "Tab".to_string(),
        ("escape", true) => "⎋".to_string(),
        ("escape", false) => "Esc".to_string(),
        ("backspace", true) => "⌫".to_string(),
        ("backspace", false) => "Backspace".to_string(),
        ("delete", true) => "⌦".to_string(),
        ("delete", false) => "Del".to_string(),
        ("space", _) => "Space".to_string(),
        (k, _) => k.to_uppercase(),
    };
    if MAC {
        let mut s = String::new();
        for m in &parts {
            s.push_str(match *m {
                "ctrl" => "⌃",
                "alt" => "⌥",
                "shift" => "⇧",
                "cmd" => "⌘",
                _ => "",
            });
        }
        s + &key_name
    } else {
        let mut words: Vec<String> = parts
            .iter()
            .map(|m| match *m {
                "ctrl" => "Ctrl".to_string(),
                "alt" => "Alt".to_string(),
                "shift" => "Shift".to_string(),
                "cmd" => "Win".to_string(),
                other => other.to_string(),
            })
            .collect();
        words.push(key_name);
        words.join("+")
    }
}

/// The shortcut shown for an action, if it has one.
pub fn display_for(action: &dyn Action, cx: &App) -> Option<String> {
    groups(&["", "", "", ""], cx).into_iter().flat_map(|g| g.entries).find_map(|e| match e {
        Entry::Command(c) if c.action.partial_eq(action) => c.keys.first().map(|k| display(&k.binding)),
        _ => None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn find<'a>(groups: &'a [Group], label: &str) -> &'a Command {
        groups
            .iter()
            .flat_map(|g| &g.entries)
            .find_map(|e| match e {
                Entry::Command(c) if c.label == label => Some(c),
                _ => None,
            })
            .unwrap_or_else(|| panic!("no command {label}"))
    }

    #[test]
    fn formats_keys() {
        if MAC {
            assert_eq!(display("secondary-shift-s"), "⌘⇧S");
            assert_eq!(display("secondary--"), "⌘-");
        } else {
            assert_eq!(display("secondary-shift-s"), "Ctrl+Shift+S");
            assert_eq!(display("secondary--"), "Ctrl+-");
            assert_eq!(display("secondary-="), "Ctrl+=");
            assert_eq!(display("f2"), "F2");
            assert_eq!(display("shift-tab"), "Shift+Tab");
            assert_eq!(display("secondary-up"), "Ctrl+↑");
            assert_eq!(display("g g"), "G G");
        }
    }

    #[test]
    fn no_key_is_bound_twice_in_the_same_context() {
        let mut seen = std::collections::HashSet::new();
        for g in default_groups(&["a", "b", "c", "d"]) {
            for e in g.entries {
                if let Entry::Command(c) = e {
                    for k in c.keys {
                        assert!(seen.insert((k.binding.clone(), k.context)), "{} bound twice", k.binding);
                    }
                }
            }
        }
    }

    #[test]
    fn ids() {
        assert_eq!(action_id(&GoToLandscape), "go_to_landscape");
        assert_eq!(action_id(&AddItem1), "add_item_1");
        assert_eq!(action_id(&ExportDsl), "export_dsl");
        let ids = builtin_ids();
        assert!(ids.iter().any(|(id, _)| id == "save_as"));
        let unique: std::collections::HashSet<_> = ids.iter().map(|(id, _)| id).collect();
        assert_eq!(unique.len(), ids.len());
    }

    #[test]
    fn applies_custom_bindings_and_commands() {
        let custom = Custom {
            binds: vec![
                // Rebind the landscape to "g g" and steal Ctrl+E for a script.
                Bind { key: Key { binding: "g g".into(), context: Some(CANVAS) }, target: Target::Builtin("go_to_landscape".into()) },
                Bind { key: Key { binding: "secondary-e".into(), context: None }, target: Target::Script(0) },
            ],
            unbinds: vec![Key { binding: "tab".into(), context: Some(CANVAS) }],
            commands: vec![
                CustomCommand { label: "Export Everything".into(), menu: Some("File".into()), detail: None, script: 0 },
                CustomCommand { label: "Tidy".into(), menu: Some("Tools".into()), detail: None, script: 1 },
                CustomCommand { label: "Hidden".into(), menu: None, detail: Some("Palette only".into()), script: 2 },
            ],
        };
        let groups = groups_with(&["a", "b", "c", "d"], &custom);
        assert_eq!(find(&groups, "Go to Landscape").keys[0].binding, "g g");
        assert!(find(&groups, "Export Structurizr DSL…").keys.is_empty());
        assert!(find(&groups, "Select Next").keys.is_empty());
        assert_eq!(find(&groups, "Export Everything").keys[0].binding, "secondary-e");
        let titles: Vec<&str> = groups.iter().map(|g| g.title.as_str()).collect();
        assert_eq!(titles[titles.len() - 3..], ["Tools", PALETTE_ONLY, "Help"]);
        let hidden = groups.iter().find(|g| g.title == PALETTE_ONLY).unwrap();
        assert!(!hidden.in_menu);
        assert_eq!(find(&groups, "Hidden").detail.as_deref(), Some("Palette only"));
    }

    #[test]
    fn validates_keys() {
        assert!(validate_binding("ctrl-shift-k").is_ok());
        assert!(validate_binding("g g").is_ok());
        assert!(validate_binding("").is_err());
        assert!(validate_binding("secondary--").is_ok());
        assert!(validate_binding("f12").is_ok());
        assert!(validate_binding("ctrl-").is_err());
        assert!(validate_binding("ctl-k").is_err());
        assert!(validate_binding("ctrl-enterr").is_err());
    }
}
