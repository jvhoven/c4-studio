//! Export to the Structurizr DSL, so a model drawn here can be rendered,
//! versioned and published with the wider C4 tooling.

use crate::model::{Kind, Shape, Workspace};
use std::collections::{HashMap, HashSet};
use std::fmt::Write;

fn quote(s: &str) -> String {
    format!("\"{}\"", s.replace('\\', "\\\\").replace('"', "\\\"").replace('\n', " "))
}

pub(crate) fn identifiers(ws: &Workspace) -> HashMap<String, String> {
    let mut used = HashSet::new();
    let mut out = HashMap::new();
    for e in &ws.elements {
        let mut base: String = e
            .name
            .chars()
            .map(|c| if c.is_ascii_alphanumeric() { c.to_ascii_lowercase() } else { '_' })
            .collect::<String>()
            .split('_')
            .filter(|p| !p.is_empty())
            .collect::<Vec<_>>()
            .join("_");
        if base.is_empty() || base.chars().next().unwrap().is_ascii_digit() {
            base = format!("e_{base}");
        }
        let mut id = base.clone();
        let mut n = 2;
        while !used.insert(id.clone()) {
            id = format!("{base}_{n}");
            n += 1;
        }
        out.insert(e.id.clone(), id);
    }
    out
}

pub fn to_structurizr_dsl(ws: &Workspace) -> String {
    let ids = identifiers(ws);
    let mut s = String::new();
    let _ = writeln!(s, "workspace {} {} {{", quote(&ws.name), quote(&ws.description));
    let _ = writeln!(s, "    !identifiers hierarchical\n");
    let _ = writeln!(s, "    model {{");

    fn write_element(ws: &Workspace, ids: &HashMap<String, String>, id: &str, depth: usize, s: &mut String) {
        let e = ws.element(id).unwrap();
        let pad = "    ".repeat(depth);
        let keyword = match e.kind {
            Kind::Person => "person",
            Kind::SoftwareSystem => "softwareSystem",
            Kind::Container => "container",
            // Structurizr has no code level; these are never written.
            Kind::Component | Kind::Code => "component",
        };
        let _ = write!(s, "{pad}{} = {keyword} {} {}", ids[id], quote(&e.name), quote(&e.description));
        if e.kind.has_technology() {
            let _ = write!(s, " {}", quote(&e.technology));
        }
        let mut tags = vec![];
        if e.external {
            tags.push("External");
        }
        if e.shape == Shape::Database {
            tags.push("Database");
        }
        let children: Vec<String> =
            ws.children(Some(id)).filter(|c| c.kind != Kind::Code).map(|c| c.id.clone()).collect();
        if tags.is_empty() && children.is_empty() {
            let _ = writeln!(s);
            return;
        }
        let _ = writeln!(s, " {{");
        if !tags.is_empty() {
            let _ = writeln!(s, "{pad}    tags {}", quote(&tags.join(",")));
        }
        for c in children {
            write_element(ws, ids, &c, depth + 1, s);
        }
        let _ = writeln!(s, "{pad}}}");
    }

    // With hierarchical identifiers, nested elements are referenced as
    // parent.child.
    let path = |id: &str| -> String {
        ws.chain(id).iter().map(|c| ids[c].clone()).collect::<Vec<_>>().join(".")
    };

    for e in ws.children(None) {
        write_element(ws, &ids, &e.id, 2, &mut s);
    }
    let _ = writeln!(s);
    // Structurizr stops at components, so a relationship that touches a code
    // element is written against the component that holds it.
    let component_of = |id: &str| -> String {
        let mut cur = id.to_string();
        while let Some(e) = ws.element(&cur) {
            match (&e.kind, &e.parent) {
                (Kind::Code, Some(p)) => cur = p.clone(),
                _ => break,
            }
        }
        cur
    };
    let mut written = std::collections::HashSet::new();
    for r in &ws.relationships {
        let (source, target) = (component_of(&r.source), component_of(&r.target));
        if source == target || !written.insert((source.clone(), target.clone(), r.description.clone())) {
            continue;
        }
        let _ = write!(s, "        {} -> {} {}", path(&source), path(&target), quote(&r.description));
        if !r.technology.is_empty() {
            let _ = write!(s, " {}", quote(&r.technology));
        }
        let _ = writeln!(s);
    }
    let _ = writeln!(s, "    }}\n");

    let _ = writeln!(s, "    views {{");
    let _ = writeln!(s, "        systemLandscape \"Landscape\" {{\n            include *\n            autolayout lr\n        }}");
    for e in &ws.elements {
        let view = match e.kind {
            Kind::SoftwareSystem => {
                let _ = writeln!(s, "        systemContext {} {{\n            include *\n            autolayout lr\n        }}", path(&e.id));
                if ws.child_count(&e.id) > 0 { "container" } else { continue }
            }
            Kind::Container if ws.child_count(&e.id) > 0 => "component",
            _ => continue,
        };
        let _ = writeln!(s, "        {view} {} {{\n            include *\n            autolayout lr\n        }}", path(&e.id));
    }
    let _ = writeln!(
        s,
        r##"        styles {{
            element "Person" {{
                shape person
                background #0b3d6e
                color #ffffff
            }}
            element "Software System" {{
                background #1565c0
                color #ffffff
            }}
            element "Container" {{
                background #2f7fd1
                color #ffffff
            }}
            element "Component" {{
                background #7fb2ea
                color #0b2545
            }}
            element "Database" {{
                shape cylinder
            }}
            element "External" {{
                background #5b6573
                color #ffffff
            }}
        }}
    }}
}}"##
    );
    s
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sample::sample_workspace;

    #[test]
    fn exports_every_element_and_relationship() {
        let ws = sample_workspace();
        let dsl = to_structurizr_dsl(&ws);
        assert!(dsl.contains("bookshop = softwareSystem \"Bookshop\""));
        assert!(dsl.contains("store_api = container \"Store API\""));
        assert!(dsl.contains("bookshop.store_api.order_repository -> bookshop.database \"Reads and writes\" \"SQL/TCP\""));
        assert!(dsl.contains("container bookshop {"));
        assert!(dsl.contains("component bookshop.store_api {"));
        assert_eq!(dsl.matches(" -> ").count(), ws.relationships.len());
        assert_eq!(dsl.matches('{').count(), dsl.matches('}').count());
    }

    #[test]
    fn identifiers_are_unique_and_valid() {
        let mut ws = Workspace::new("t");
        ws.add_element(Kind::Person, "User", None);
        ws.add_element(Kind::Person, "User", None);
        ws.add_element(Kind::Person, "3rd \"party\"", None);
        let dsl = to_structurizr_dsl(&ws);
        assert!(dsl.contains("user = person"));
        assert!(dsl.contains("user_2 = person"));
        assert!(dsl.contains("e_3rd_party = person \"3rd \\\"party\\\"\""));
    }
}
