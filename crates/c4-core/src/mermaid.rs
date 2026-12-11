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

pub fn to_mermaid(ws: &Workspace, focus: Option<&str>) -> String {
    let ids = identifiers(ws);
    let d = ws.diagram(focus);
    let focus_el = focus.and_then(|f| ws.element(f));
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
            Kind::Component => format!(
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
