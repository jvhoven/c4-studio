//! Automatic top-to-bottom layout.
//!
//! A layered ("Sugiyama style") layout: break cycles, put every box one row
//! below the lowest box that points at it, order each row to cut down arrow
//! crossings, then spread the boxes sideways so that connected boxes line up.
//! Arrows that skip rows get invisible stand-ins, so they stay out of the way
//! of the boxes in between.

use crate::model::{Diagram, Kind, Pos, Workspace, NODE_H, NODE_W};
use std::collections::{HashMap, HashSet};

const GAP_X: f32 = NODE_W + 80.0;
const GAP_Y: f32 = NODE_H + 110.0;
/// Width of the stand-in for an arrow that crosses a row.
const DUMMY_W: f32 = 20.0;
/// Isolated boxes (no arrows) are wrapped into rows of this many.
const ISOLATED_PER_ROW: usize = 4;

/// Space between the centres of two neighbours in a row. A stand-in gets
/// extra room so the arrow it carries clears the box beside it.
fn gap(wa: f32, wb: f32) -> f32 {
    let margin = if wa == DUMMY_W || wb == DUMMY_W { 140.0 } else { 80.0 };
    (wa + wb) / 2.0 + margin
}

fn snap10(v: f32) -> f32 {
    (v / 10.0).round() * 10.0
}


/// Places one row left to right, keeping `gaps[i]` between neighbours `i-1`
/// and `i`, as close as possible to the wanted positions (weighted by how
/// much each box minds moving). Pool-adjacent-violators on the positions
/// with the gaps taken out.
fn pack(wanted: &[f32], weight: &[f32], gaps: &[f32]) -> Vec<f32> {
    let n = wanted.len();
    let mut offset = vec![0.0f32; n];
    for i in 1..n {
        offset[i] = offset[i - 1] + gaps[i];
    }
    // blocks of (total weight, weighted sum, count)
    let mut blocks: Vec<(f32, f32, usize)> = vec![];
    for i in 0..n {
        blocks.push((weight[i], weight[i] * (wanted[i] - offset[i]), 1));
        while blocks.len() > 1 {
            let (w2, s2, c2) = blocks[blocks.len() - 1];
            let (w1, s1, c1) = blocks[blocks.len() - 2];
            if s1 / w1 <= s2 / w2 {
                break;
            }
            blocks.truncate(blocks.len() - 2);
            blocks.push((w1 + w2, s1 + s2, c1 + c2));
        }
    }
    let mut out = Vec::with_capacity(n);
    for (w, sum, count) in blocks {
        for _ in 0..count {
            out.push(sum / w);
        }
    }
    for i in 0..n {
        out[i] += offset[i];
    }
    out
}

/// Lays out `n` boxes joined by `edges` (source, target). Returns the rows,
/// top to bottom, each a list of `(box, x)` ordered left to right. The x
/// values are only meaningful relative to each other.
fn layered(n: usize, edges: &[(usize, usize)]) -> Vec<Vec<(usize, f32)>> {
    if n == 0 {
        return vec![];
    }
    let mut seen = HashSet::new();
    let edges: Vec<(usize, usize)> = edges
        .iter()
        .copied()
        .filter(|&(a, b)| a != b && a < n && b < n && seen.insert((a, b)))
        .collect();

    let mut degree = vec![0usize; n];
    for &(a, b) in &edges {
        degree[a] += 1;
        degree[b] += 1;
    }
    let connected: Vec<usize> = (0..n).filter(|&i| degree[i] > 0).collect();
    let isolated: Vec<usize> = (0..n).filter(|&i| degree[i] == 0).collect();

    let mut rows: Vec<Vec<(usize, f32)>> = vec![];
    if !connected.is_empty() {
        let mut local = vec![usize::MAX; n];
        for (li, &g) in connected.iter().enumerate() {
            local[g] = li;
        }
        let local_edges: Vec<(usize, usize)> = edges.iter().map(|&(a, b)| (local[a], local[b])).collect();
        for row in layered_connected(connected.len(), &local_edges, None) {
            rows.push(row.into_iter().map(|(li, x)| (connected[li], x)).collect());
        }
    }
    for chunk in isolated.chunks(ISOLATED_PER_ROW) {
        let count = chunk.len() as f32;
        rows.push(
            chunk
                .iter()
                .enumerate()
                .map(|(i, &b)| (b, (i as f32 - (count - 1.0) / 2.0) * GAP_X))
                .collect(),
        );
    }
    rows
}

/// Breaks cycles and gives every box a row: one below the lowest box that
/// points at it. Returns the edges that kept their direction and each box's
/// row. Edges that close a loop are left out (they still get drawn, pointing
/// upwards).
fn assign_layers(m: usize, edges: &[(usize, usize)]) -> (Vec<(usize, usize)>, Vec<usize>) {
    let mut out = vec![vec![]; m];
    for &(a, b) in edges {
        out[a].push(b);
    }
    let mut state = vec![0u8; m];
    let mut dag: Vec<(usize, usize)> = vec![];
    fn walk(u: usize, out: &[Vec<usize>], state: &mut [u8], dag: &mut Vec<(usize, usize)>) {
        state[u] = 1;
        for &v in &out[u] {
            if state[v] == 1 {
                continue;
            }
            dag.push((u, v));
            if state[v] == 0 {
                walk(v, out, state, dag);
            }
        }
        state[u] = 2;
    }
    for s in 0..m {
        if state[s] == 0 {
            walk(s, &out, &mut state, &mut dag);
        }
    }
    let mut indegree = vec![0usize; m];
    let mut next = vec![vec![]; m];
    for &(a, b) in &dag {
        indegree[b] += 1;
        next[a].push(b);
    }
    let mut layer = vec![0usize; m];
    let mut queue: Vec<usize> = (0..m).filter(|&i| indegree[i] == 0).collect();
    let mut head = 0;
    while head < queue.len() {
        let u = queue[head];
        head += 1;
        for &v in &next[u] {
            layer[v] = layer[v].max(layer[u] + 1);
            indegree[v] -= 1;
            if indegree[v] == 0 {
                queue.push(v);
            }
        }
    }
    (dag, layer)
}

/// The layered layout. With `fixed`, every box is put in the given row
/// instead (arrows that don't point downwards are then ignored).
fn layered_connected(m: usize, edges: &[(usize, usize)], fixed: Option<&[usize]>) -> Vec<Vec<(usize, f32)>> {
    let (dag, layer) = match fixed {
        Some(rows) => {
            let mut seen = HashSet::new();
            let dag: Vec<(usize, usize)> =
                edges.iter().copied().filter(|&(a, b)| rows[a] < rows[b] && seen.insert((a, b))).collect();
            (dag, rows.to_vec())
        }
        None => assign_layers(m, edges),
    };

    // 3. Stand-ins for arrows that skip rows, so every edge joins
    //    neighbouring rows.
    let mut node_layer = layer.clone();
    let mut width = vec![NODE_W; m];
    let mut up: Vec<Vec<usize>> = vec![vec![]; m];
    let mut down: Vec<Vec<usize>> = vec![vec![]; m];
    // For a stand-in: the two boxes its arrow joins and how far along it is.
    let mut anchor: Vec<Option<(usize, usize, f32)>> = vec![None; m];
    for &(a, b) in &dag {
        let mut prev = a;
        for l in layer[a] + 1..layer[b] {
            let d = node_layer.len();
            anchor.push(Some((a, b, (l - layer[a]) as f32 / (layer[b] - layer[a]) as f32)));
            node_layer.push(l);
            width.push(DUMMY_W);
            up.push(vec![]);
            down.push(vec![]);
            down[prev].push(d);
            up[d].push(prev);
            prev = d;
        }
        down[prev].push(b);
        up[b].push(prev);
    }
    let total = node_layer.len();
    let depth = node_layer.iter().copied().max().unwrap_or(0) + 1;
    let mut layers: Vec<Vec<usize>> = vec![vec![]; depth];
    for v in 0..total {
        layers[node_layer[v]].push(v);
    }

    // 4. Order each row to cut down crossings (barycentre sweeps).
    let crossings = |layers: &[Vec<usize>]| -> usize {
        let mut pos = vec![0usize; total];
        for l in layers {
            for (i, &v) in l.iter().enumerate() {
                pos[v] = i;
            }
        }
        let mut count = 0;
        for row in layers.iter().take(layers.len().saturating_sub(1)) {
            let mut pairs: Vec<(usize, usize)> = vec![];
            for &u in row {
                for &w in &down[u] {
                    pairs.push((pos[u], pos[w]));
                }
            }
            for (i, a) in pairs.iter().enumerate() {
                for b in &pairs[i + 1..] {
                    if (a.0 < b.0 && a.1 > b.1) || (a.0 > b.0 && a.1 < b.1) {
                        count += 1;
                    }
                }
            }
        }
        count
    };
    let mut best = layers.clone();
    let mut best_score = crossings(&layers);
    for sweep in 0..16 {
        if best_score == 0 {
            break;
        }
        let downwards = sweep % 2 == 0;
        let order: Vec<usize> = if downwards { (1..depth).collect() } else { (0..depth - 1).rev().collect() };
        let mut pos = vec![0usize; total];
        for l in &layers {
            for (i, &v) in l.iter().enumerate() {
                pos[v] = i;
            }
        }
        for l in order {
            let neighbours = if downwards { &up } else { &down };
            let mut keyed: Vec<(f32, usize)> = layers[l]
                .iter()
                .map(|&v| {
                    let nb = &neighbours[v];
                    let key = if nb.is_empty() {
                        pos[v] as f32
                    } else {
                        nb.iter().map(|&u| pos[u] as f32).sum::<f32>() / nb.len() as f32
                    };
                    (key, v)
                })
                .collect();
            keyed.sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap_or(std::cmp::Ordering::Equal));
            layers[l] = keyed.into_iter().map(|(_, v)| v).collect();
            for (i, &v) in layers[l].iter().enumerate() {
                pos[v] = i;
            }
        }
        let score = crossings(&layers);
        if score < best_score {
            best_score = score;
            best = layers.clone();
        }
    }
    let layers = best;

    // 5. Sideways placement: pack each row, then pull boxes towards their
    //    neighbours in the row above, then below, a few times.
    let mut x = vec![0.0f32; total];
    for l in &layers {
        let mut cur = 0.0;
        for (i, &v) in l.iter().enumerate() {
            if i > 0 {
                cur += gap(width[l[i - 1]], width[v]);
            }
            x[v] = cur;
        }
        let shift = cur / 2.0;
        for &v in l {
            x[v] -= shift;
        }
    }
    for pass in 0..16 {
        let downwards = pass % 2 == 0;
        let order: Vec<usize> = if downwards { (1..depth).collect() } else { (0..depth - 1).rev().collect() };
        for l in order {
            let row = &layers[l];
            let neighbours = if downwards { &up } else { &down };
            let desired: Vec<f32> = row
                .iter()
                .map(|&v| {
                    if let Some((a, b, t)) = anchor[v] {
                        return x[a] * (1.0 - t) + x[b] * t;
                    }
                    let nb = &neighbours[v];
                    if nb.is_empty() {
                        x[v]
                    } else {
                        nb.iter().map(|&u| x[u]).sum::<f32>() / nb.len() as f32
                    }
                })
                .collect();
            // Stand-ins hold their line; boxes make room.
            let weight: Vec<f32> = row.iter().map(|&v| if anchor[v].is_some() { 20.0 } else { 1.0 }).collect();
            let gaps: Vec<f32> = (0..row.len())
                .map(|i| if i == 0 { 0.0 } else { gap(width[row[i - 1]], width[row[i]]) })
                .collect();
            let placed = pack(&desired, &weight, &gaps);
            for (i, &v) in row.iter().enumerate() {
                x[v] = placed[i];
            }
        }
    }

    layers
        .iter()
        .map(|l| l.iter().filter(|&&v| v < m).map(|&v| (v, x[v])).collect())
        .collect()
}

impl Workspace {
    /// Rearranges every box in `diagram` top to bottom, following the
    /// relationships: boxes that others point at sit below them, and boxes
    /// are ordered to cut down crossing arrows. In a system or container
    /// diagram the inner boxes are laid out together, with people and the
    /// systems that call into them above and the rest below. Returns true
    /// when any box moved.
    pub fn auto_layout(&mut self, diagram: &Diagram) -> bool {
        let focus = diagram.focus.as_deref();
        let ids = &diagram.nodes;
        let n = ids.len();
        let index: HashMap<&str, usize> = ids.iter().enumerate().map(|(i, s)| (s.as_str(), i)).collect();
        let edges: Vec<(usize, usize)> = diagram
            .edges
            .iter()
            .filter_map(|e| Some((*index.get(e.source.as_str())?, *index.get(e.target.as_str())?)))
            .collect();

        // (box, x, row)
        let mut placed: Vec<(usize, f32, usize)> = vec![];
        if focus.is_none() || diagram.inner.is_empty() {
            for (r, row) in layered(n, &edges).into_iter().enumerate() {
                placed.extend(row.into_iter().map(|(b, x)| (b, x, r)));
            }
        } else {
            let inner: Vec<usize> = (0..n).filter(|&i| diagram.inner.contains(&ids[i])).collect();
            let context: Vec<usize> = (0..n).filter(|&i| !diagram.inner.contains(&ids[i])).collect();
            let is_inner: HashSet<usize> = inner.iter().copied().collect();
            let local: HashMap<usize, usize> = inner.iter().enumerate().map(|(li, &g)| (g, li)).collect();
            let inner_edges: Vec<(usize, usize)> = edges
                .iter()
                .filter_map(|&(a, b)| Some((*local.get(&a)?, *local.get(&b)?)))
                .collect();

            // People and the boxes that call into the diagram go above it,
            // everything else below. The inner boxes keep their own rows in
            // between, so the boundary around them never swallows an outside
            // box, and long arrows get routed around the boxes they pass.
            let is_top = |c: usize| {
                self.element(&ids[c]).map(|e| e.kind) == Some(Kind::Person)
                    || (edges.iter().any(|&(a, b)| a == c && is_inner.contains(&b))
                        && !edges.iter().any(|&(a, b)| b == c && is_inner.contains(&a)))
            };
            let (top, bottom): (Vec<usize>, Vec<usize>) = context.iter().copied().partition(|&c| is_top(c));
            let (_, inner_layer) = assign_layers(inner.len(), &inner_edges);
            let depth = inner_layer.iter().max().map_or(0, |m| m + 1);
            let base = usize::from(!top.is_empty());
            let mut row_of = vec![0usize; n];
            for (li, &g) in inner.iter().enumerate() {
                row_of[g] = base + inner_layer[li];
            }
            for &c in &bottom {
                row_of[c] = base + depth;
            }
            for (r, row) in layered_connected(n, &edges, Some(&row_of)).into_iter().enumerate() {
                placed.extend(row.into_iter().map(|(b, x)| (b, x, r)));
            }
        }

        if placed.is_empty() {
            return false;
        }
        let min = placed.iter().map(|p| p.1).fold(f32::MAX, f32::min);
        let max = placed.iter().map(|p| p.1).fold(f32::MIN, f32::max);
        let mid = (min + max) / 2.0;
        let mut changed = false;
        for (b, x, row) in placed {
            let pos = Pos::new(snap10(x - mid), row as f32 * GAP_Y);
            if self.position(focus, &ids[b]) != Some(pos) {
                self.set_position(focus, &ids[b], pos);
                changed = true;
            }
        }
        changed
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::Kind;

    fn systems(ws: &mut Workspace, names: &[&str]) -> Vec<String> {
        names.iter().map(|n| ws.add_element(Kind::SoftwareSystem, n, None)).collect()
    }

    fn pos(ws: &Workspace, focus: Option<&str>, id: &str) -> Pos {
        ws.position(focus, id).unwrap()
    }

    #[test]
    fn a_chain_goes_straight_down() {
        let mut ws = Workspace::new("t");
        let s = systems(&mut ws, &["A", "B", "C"]);
        ws.add_relationship(&s[0], &s[1], "");
        ws.add_relationship(&s[1], &s[2], "");
        let d = ws.diagram(None);
        assert!(ws.auto_layout(&d));
        let (a, b, c) = (pos(&ws, None, &s[0]), pos(&ws, None, &s[1]), pos(&ws, None, &s[2]));
        assert!(a.y < b.y && b.y < c.y);
        assert_eq!((a.x, b.x), (b.x, c.x));
    }

    #[test]
    fn untangles_crossing_arrows() {
        let mut ws = Workspace::new("t");
        let s = systems(&mut ws, &["S1", "S2", "T1", "T2"]);
        ws.add_relationship(&s[0], &s[3], "");
        ws.add_relationship(&s[1], &s[2], "");
        let d = ws.diagram(None);
        ws.auto_layout(&d);
        let x = |i: usize| pos(&ws, None, &s[i]).x;
        // S1 and T2 are joined, S2 and T1 are joined: the pairs must not cross.
        assert_eq!(x(0) < x(1), x(3) < x(2));
    }

    #[test]
    fn nothing_overlaps_and_cycles_are_fine() {
        let mut ws = Workspace::new("t");
        let s = systems(&mut ws, &["A", "B", "C", "D", "E", "F", "G", "H", "I"]);
        for (a, b) in [(0, 1), (1, 2), (2, 0), (0, 3), (3, 4), (4, 5), (0, 5), (6, 5), (7, 3)] {
            ws.add_relationship(&s[a], &s[b], "");
        }
        let d = ws.diagram(None);
        ws.auto_layout(&d);
        let ps: Vec<Pos> = s.iter().map(|id| pos(&ws, None, id)).collect();
        for (i, a) in ps.iter().enumerate() {
            for b in &ps[i + 1..] {
                assert!((a.x - b.x).abs() >= NODE_W || (a.y - b.y).abs() >= NODE_H, "{a:?} overlaps {b:?}");
            }
        }
    }

    #[test]
    fn skipping_arrows_do_not_run_through_boxes() {
        // A -> B -> C and A -> C: B must not sit on the straight line A to C.
        let mut ws = Workspace::new("t");
        let s = systems(&mut ws, &["A", "B", "C"]);
        ws.add_relationship(&s[0], &s[1], "");
        ws.add_relationship(&s[1], &s[2], "");
        ws.add_relationship(&s[0], &s[2], "");
        let d = ws.diagram(None);
        ws.auto_layout(&d);
        let (a, b, c) = (pos(&ws, None, &s[0]), pos(&ws, None, &s[1]), pos(&ws, None, &s[2]));
        let line_x = (a.x + c.x) / 2.0;
        assert!((b.x - line_x).abs() >= NODE_W / 2.0, "B at {} sits on the line at {line_x}", b.x);
        assert!(a.y < b.y && b.y < c.y);
    }

    #[test]
    fn unconnected_boxes_go_below_the_connected_ones() {
        let mut ws = Workspace::new("t");
        let s = systems(&mut ws, &["Lonely", "A", "B"]);
        ws.add_relationship(&s[1], &s[2], "");
        let d = ws.diagram(None);
        ws.auto_layout(&d);
        assert!(pos(&ws, None, &s[0]).y > pos(&ws, None, &s[2]).y);
    }

    #[test]
    fn running_it_twice_changes_nothing() {
        let mut ws = Workspace::new("t");
        let s = systems(&mut ws, &["A", "B", "C", "D"]);
        for (a, b) in [(0, 1), (0, 2), (1, 3), (2, 3)] {
            ws.add_relationship(&s[a], &s[b], "");
        }
        let d = ws.diagram(None);
        assert!(ws.auto_layout(&d));
        assert!(!ws.auto_layout(&d));
    }

    #[test]
    fn a_focused_diagram_keeps_people_above_and_the_rest_below() {
        let mut ws = Workspace::new("t");
        let person = ws.add_element(Kind::Person, "User", None);
        let shop = ws.add_element(Kind::SoftwareSystem, "Shop", None);
        let mail = ws.add_element(Kind::SoftwareSystem, "Mail", None);
        let web = ws.add_element(Kind::Container, "Web", Some(&shop));
        let api = ws.add_element(Kind::Container, "API", Some(&shop));
        ws.add_relationship(&person, &web, "");
        ws.add_relationship(&web, &api, "");
        ws.add_relationship(&api, &mail, "");
        let d = ws.diagram(Some(&shop));
        ws.auto_layout(&d);
        let f = Some(shop.as_str());
        let (u, w, a, m) = (pos(&ws, f, &person), pos(&ws, f, &web), pos(&ws, f, &api), pos(&ws, f, &mail));
        assert!(u.y < w.y && w.y < a.y && a.y < m.y);
    }

    #[test]
    fn arrows_to_outside_boxes_clear_the_inner_boxes_they_pass() {
        let mut ws = Workspace::new("t");
        let shop = ws.add_element(Kind::SoftwareSystem, "Shop", None);
        let a = ws.add_element(Kind::Container, "A", Some(&shop));
        let b = ws.add_element(Kind::Container, "B", Some(&shop));
        let c = ws.add_element(Kind::Container, "C", Some(&shop));
        let ext = ws.add_element(Kind::SoftwareSystem, "Mail", None);
        ws.add_relationship(&a, &b, "");
        ws.add_relationship(&b, &c, "");
        ws.add_relationship(&a, &ext, "");
        let d = ws.diagram(Some(&shop));
        ws.auto_layout(&d);
        let f = Some(shop.as_str());
        let (pa, pb, pe) = (pos(&ws, f, &a), pos(&ws, f, &b), pos(&ws, f, &ext));
        let t = (pb.y - pa.y) / (pe.y - pa.y);
        let line_x = pa.x + (pe.x - pa.x) * t;
        assert!((pb.x - line_x).abs() >= NODE_W / 2.0, "B at {} is on the arrow at {line_x}", pb.x);
        // The outside box stays below every inner box.
        assert!(pe.y > pos(&ws, f, &c).y);
    }
}
