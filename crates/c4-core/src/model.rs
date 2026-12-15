//! The C4 model: people, software systems, containers, components, code
//! elements and the relationships between them, plus the logic that turns the model into the
//! diagram shown at each C4 level.

use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap, HashSet};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    Person,
    SoftwareSystem,
    Container,
    Component,
    /// Level 4: a class, interface, function or module inside a component.
    Code,
}

impl Kind {
    pub fn label(self) -> &'static str {
        match self {
            Kind::Person => "Person",
            Kind::SoftwareSystem => "Software System",
            Kind::Container => "Container",
            Kind::Component => "Component",
            Kind::Code => "Code",
        }
    }

    pub fn plural(self) -> &'static str {
        match self {
            Kind::Person => "people",
            Kind::SoftwareSystem => "systems",
            Kind::Container => "containers",
            Kind::Component => "components",
            Kind::Code => "code elements",
        }
    }

    /// The kind of element that lives one C4 level below this one.
    pub fn child_kind(self) -> Option<Kind> {
        match self {
            Kind::SoftwareSystem => Some(Kind::Container),
            Kind::Container => Some(Kind::Component),
            Kind::Component => Some(Kind::Code),
            _ => None,
        }
    }

    pub fn has_technology(self) -> bool {
        matches!(self, Kind::Container | Kind::Component | Kind::Code)
    }

    /// The kind an element of this kind must be nested in, if any.
    pub fn parent_kind(self) -> Option<Kind> {
        match self {
            Kind::Container => Some(Kind::SoftwareSystem),
            Kind::Component => Some(Kind::Container),
            Kind::Code => Some(Kind::Component),
            _ => None,
        }
    }

    pub fn keyword(self) -> &'static str {
        match self {
            Kind::Person => "person",
            Kind::SoftwareSystem => "system",
            Kind::Container => "container",
            Kind::Component => "component",
            Kind::Code => "code",
        }
    }

    pub fn can_be_external(self) -> bool {
        matches!(self, Kind::Person | Kind::SoftwareSystem)
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Shape {
    #[default]
    Box,
    Database,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Element {
    pub id: String,
    pub kind: Kind,
    pub name: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub technology: String,
    #[serde(default)]
    pub external: bool,
    #[serde(default)]
    pub shape: Shape,
    #[serde(default)]
    pub parent: Option<String>,
    /// Icon reference as "pack/name", e.g. "aws/lambda". See [`crate::icons`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub icon: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Relationship {
    pub id: String,
    pub source: String,
    pub target: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub technology: String,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Pos {
    pub x: f32,
    pub y: f32,
}

impl Pos {
    pub fn new(x: f32, y: f32) -> Self {
        Self { x, y }
    }
}

/// Key of the layout for one diagram: "landscape" for level 1, otherwise the
/// id of the element whose insides the diagram shows.
pub fn view_key(focus: Option<&str>) -> String {
    focus.unwrap_or("landscape").to_string()
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Workspace {
    pub name: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub elements: Vec<Element>,
    #[serde(default)]
    pub relationships: Vec<Relationship>,
    /// Node positions per diagram, keyed by [`view_key`].
    #[serde(default)]
    pub layouts: BTreeMap<String, BTreeMap<String, Pos>>,
}

/// A relationship as drawn in one diagram. Relationships between elements
/// that are deeper than the diagram shows are lifted to the visible ancestor
/// ("implied" relationships), and duplicates are merged.
#[derive(Clone, Debug, PartialEq)]
pub struct Edge {
    pub source: String,
    pub target: String,
    pub relationship_ids: Vec<String>,
    pub description: String,
    pub technology: String,
    pub implied: bool,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Diagram {
    pub focus: Option<String>,
    /// Element ids in draw order: inner elements first, then context.
    pub nodes: Vec<String>,
    /// Elements that live directly inside the focus element.
    pub inner: HashSet<String>,
    pub edges: Vec<Edge>,
}

pub const NODE_W: f32 = 240.0;
pub const NODE_H: f32 = 140.0;

impl Workspace {
    pub fn new(name: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            ..Default::default()
        }
    }

    pub fn element(&self, id: &str) -> Option<&Element> {
        self.elements.iter().find(|e| e.id == id)
    }

    pub fn element_mut(&mut self, id: &str) -> Option<&mut Element> {
        self.elements.iter_mut().find(|e| e.id == id)
    }

    pub fn relationship(&self, id: &str) -> Option<&Relationship> {
        self.relationships.iter().find(|r| r.id == id)
    }

    pub fn relationship_mut(&mut self, id: &str) -> Option<&mut Relationship> {
        self.relationships.iter_mut().find(|r| r.id == id)
    }

    pub fn name_of(&self, id: &str) -> String {
        self.element(id)
            .map(|e| e.name.clone())
            .unwrap_or_else(|| "?".into())
    }

    pub fn children<'a>(&'a self, parent: Option<&'a str>) -> impl Iterator<Item = &'a Element> + 'a {
        self.elements
            .iter()
            .filter(move |e| e.parent.as_deref() == parent)
    }

    pub fn child_count(&self, id: &str) -> usize {
        self.children(Some(id)).count()
    }

    /// Ids from the top-level ancestor down to `id` itself.
    pub fn chain(&self, id: &str) -> Vec<String> {
        let mut chain = vec![];
        let mut current = Some(id.to_string());
        while let Some(cur) = current {
            if chain.contains(&cur) {
                break; // defensive: never loop on a corrupt file
            }
            current = self.element(&cur).and_then(|e| e.parent.clone());
            chain.push(cur);
        }
        chain.reverse();
        chain
    }

    pub fn is_ancestor(&self, ancestor: &str, of: &str) -> bool {
        let chain = self.chain(of);
        chain.len() > 1 && chain[..chain.len() - 1].iter().any(|c| c == ancestor)
    }

    fn fresh_id(&self, prefix: &str) -> String {
        loop {
            let id = format!(
                "{prefix}-{}",
                &uuid::Uuid::new_v4().simple().to_string()[..8]
            );
            if self.element(&id).is_none() && self.relationship(&id).is_none() {
                return id;
            }
        }
    }

    pub fn add_element(&mut self, kind: Kind, name: &str, parent: Option<&str>) -> String {
        let id = self.fresh_id(match kind {
            Kind::Person => "person",
            Kind::SoftwareSystem => "system",
            Kind::Container => "container",
            Kind::Component => "component",
            Kind::Code => "code",
        });
        self.elements.push(Element {
            id: id.clone(),
            kind,
            name: name.into(),
            description: String::new(),
            technology: String::new(),
            external: false,
            shape: Shape::Box,
            parent: parent.map(str::to_string),
            icon: None,
        });
        id
    }

    /// Adds a relationship unless it would point at itself or along the
    /// element's own nesting (a container cannot "use" its own system).
    pub fn add_relationship(&mut self, source: &str, target: &str, description: &str) -> Option<String> {
        if source == target
            || self.element(source).is_none()
            || self.element(target).is_none()
            || self.is_ancestor(source, target)
            || self.is_ancestor(target, source)
        {
            return None;
        }
        let id = self.fresh_id("rel");
        self.relationships.push(Relationship {
            id: id.clone(),
            source: source.into(),
            target: target.into(),
            description: description.into(),
            technology: String::new(),
        });
        Some(id)
    }

    /// Removes an element, everything nested inside it, and every
    /// relationship and layout entry that refers to any of them.
    pub fn remove_element(&mut self, id: &str) {
        let doomed: HashSet<String> = self
            .elements
            .iter()
            .filter(|e| e.id == id || self.is_ancestor(id, &e.id))
            .map(|e| e.id.clone())
            .collect();
        self.elements.retain(|e| !doomed.contains(&e.id));
        self.relationships
            .retain(|r| !doomed.contains(&r.source) && !doomed.contains(&r.target));
        for layout in self.layouts.values_mut() {
            layout.retain(|k, _| !doomed.contains(k));
        }
        for key in &doomed {
            self.layouts.remove(key);
        }
    }

    pub fn remove_relationship(&mut self, id: &str) {
        self.relationships.retain(|r| r.id != id);
    }

    pub fn position(&self, focus: Option<&str>, id: &str) -> Option<Pos> {
        self.layouts.get(&view_key(focus))?.get(id).copied()
    }

    pub fn set_position(&mut self, focus: Option<&str>, id: &str, pos: Pos) {
        self.layouts
            .entry(view_key(focus))
            .or_default()
            .insert(id.to_string(), pos);
    }

    pub fn hide_from_view(&mut self, focus: Option<&str>, id: &str) {
        if let Some(layout) = self.layouts.get_mut(&view_key(focus)) {
            layout.remove(id);
        }
    }

    /// The element that stands for `id` in the diagram of `focus`, or `None`
    /// when `id` is the focus element itself or one of its ancestors.
    pub fn visible_as(&self, focus: Option<&str>, id: &str) -> Option<String> {
        let chain = self.chain(id);
        let focus_chain = focus.map(|f| self.chain(f)).unwrap_or_default();
        let common = chain
            .iter()
            .zip(focus_chain.iter())
            .take_while(|(a, b)| a == b)
            .count();
        chain.get(common).cloned()
    }

    pub fn diagram(&self, focus: Option<&str>) -> Diagram {
        let inner: Vec<String> = self.children(focus).map(|e| e.id.clone()).collect();
        let inner_set: HashSet<String> = inner.iter().cloned().collect();

        // Lift every relationship to what this diagram can show.
        let mut lifted: Vec<(String, String, &Relationship)> = vec![];
        for rel in &self.relationships {
            let (Some(s), Some(t)) = (
                self.visible_as(focus, &rel.source),
                self.visible_as(focus, &rel.target),
            ) else {
                continue;
            };
            if s != t {
                lifted.push((s, t, rel));
            }
        }

        // Context elements: anything connected to an inner element, plus
        // anything the user placed on this diagram explicitly.
        let mut nodes = inner.clone();
        let mut in_view: HashSet<String> = inner_set.clone();
        let mut add = |id: &String, nodes: &mut Vec<String>| {
            if in_view.insert(id.clone()) {
                nodes.push(id.clone());
            }
        };
        if focus.is_some() {
            for (s, t, _) in &lifted {
                if inner_set.contains(s) {
                    add(t, &mut nodes);
                }
                if inner_set.contains(t) {
                    add(s, &mut nodes);
                }
            }
            if let Some(layout) = self.layouts.get(&view_key(focus)) {
                for id in layout.keys() {
                    if self.element(id).is_some()
                        && self.visible_as(focus, id).as_deref() == Some(id.as_str())
                    {
                        add(id, &mut nodes);
                    }
                }
            }
        }

        // Merge relationships that land on the same pair of nodes.
        let mut edges: Vec<Edge> = vec![];
        let mut index: HashMap<(String, String), usize> = HashMap::new();
        for (s, t, rel) in lifted {
            if !in_view.contains(&s) || !in_view.contains(&t) {
                continue;
            }
            let implied = rel.source != s || rel.target != t;
            let key = (s.clone(), t.clone());
            if let Some(&i) = index.get(&key) {
                let edge = &mut edges[i];
                edge.relationship_ids.push(rel.id.clone());
                edge.implied |= implied;
                if !rel.description.is_empty() && !edge.description.split(" · ").any(|d| d == rel.description) {
                    if !edge.description.is_empty() {
                        edge.description.push_str(" · ");
                    }
                    edge.description.push_str(&rel.description);
                }
                if edge.technology.is_empty() {
                    edge.technology = rel.technology.clone();
                }
            } else {
                index.insert(key, edges.len());
                edges.push(Edge {
                    source: s,
                    target: t,
                    relationship_ids: vec![rel.id.clone()],
                    description: rel.description.clone(),
                    technology: rel.technology.clone(),
                    implied,
                });
            }
        }

        Diagram {
            focus: focus.map(str::to_string),
            nodes,
            inner: inner_set,
            edges,
        }
    }

    /// Gives every node in the diagram a position, placing new ones in free
    /// grid cells: people above, inner elements in the middle, other
    /// context elements below. Returns true when anything was placed.
    pub fn ensure_layout(&mut self, diagram: &Diagram) -> bool {
        let focus = diagram.focus.as_deref();
        let mut occupied: Vec<Pos> = diagram
            .nodes
            .iter()
            .filter_map(|id| self.position(focus, id))
            .collect();
        let mut changed = false;
        for id in &diagram.nodes {
            if self.position(focus, id).is_some() {
                continue;
            }
            let kind = self.element(id).map(|e| e.kind);
            let row = if focus.is_none() {
                match kind {
                    Some(Kind::Person) => 0,
                    _ => 1,
                }
            } else if diagram.inner.contains(id) {
                1
            } else if kind == Some(Kind::Person) {
                0
            } else {
                3
            };
            let pos = free_slot(&occupied, row);
            occupied.push(pos);
            self.set_position(focus, id, pos);
            changed = true;
        }
        changed
    }

    pub fn counts(&self) -> [(Kind, usize); 5] {
        let n = |k| self.elements.iter().filter(|e| e.kind == k).count();
        [
            (Kind::Person, n(Kind::Person)),
            (Kind::SoftwareSystem, n(Kind::SoftwareSystem)),
            (Kind::Container, n(Kind::Container)),
            (Kind::Component, n(Kind::Component)),
            (Kind::Code, n(Kind::Code)),
        ]
    }
}

const SLOT_W: f32 = NODE_W + 80.0;
const SLOT_H: f32 = NODE_H + 110.0;

/// First grid cell in `row` (searching outward from the centre column, then
/// later rows) that doesn't overlap an occupied position.
pub fn free_slot(occupied: &[Pos], row: i32) -> Pos {
    for r in row..row + 20 {
        for i in 0..12 {
            // 0, 1, -1, 2, -2, ...
            let col = if i % 2 == 0 { i / 2 } else { -(i / 2) - 1 };
            let pos = Pos::new(col as f32 * SLOT_W, r as f32 * SLOT_H);
            let clear = occupied.iter().all(|o| {
                (o.x - pos.x).abs() >= NODE_W + 20.0 || (o.y - pos.y).abs() >= NODE_H + 40.0
            });
            if clear {
                return pos;
            }
        }
    }
    Pos::new(0.0, (row + 20) as f32 * SLOT_H)
}

/// Distance from point `p` to the segment `a`–`b`.
pub fn distance_to_segment(p: (f32, f32), a: (f32, f32), b: (f32, f32)) -> f32 {
    let (dx, dy) = (b.0 - a.0, b.1 - a.1);
    let len2 = dx * dx + dy * dy;
    let t = if len2 == 0.0 {
        0.0
    } else {
        (((p.0 - a.0) * dx + (p.1 - a.1) * dy) / len2).clamp(0.0, 1.0)
    };
    let (cx, cy) = (a.0 + t * dx, a.1 + t * dy);
    ((p.0 - cx).powi(2) + (p.1 - cy).powi(2)).sqrt()
}

/// Where the ray from the centre of a `w`×`h` box at `center` towards
/// `toward` leaves the box.
pub fn box_exit(center: (f32, f32), w: f32, h: f32, toward: (f32, f32)) -> (f32, f32) {
    let (dx, dy) = (toward.0 - center.0, toward.1 - center.1);
    if dx == 0.0 && dy == 0.0 {
        return center;
    }
    let tx = if dx != 0.0 { (w / 2.0) / dx.abs() } else { f32::INFINITY };
    let ty = if dy != 0.0 { (h / 2.0) / dy.abs() } else { f32::INFINITY };
    let t = tx.min(ty);
    (center.0 + dx * t, center.1 + dy * t)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sample::sample_workspace;

    fn find(ws: &Workspace, name: &str) -> String {
        ws.elements.iter().find(|e| e.name == name).unwrap().id.clone()
    }

    #[test]
    fn landscape_lifts_container_relationships_to_systems() {
        let ws = sample_workspace();
        let d = ws.diagram(None);
        let shop = find(&ws, "Bookshop");
        let pay = find(&ws, "Payment Provider");
        // The API container calls the payment provider; at level 1 that
        // becomes Bookshop -> Payment Provider.
        assert!(d.edges.iter().any(|e| e.source == shop && e.target == pay));
        assert!(d.nodes.iter().all(|id| ws.element(id).unwrap().parent.is_none()));
    }

    #[test]
    fn container_view_shows_connected_context_only() {
        let ws = sample_workspace();
        let shop = find(&ws, "Bookshop");
        let d = ws.diagram(Some(&shop));
        let api = find(&ws, "Store API");
        let customer = find(&ws, "Customer");
        assert!(d.inner.contains(&api));
        assert!(d.nodes.contains(&customer));
        assert!(!d.nodes.contains(&shop), "focus element is the boundary, not a node");
    }

    #[test]
    fn component_view_maps_sibling_containers() {
        let ws = sample_workspace();
        let api = find(&ws, "Store API");
        let db = find(&ws, "Database");
        let repo = find(&ws, "Order Repository");
        assert_eq!(ws.visible_as(Some(&api), &repo), Some(repo.clone()));
        assert_eq!(ws.visible_as(Some(&api), &db), Some(db.clone()));
        assert_eq!(ws.visible_as(Some(&api), &api), None);
        let d = ws.diagram(Some(&api));
        assert!(d.edges.iter().any(|e| e.source == repo && e.target == db));
    }

    #[test]
    fn removing_a_system_removes_its_insides() {
        let mut ws = sample_workspace();
        let shop = find(&ws, "Bookshop");
        ws.remove_element(&shop);
        assert!(ws.elements.iter().all(|e| e.name != "Store API" && e.name != "Order Repository"));
        for r in &ws.relationships {
            assert!(ws.element(&r.source).is_some() && ws.element(&r.target).is_some());
        }
    }

    #[test]
    fn refuses_relationships_along_nesting() {
        let mut ws = sample_workspace();
        let shop = find(&ws, "Bookshop");
        let api = find(&ws, "Store API");
        assert!(ws.add_relationship(&api, &shop, "x").is_none());
        assert!(ws.add_relationship(&shop, &shop, "x").is_none());
    }

    #[test]
    fn layout_places_every_node_without_overlap() {
        let mut ws = Workspace::new("t");
        for i in 0..7 {
            ws.add_element(Kind::SoftwareSystem, &format!("S{i}"), None);
        }
        let d = ws.diagram(None);
        assert!(ws.ensure_layout(&d));
        let ps: Vec<Pos> = d.nodes.iter().map(|id| ws.position(None, id).unwrap()).collect();
        for (i, a) in ps.iter().enumerate() {
            for b in &ps[i + 1..] {
                assert!((a.x - b.x).abs() >= NODE_W || (a.y - b.y).abs() >= NODE_H);
            }
        }
    }

    #[test]
    fn json_round_trip() {
        let ws = sample_workspace();
        let json = serde_json::to_string_pretty(&ws).unwrap();
        let back: Workspace = serde_json::from_str(&json).unwrap();
        assert_eq!(ws, back);
    }

    #[test]
    fn geometry_helpers() {
        let p = box_exit((0.0, 0.0), 100.0, 50.0, (200.0, 0.0));
        assert_eq!(p, (50.0, 0.0));
        assert!((distance_to_segment((5.0, 5.0), (0.0, 0.0), (10.0, 0.0)) - 5.0).abs() < 1e-4);
    }
}
