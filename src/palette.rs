//! The command palette (Cmd/Ctrl+Shift+P): every command in one searchable
//! list. Built-in commands come from the menus table in `shortcuts.rs`;
//! `init.lua` adds its own with `c4.command`.
//!
//! This file holds what can be tested without a window: the items and the
//! fuzzy matching. The editor draws the palette.

use gpui::{Action, actions};

use crate::shortcuts::{self, Entry, Group};

/// Key context of the palette, for its up/down bindings.
pub const CONTEXT: &str = "Palette";

actions!(palette, [SelectNext, SelectPrev, SelectFirst, SelectLast]);

/// How many recently run commands are remembered for the empty search.
const RECENT: usize = 6;

pub struct Item {
    pub label: String,
    /// The menu it's in, e.g. "File", or "Commands" for palette-only ones.
    pub group: String,
    pub detail: Option<String>,
    /// The first shortcut, as people write it ("Ctrl+S").
    pub key: Option<String>,
    pub action: Box<dyn Action>,
}

/// A search result: an item, and which characters of its label matched.
pub struct Hit {
    pub item: usize,
    pub matched: Vec<usize>,
}

/// Every command, in menu order, except the palette itself.
pub fn items(groups: Vec<Group>) -> Vec<Item> {
    let mut out = vec![];
    for group in groups {
        for entry in group.entries {
            let Entry::Command(c) = entry else { continue };
            if c.action.as_any().is::<crate::editor::CommandPalette>() {
                continue;
            }
            out.push(Item {
                label: c.label,
                group: group.title.clone(),
                detail: c.detail,
                key: c.keys.first().map(|k| shortcuts::display(&k.binding)),
                action: c.action,
            });
        }
    }
    out
}

/// Remembers that `label` was just run.
pub fn remember(recent: &mut Vec<String>, label: &str) {
    recent.retain(|l| l != label);
    recent.insert(0, label.to_string());
    recent.truncate(RECENT);
}

/// The items matching `query`, best first. With an empty query: recently
/// run commands, then everything in menu order.
pub fn search(items: &[Item], query: &str, recent: &[String]) -> Vec<Hit> {
    let query = query.trim();
    let recency = |i: &Item| recent.iter().position(|l| *l == i.label).unwrap_or(usize::MAX);
    let mut hits: Vec<(i32, usize, Hit)> = items
        .iter()
        .enumerate()
        .filter_map(|(ix, item)| {
            if query.is_empty() {
                return Some((0, recency(item), Hit { item: ix, matched: vec![] }));
            }
            // Matching the label is best; "file save" may also match the menu.
            let on_label = fuzzy(query, &item.label).map(|(s, m)| (s + 20, m));
            let with_group = fuzzy(query, &format!("{} {}", item.group, item.label)).map(|(s, m)| {
                let skip = item.group.chars().count() + 1;
                (s, m.into_iter().filter(|&i| i >= skip).map(|i| i - skip).collect())
            });
            let (score, matched) = match (on_label, with_group) {
                (Some(a), Some(b)) => if a.0 >= b.0 { a } else { b },
                (a, b) => a.or(b)?,
            };
            Some((score, recency(item), Hit { item: ix, matched }))
        })
        .collect();
    // Stable sort: equal scores keep menu order.
    hits.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.cmp(&b.1)));
    hits.into_iter().map(|(_, _, h)| h).collect()
}

/// Fuzzy subsequence match, case-insensitive. Returns a score (higher is
/// better) and the matched character positions in `text`. Matches at the
/// start of words and runs of consecutive characters score highest, so
/// "zi" finds "Zoom In" before "Resize".
pub fn fuzzy(query: &str, text: &str) -> Option<(i32, Vec<usize>)> {
    let q: Vec<char> = query.chars().filter(|c| !c.is_whitespace()).flat_map(char::to_lowercase).collect();
    let raw: Vec<char> = text.chars().collect();
    let t: Vec<char> = raw.iter().map(|c| c.to_lowercase().next().unwrap_or(*c)).collect();
    if q.is_empty() {
        return Some((0, vec![]));
    }
    let (m, n) = (q.len(), t.len());
    if m > n {
        return None;
    }
    let word_start = |j: usize| {
        j == 0 || {
            let prev = raw[j - 1];
            !prev.is_alphanumeric() || (prev.is_lowercase() && raw[j].is_uppercase())
        }
    };
    const NONE: i32 = i32::MIN / 2;
    // best[i][j]: best score with q[i] matched at t[j]; from[i][j]: where q[i-1] was.
    let mut best = vec![vec![NONE; n]; m];
    let mut from = vec![vec![usize::MAX; n]; m];
    for i in 0..m {
        for j in i..n {
            if t[j] != q[i] {
                continue;
            }
            let here = if word_start(j) { 10 } else { 1 };
            if i == 0 {
                // Matching near the start is better.
                best[i][j] = here - (j as i32).min(10);
                continue;
            }
            for k in (i - 1)..j {
                if best[i - 1][k] == NONE {
                    continue;
                }
                let step = if k + 1 == j { 8 } else { -((j - k - 1) as i32).min(6) };
                let score = best[i - 1][k] + here + step;
                if score > best[i][j] {
                    best[i][j] = score;
                    from[i][j] = k;
                }
            }
        }
    }
    let (mut j, score) = best[m - 1].iter().enumerate().max_by_key(|(_, s)| **s).map(|(j, s)| (j, *s))?;
    if score == NONE {
        return None;
    }
    let mut matched = vec![j];
    for i in (1..m).rev() {
        j = from[i][j];
        matched.push(j);
    }
    matched.reverse();
    Some((score, matched))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::editor::{FitView, Save, ZoomIn};

    fn item(group: &str, label: &str) -> Item {
        Item { label: label.into(), group: group.into(), detail: None, key: None, action: Box::new(Save) }
    }

    fn labels(items: &[Item], query: &str, recent: &[String]) -> Vec<String> {
        search(items, query, recent).into_iter().map(|h| items[h.item].label.clone()).collect()
    }

    #[test]
    fn fuzzy_prefers_word_starts_and_runs() {
        assert_eq!(fuzzy("zi", "Zoom In").unwrap().1, vec![0, 5]);
        assert!(fuzzy("zi", "Zoom In").unwrap().0 > fuzzy("zi", "Resize Image").unwrap().0);
        assert!(fuzzy("save", "Save As…").unwrap().0 > fuzzy("save", "Select All Values").unwrap().0);
        assert_eq!(fuzzy("xyz", "Zoom In"), None);
        assert_eq!(fuzzy("SAVE", "save").unwrap().1, vec![0, 1, 2, 3]);
        assert_eq!(fuzzy("", "anything").unwrap().0, 0);
    }

    #[test]
    fn searches_labels_then_menus() {
        let items = vec![
            item("File", "Save"),
            item("File", "Save As…"),
            item("View", "Zoom In"),
            item("View", "Fit to Screen"),
            item("Commands", "Mark as Lambda"),
        ];
        assert_eq!(labels(&items, "save", &[])[..2], ["Save", "Save As…"]);
        assert_eq!(labels(&items, "zoom", &[]), ["Zoom In"]);
        // The menu name can be part of the query.
        assert_eq!(labels(&items, "view fit", &[])[0], "Fit to Screen");
        assert_eq!(labels(&items, "lambda", &[]), ["Mark as Lambda"]);
        assert!(labels(&items, "qqq", &[]).is_empty());
        // Highlights are positions in the label, even when the menu matched too.
        let hit = &search(&items, "view fit", &[])[0];
        assert_eq!(hit.matched, vec![0, 1, 2]);
    }

    #[test]
    fn recent_commands_come_first() {
        let items = vec![item("File", "Save"), item("View", "Zoom In"), item("View", "Fit to Screen")];
        let mut recent = vec![];
        remember(&mut recent, "Zoom In");
        remember(&mut recent, "Fit to Screen");
        remember(&mut recent, "Zoom In");
        assert_eq!(recent, ["Zoom In", "Fit to Screen"]);
        assert_eq!(labels(&items, "", &recent), ["Zoom In", "Fit to Screen", "Save"]);
    }

    #[test]
    fn lists_every_command_but_itself() {
        let all = items(shortcuts::default_groups(&["Person", "System", "External System", "External Person"]));
        assert!(all.iter().any(|i| i.label == "Add Person" && i.group == "Add"));
        assert!(!all.iter().any(|i| i.label.starts_with("Command Palette")));
        let zoom = all.iter().find(|i| i.label == "Zoom In").unwrap();
        assert!(zoom.action.as_any().is::<ZoomIn>());
        assert!(zoom.key.is_some());
        assert!(all.iter().find(|i| i.label == "Fit to Screen").unwrap().action.as_any().is::<FitView>());
    }
}
