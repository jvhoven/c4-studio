//! Export one diagram as Mermaid C4 (C4Context / C4Container / C4Component),
//! which renders in GitHub, GitLab and most Markdown viewers.

use crate::{
    dsl::identifiers,
    model::{Kind, Shape, Workspace},
};
use std::fmt::Write;

fn q(s: &str) -> String {
    format!("\"{}\"", s.replace('"', "'").replace('\n', " "))
}

/// Level 4 has no C4 syntax in Mermaid, so a component's code is drawn as a
/// UML class diagram, which is what the C4 model suggests for this level.
fn class_diagram(
    ws: &Workspace,
    focus: &crate::model::Element,
    d: &crate::model::Diagram,
    ids: &std::collections::HashMap<String, String>,
) -> String {
    let label = |t: &str| t.replace('"', "'").replace('\n', " ");
    let class = |id: &str, pad: &str, s: &mut String| {
        let e = ws.element(id).unwrap();
        let note = if e.kind == Kind::Code && !e.technology.is_empty() { e.technology.clone() } else { e.kind.label().to_string() };
        let _ = writeln!(s, "{pad}class {}[\"{}\"] {{\n{pad}    <<{}>>\n{pad}}}", ids[id], label(&e.name), label(&note).replace(['<', '>'], ""));
    };
    let mut s = String::new();
    let _ = writeln!(s, "---\ntitle: \"{}\"\n---", label(&format!("Code: {}", focus.name)));
    let _ = writeln!(s, "classDiagram");
    for id in d.nodes.iter().filter(|id| !d.inner.contains(*id)) {
        class(id, "    ", &mut s);
    }
    let _ = writeln!(s, "    namespace {} {{", ids[&focus.id]);
    for id in d.nodes.iter().filter(|id| d.inner.contains(*id)) {
        class(id, "        ", &mut s);
    }
    let _ = writeln!(s, "    }}");
    for e in &d.edges {
        let mut text = e.description.clone();
        if !e.technology.is_empty() {
            text = format!("{text} [{}]", e.technology);
        }
        let text = label(text.trim()).replace(':', " ");
        if text.is_empty() {
            let _ = writeln!(s, "    {} --> {}", ids[&e.source], ids[&e.target]);
        } else {
            let _ = writeln!(s, "    {} --> {} : {text}", ids[&e.source], ids[&e.target]);
        }
    }
    for id in d.nodes.iter().filter(|id| d.inner.contains(*id)) {
        let e = ws.element(id).unwrap();
        if !e.description.trim().is_empty() {
            let _ = writeln!(s, "    note for {} \"{}\"", ids[id], label(&e.description));
        }
    }
    s
}

pub fn to_mermaid(ws: &Workspace, focus: Option<&str>) -> String {
    let ids = identifiers(ws);
    let d = ws.diagram(focus);
    let focus_el = focus.and_then(|f| ws.element(f));
    if let Some(f) = focus_el.filter(|e| e.kind == Kind::Component) {
        return class_diagram(ws, f, &d, &ids);
    }
    let mut s = String::new();
    let header = match focus_el.map(|e| e.kind) {
        None => "C4Context",
        Some(Kind::SoftwareSystem) => "C4Container",
        Some(_) => "C4Component",
    };
    let _ = writeln!(s, "{header}");
    let title = match focus_el {
        None => format!("System Context: {}", ws.name),
        Some(e) if e.kind == Kind::SoftwareSystem => format!("Containers: {}", e.name),
        Some(e) => format!("Components: {}", e.name),
    };
    let _ = writeln!(s, "    title {}", title.replace('"', "'"));

    let line = |id: &str| -> String {
        let e = ws.element(id).unwrap();
        let ext = if e.external { "_Ext" } else { "" };
        let db = if e.shape == Shape::Database { "Db" } else { "" };
        match e.kind {
            Kind::Person => format!("Person{ext}({}, {}, {})", ids[id], q(&e.name), q(&e.description)),
            Kind::SoftwareSystem => format!("System{db}{ext}({}, {}, {})", ids[id], q(&e.name), q(&e.description)),
            Kind::Container => format!(
                "Container{db}{ext}({}, {}, {}, {})",
                ids[id],
                q(&e.name),
                q(&e.technology),
                q(&e.description)
            ),
            Kind::Component | Kind::Code => format!(
                "Component{db}{ext}({}, {}, {}, {})",
                ids[id],
                q(&e.name),
                q(&e.technology),
                q(&e.description)
            ),
        }
    };

    for id in d.nodes.iter().filter(|id| !d.inner.contains(*id) || focus.is_none()) {
        let _ = writeln!(s, "    {}", line(id));
    }
    if let Some(f) = focus_el {
        let boundary = if f.kind == Kind::SoftwareSystem { "System_Boundary" } else { "Container_Boundary" };
        let _ = writeln!(s, "    {boundary}(b_{}, {}) {{", ids[&f.id], q(&f.name));
        for id in d.nodes.iter().filter(|id| d.inner.contains(*id)) {
            let _ = writeln!(s, "        {}", line(id));
        }
        let _ = writeln!(s, "    }}");
    }
    for e in &d.edges {
        let _ = write!(s, "    Rel({}, {}, {}", ids[&e.source], ids[&e.target], q(&e.description));
        if !e.technology.is_empty() {
            let _ = write!(s, ", {}", q(&e.technology));
        }
        let _ = writeln!(s, ")");
    }
    s
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{ops::resolve, sample::sample_workspace};

    #[test]
    fn container_view() {
        let ws = sample_workspace();
        let shop = resolve(&ws, "Bookshop").unwrap();
        let m = to_mermaid(&ws, Some(&shop));
        assert!(m.starts_with("C4Container"));
        assert!(m.contains("System_Boundary(b_bookshop, \"Bookshop\") {"));
        assert!(m.contains("ContainerDb(database, \"Database\", \"PostgreSQL 17\""));
        assert!(m.contains("System_Ext(payment_provider"));
        assert!(m.contains("Rel(web_app, store_api, \"Fetches books · Places orders\", \"JSON/HTTPS\")"));
    }

    #[test]
    fn context_view() {
        let ws = sample_workspace();
        let m = to_mermaid(&ws, None);
        assert!(m.starts_with("C4Context"));
        assert!(m.contains("Person(customer"));
        assert!(!m.contains("Boundary"));
    }
}
