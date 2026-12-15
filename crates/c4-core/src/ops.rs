//! Operations shared by the CLI and the app: loading and saving files,
//! finding elements by name, checked edits, and validation.

use crate::model::{Kind, Workspace};
use anyhow::{Context, Result, anyhow, bail};
use serde::Serialize;
use std::{
    collections::HashSet,
    path::{Path, PathBuf},
};

pub fn load(path: &Path) -> Result<Workspace> {
    let text = std::fs::read_to_string(path).with_context(|| format!("couldn't read {}", path.display()))?;
    serde_json::from_str(&text).with_context(|| format!("{} isn't a valid C4 Studio file", path.display()))
}

/// Writes the workspace to a temporary file and renames it into place, so
/// a reader (such as C4 Studio watching the file) never sees half a file.
pub fn save(path: &Path, ws: &Workspace) -> Result<()> {
    let json = serde_json::to_string_pretty(ws)?;
    let dir = path.parent().filter(|p| !p.as_os_str().is_empty()).unwrap_or(Path::new("."));
    let name = path.file_name().ok_or_else(|| anyhow!("{} isn't a file path", path.display()))?;
    let tmp: PathBuf = dir.join(format!(".{}.tmp-{}", name.to_string_lossy(), std::process::id()));
    std::fs::write(&tmp, json).with_context(|| format!("couldn't write {}", tmp.display()))?;
    std::fs::rename(&tmp, path).with_context(|| format!("couldn't replace {}", path.display()))?;
    Ok(())
}

/// Finds an element by id, by path of names ("Bookshop/Store API"), or by
/// name (case-insensitive) when that name is unique.
pub fn resolve(ws: &Workspace, reference: &str) -> Result<String> {
    if ws.element(reference).is_some() {
        return Ok(reference.to_string());
    }
    let r = reference.trim();
    if r.contains('/') {
        let mut parent: Option<String> = None;
        for part in r.split('/').map(str::trim).filter(|p| !p.is_empty()) {
            let found: Vec<String> = ws
                .children(parent.as_deref())
                .filter(|e| e.name.eq_ignore_ascii_case(part))
                .map(|e| e.id.clone())
                .collect();
            match found.as_slice() {
                [one] => parent = Some(one.clone()),
                [] => bail!("no element named \"{part}\" at that place in \"{r}\""),
                _ => bail!("more than one element is named \"{part}\" there; use its id"),
            }
        }
        return parent.ok_or_else(|| anyhow!("empty element path"));
    }
    let found: Vec<&crate::model::Element> =
        ws.elements.iter().filter(|e| e.name.eq_ignore_ascii_case(r)).collect();
    match found.as_slice() {
        [one] => Ok(one.id.clone()),
        [] => {
            let near: Vec<String> = ws
                .elements
                .iter()
                .filter(|e| {
                    let (name, want) = (e.name.to_lowercase(), r.to_lowercase());
                    name.contains(&want) || crate::icons::edit_distance(&name, &want) <= (want.len() / 4).max(2)
                })
                .take(5)
                .map(|e| format!("\"{}\" ({})", path_of(ws, &e.id), e.id))
                .collect();
            if near.is_empty() {
                bail!("no element called \"{r}\"")
            } else {
                bail!("no element called \"{r}\". Did you mean: {}", near.join(", "))
            }
        }
        many => bail!(
            "\"{r}\" is ambiguous: {}. Use a path or an id.",
            many.iter()
                .map(|e| format!("\"{}\" ({})", path_of(ws, &e.id), e.id))
                .collect::<Vec<_>>()
                .join(", ")
        ),
    }
}

/// Finds a relationship by id, or by "Source -> Target" (element
/// references as in [`resolve`]) when exactly one relationship matches.
pub fn resolve_relationship(ws: &Workspace, reference: &str) -> Result<String> {
    if ws.relationship(reference).is_some() {
        return Ok(reference.to_string());
    }
    let Some((a, b)) = reference.split_once("->") else {
        bail!("no relationship with id \"{reference}\". Use its id or \"Source -> Target\".");
    };
    let (a, b) = (resolve(ws, a.trim())?, resolve(ws, b.trim())?);
    let found: Vec<&str> = ws
        .relationships
        .iter()
        .filter(|r| r.source == a && r.target == b)
        .map(|r| r.id.as_str())
        .collect();
    match found.as_slice() {
        [one] => Ok(one.to_string()),
        [] => bail!("no relationship from {} to {}", ws.name_of(&a), ws.name_of(&b)),
        many => bail!("{} relationships match; use one of these ids: {}", many.len(), many.join(", ")),
    }
}

/// "Bookshop/Store API/Order Repository".
pub fn path_of(ws: &Workspace, id: &str) -> String {
    ws.chain(id).iter().map(|c| ws.name_of(c)).collect::<Vec<_>>().join("/")
}

/// Adds an element after checking C4's nesting rules: containers live in
/// software systems, components in containers, code elements in components,
/// people and systems at the top level.
pub fn add_element(ws: &mut Workspace, kind: Kind, name: &str, parent: Option<&str>) -> Result<String> {
    let parent_kind = parent.map(|p| ws.element(p).map(|e| e.kind).ok_or_else(|| anyhow!("no element {p}"))).transpose()?;
    match (kind.parent_kind(), parent_kind) {
        (None, None) => {}
        (Some(need), Some(got)) if need == got => {}
        (Some(need), _) => bail!("a {} must be inside a {}", kind.label().to_lowercase(), need.label().to_lowercase()),
        (None, Some(_)) => bail!("a {} can't be inside another element", kind.label().to_lowercase()),
    }
    if name.trim().is_empty() {
        bail!("give the element a name");
    }
    Ok(ws.add_element(kind, name.trim(), parent))
}

pub fn parse_kind(s: &str) -> Result<Kind> {
    Ok(match s.to_ascii_lowercase().replace(['_', ' '], "-").as_str() {
        "person" | "user" | "actor" => Kind::Person,
        "system" | "software-system" | "softwaresystem" => Kind::SoftwareSystem,
        "container" => Kind::Container,
        "component" => Kind::Component,
        "code" | "class" | "interface" | "function" | "module" => Kind::Code,
        other => bail!("unknown kind \"{other}\": use person, system, container, component or code"),
    })
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Level {
    Error,
    Warning,
}

#[derive(Clone, Debug, Serialize)]
pub struct Issue {
    pub level: Level,
    pub message: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
}

/// Structural errors (broken references, wrong nesting) and modelling
/// warnings (missing descriptions, unconnected elements, unknown icons).
pub fn validate(ws: &Workspace, known_icon: impl Fn(&str) -> bool) -> Vec<Issue> {
    let mut out = vec![];
    let mut err = |id: Option<&str>, m: String| out.push(Issue { level: Level::Error, message: m, id: id.map(Into::into) });
    let mut seen = HashSet::new();
    for e in &ws.elements {
        if !seen.insert(e.id.clone()) {
            err(Some(&e.id), format!("id {} is used more than once", e.id));
        }
        let parent_kind = e.parent.as_deref().map(|p| ws.element(p).map(|p| p.kind));
        match (e.kind.parent_kind(), parent_kind) {
            (_, Some(None)) => err(Some(&e.id), format!("{} is inside a missing element", e.name)),
            (Some(need), Some(Some(got))) if need != got => err(
                Some(&e.id),
                format!("{} is a {} but sits inside a {}", e.name, e.kind.label().to_lowercase(), got.label().to_lowercase()),
            ),
            (Some(need), None) => err(
                Some(&e.id),
                format!("{} is a {} but isn't inside a {}", e.name, e.kind.label().to_lowercase(), need.label().to_lowercase()),
            ),
            (None, Some(Some(_))) => err(Some(&e.id), format!("{} can't be nested inside another element", e.name)),
            _ => {}
        }
        if ws.chain(&e.id).len() > 4 {
            err(Some(&e.id), format!("{} is nested too deeply (or in a loop)", e.name));
        }
    }
    for r in &ws.relationships {
        if ws.element(&r.source).is_none() || ws.element(&r.target).is_none() {
            err(Some(&r.id), format!("relationship {} points at a missing element", r.id));
        } else if r.source == r.target || ws.is_ancestor(&r.source, &r.target) || ws.is_ancestor(&r.target, &r.source) {
            err(Some(&r.id), format!("relationship {} connects an element to itself or its own parent", r.id));
        }
    }

    let mut warn = |id: &str, m: String| out.push(Issue { level: Level::Warning, message: m, id: Some(id.into()) });
    for e in &ws.elements {
        if e.description.trim().is_empty() {
            warn(&e.id, format!("{} has no description", path_of(ws, &e.id)));
        }
        if e.kind.has_technology() && e.technology.trim().is_empty() {
            warn(&e.id, format!("{} has no technology", path_of(ws, &e.id)));
        }
        let connected = ws.relationships.iter().any(|r| {
            [&r.source, &r.target].iter().any(|x| **x == e.id || ws.is_ancestor(&e.id, x))
        });
        if !connected {
            warn(&e.id, format!("{} isn't connected to anything", path_of(ws, &e.id)));
        }
        if let Some(icon) = &e.icon
            && !known_icon(icon)
        {
            warn(&e.id, format!("{} uses icon \"{icon}\", which isn't in any installed icon pack", path_of(ws, &e.id)));
        }
    }
    for r in &ws.relationships {
        if r.description.trim().is_empty() {
            warn(&r.id, format!("relationship {} -> {} has no description", ws.name_of(&r.source), ws.name_of(&r.target)));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sample::sample_workspace;

    #[test]
    fn resolves_by_id_name_and_path() {
        let ws = sample_workspace();
        let api = resolve(&ws, "store api").unwrap();
        assert_eq!(ws.name_of(&api), "Store API");
        assert_eq!(resolve(&ws, &api).unwrap(), api);
        assert_eq!(resolve(&ws, "Bookshop/Store API").unwrap(), api);
        assert!(resolve(&ws, "Nope").is_err());
        let rel = resolve_relationship(&ws, "Customer -> Web App").unwrap();
        assert_eq!(ws.relationship(&rel).unwrap().description, "Browses and buys books");
    }

    #[test]
    fn ambiguous_names_need_a_path() {
        let mut ws = Workspace::new("t");
        let a = ws.add_element(Kind::SoftwareSystem, "A", None);
        let b = ws.add_element(Kind::SoftwareSystem, "B", None);
        ws.add_element(Kind::Container, "API", Some(&a));
        ws.add_element(Kind::Container, "API", Some(&b));
        let e = resolve(&ws, "API").unwrap_err().to_string();
        assert!(e.contains("ambiguous"), "{e}");
        assert!(resolve(&ws, "B/API").is_ok());
    }

    #[test]
    fn enforces_nesting() {
        let mut ws = sample_workspace();
        let shop = resolve(&ws, "Bookshop").unwrap();
        let api = resolve(&ws, "Store API").unwrap();
        assert!(add_element(&mut ws, Kind::Container, "Worker", Some(&shop)).is_ok());
        assert!(add_element(&mut ws, Kind::Component, "X", Some(&shop)).is_err());
        assert!(add_element(&mut ws, Kind::Container, "X", None).is_err());
        assert!(add_element(&mut ws, Kind::Component, "X", Some(&api)).is_ok());
        assert!(add_element(&mut ws, Kind::Person, "X", Some(&api)).is_err());
    }

    #[test]
    fn sample_has_no_errors() {
        let ws = sample_workspace();
        let issues = validate(&ws, |_| true);
        assert!(issues.iter().all(|i| i.level == Level::Warning), "{issues:?}");
    }

    #[test]
    fn save_is_atomic_and_round_trips() {
        let dir = std::env::temp_dir().join(format!("c4-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("m.c4.json");
        let ws = sample_workspace();
        save(&path, &ws).unwrap();
        assert_eq!(load(&path).unwrap(), ws);
        let leftovers = std::fs::read_dir(&dir).unwrap().count();
        assert_eq!(leftovers, 1);
        std::fs::remove_dir_all(dir).ok();
    }
}

#[cfg(test)]
mod code_level {
    use super::*;

    fn model() -> (Workspace, String, String, String, String) {
        let mut ws = Workspace::new("T");
        let shop = add_element(&mut ws, Kind::SoftwareSystem, "Shop", None).unwrap();
        let api = add_element(&mut ws, Kind::Container, "API", Some(&shop)).unwrap();
        let orders = add_element(&mut ws, Kind::Component, "Orders", Some(&api)).unwrap();
        let billing = add_element(&mut ws, Kind::Component, "Billing", Some(&api)).unwrap();
        (ws, shop, api, orders, billing)
    }

    #[test]
    fn code_lives_in_components_only() {
        let (mut ws, shop, api, orders, _) = model();
        assert!(add_element(&mut ws, Kind::Code, "OrderService", Some(&orders)).is_ok());
        assert!(add_element(&mut ws, Kind::Code, "X", Some(&api)).is_err());
        assert!(add_element(&mut ws, Kind::Code, "X", Some(&shop)).is_err());
        assert!(add_element(&mut ws, Kind::Code, "X", None).is_err());
        let code = ws.children(Some(&orders)).next().unwrap().id.clone();
        assert!(add_element(&mut ws, Kind::Code, "Nested", Some(&code)).is_err());
        assert!(validate(&ws, |_| true).iter().all(|i| i.level != Level::Error));
        assert_eq!(parse_kind("class").unwrap(), Kind::Code);
    }

    #[test]
    fn level_four_diagram_shows_the_code_and_lifts_outside_relationships() {
        let (mut ws, _, _, orders, billing) = model();
        let service = add_element(&mut ws, Kind::Code, "OrderService", Some(&orders)).unwrap();
        let repo = add_element(&mut ws, Kind::Code, "OrderRepository", Some(&orders)).unwrap();
        let charge = add_element(&mut ws, Kind::Code, "Charger", Some(&billing)).unwrap();
        ws.add_relationship(&service, &repo, "reads through");
        ws.add_relationship(&service, &charge, "charges with");
        let d = ws.diagram(Some(&orders));
        assert_eq!(d.inner.len(), 2);
        // Charger is seen from here as its component, Billing.
        assert!(d.nodes.contains(&billing) && !d.nodes.contains(&charge));
        assert_eq!(d.edges.len(), 2);
    }

    #[test]
    fn exports_handle_the_code_level() {
        let (mut ws, _, _, orders, billing) = model();
        let service = add_element(&mut ws, Kind::Code, "OrderService", Some(&orders)).unwrap();
        let charge = add_element(&mut ws, Kind::Code, "Charger", Some(&billing)).unwrap();
        ws.elements.iter_mut().find(|e| e.id == service).unwrap().technology = "Class".into();
        ws.add_relationship(&service, &charge, "charges with");

        let mermaid = crate::mermaid::to_mermaid(&ws, Some(&orders));
        assert!(mermaid.contains("classDiagram"), "{mermaid}");
        assert!(mermaid.contains("OrderService") && mermaid.contains("<<Class>>"), "{mermaid}");
        assert!(mermaid.contains("-->") && mermaid.contains("charges with"), "{mermaid}");

        let dsl = crate::dsl::to_structurizr_dsl(&ws);
        assert!(!dsl.contains("OrderService") && !dsl.contains("Charger"), "{dsl}");
        // The relationship is written between the two components instead.
        assert!(dsl.contains("charges with"), "{dsl}");
    }
}
