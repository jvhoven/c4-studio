//! Every command with a keyboard shortcut, in one table. The same table binds
//! the keys, builds the menu bar (native on macOS, drawn in the window
//! elsewhere) and fills the Keyboard Shortcuts overlay, so they can't drift
//! apart.

use std::rc::Rc;

use gpui::{Action, App, KeyBinding, KeyBindingContextPredicate, Menu, MenuItem};

use crate::editor::*;

pub const MAC: bool = cfg!(target_os = "macos");

/// Key context of the diagram canvas. Plain keys (digits, arrows, Enter,
/// Tab, Delete) only work there, so they never interfere with typing.
pub const CANVAS: &str = "Canvas";

pub struct Command {
    pub label: String,
    /// Keys in GPUI notation with `secondary` for Cmd (macOS) / Ctrl
    /// (elsewhere). The first one is the one shown.
    pub keys: Vec<&'static str>,
    pub context: Option<&'static str>,
    pub action: Box<dyn Action>,
    /// How many of `keys` the shortcuts overlay lists. The rest still work.
    pub shown: usize,
}

pub enum Entry {
    Command(Command),
    Separator,
}

pub struct Group {
    pub title: &'static str,
    pub entries: Vec<Entry>,
}

fn cmd(label: impl Into<String>, keys: &[&'static str], context: Option<&'static str>, action: impl Action) -> Entry {
    Entry::Command(Command {
        label: label.into(),
        keys: keys.to_vec(),
        context,
        action: Box::new(action),
        shown: 1,
    })
}

/// Like [`cmd`], but the overlay lists every key, not just the first.
fn cmd_all(label: impl Into<String>, keys: &[&'static str], context: Option<&'static str>, action: impl Action) -> Entry {
    let mut e = cmd(label, keys, context, action);
    if let Entry::Command(c) = &mut e {
        c.shown = keys.len();
    }
    e
}

/// The menus, in menu bar order. `add_labels` names the "Add" items for the
/// diagram currently shown (they differ per C4 level).
pub fn groups(add_labels: &[&str]) -> Vec<Group> {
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
            Entry::Command(Command { label: format!("Add {label}"), keys: vec![key], context: canvas, action, shown: 1 })
        })
        .collect();

    vec![
        Group { title: "File", entries: file },
        Group {
            title: "Edit",
            entries: vec![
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
        },
        Group { title: "Add", entries: add },
        Group {
            title: "Arrange",
            entries: vec![
                cmd("Move Left", &["left"], canvas, NudgeLeft),
                cmd("Move Right", &["right"], canvas, NudgeRight),
                cmd("Move Up", &["up"], canvas, NudgeUp),
                cmd("Move Down", &["down"], canvas, NudgeDown),
                Separator,
                cmd("Move Left Further", &["shift-left"], canvas, NudgeLeftFar),
                cmd("Move Right Further", &["shift-right"], canvas, NudgeRightFar),
                cmd("Move Up Further", &["shift-up"], canvas, NudgeUpFar),
                cmd("Move Down Further", &["shift-down"], canvas, NudgeDownFar),
            ],
        },
        Group {
            title: "View",
            entries: vec![
                cmd("Zoom In", &["secondary-=", "secondary-+"], None, ZoomIn),
                cmd("Zoom Out", &["secondary--"], None, ZoomOut),
                cmd("Actual Size", &["secondary-1"], None, ResetZoom),
                cmd("Fit to Screen", &["secondary-0"], None, FitView),
            ],
        },
        Group {
            title: "Navigate",
            entries: vec![
                cmd("Open Selected", &["enter"], canvas, OpenSelected),
                cmd("Go Up a Level", &["secondary-up"], canvas, GoUp),
                cmd("Go to Landscape", &["secondary-shift-up"], canvas, GoToLandscape),
            ],
        },
        Group {
            title: "Help",
            entries: vec![cmd_all("Keyboard Shortcuts", &["secondary-/", "f1"], None, ShowShortcuts)],
        },
    ]
}

/// Expands `secondary` to Cmd on macOS and Ctrl elsewhere.
pub fn key(binding: &str) -> String {
    binding.replace("secondary", if MAC { "cmd" } else { "ctrl" })
}

pub fn bind_keys(cx: &mut App) {
    let mut bindings = vec![KeyBinding::new("enter", Commit, Some("TextInput"))];
    for group in groups(&["", "", "", ""]) {
        for entry in group.entries {
            if let Entry::Command(c) = entry {
                for k in &c.keys {
                    let context = c.context.map(|c| Rc::new(KeyBindingContextPredicate::parse(c).unwrap()));
                    let binding = KeyBinding::load(&key(k), c.action.boxed_clone(), context, false, None, cx)
                        .unwrap_or_else(|e| panic!("bad key {k}: {e}"));
                    bindings.push(binding);
                }
            }
        }
    }
    cx.bind_keys(bindings);
}

/// Native macOS menu bar. Other platforms draw [`groups`] in the window.
pub fn set_menus(cx: &mut App, add_labels: &[&str]) {
    let mut menus = vec![Menu::new("C4 Studio").items([
        MenuItem::action("Keyboard Shortcuts", ShowShortcuts),
        MenuItem::separator(),
        MenuItem::action("Quit C4 Studio", Quit),
    ])];
    for group in groups(add_labels) {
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
pub fn display(binding: &str) -> String {
    let binding = key(binding);
    let mut parts: Vec<&str> = binding.split('-').collect();
    // "secondary--" (minus) splits into an empty last part.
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
        ("=", _) => "=".to_string(),
        (k, _) if k.len() > 1 && k.starts_with('f') => k.to_uppercase(),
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
pub fn display_for(action: &dyn Action) -> Option<String> {
    groups(&["", "", "", ""]).into_iter().flat_map(|g| g.entries).find_map(|e| match e {
        Entry::Command(c) if c.action.partial_eq(action) => c.keys.first().map(|k| display(k)),
        _ => None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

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
        }
    }

    #[test]
    fn no_key_is_bound_twice_in_the_same_context() {
        let mut seen = std::collections::HashSet::new();
        for g in groups(&["a", "b", "c", "d"]) {
            for e in g.entries {
                if let Entry::Command(c) = e {
                    for k in c.keys {
                        assert!(seen.insert((k, c.context)), "{k} bound twice");
                    }
                }
            }
        }
    }
}
