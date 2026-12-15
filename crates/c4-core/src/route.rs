//! Elbow routing for arrows.
//!
//! Every arrow leaves its source on the side that faces the target and enters
//! the target on the opposite side, with right-angle bends in between. Arrows
//! that share a side get their own attachment points, an arrow that would run
//! through a box is sent around it, arrows that would share a channel are
//! moved apart, and every label is put somewhere it covers nothing.
//!
//! This is pure geometry on rectangles, so it knows nothing about the model.

use std::collections::HashMap;

/// Clearance kept between an arrow and a box it passes.
const MARGIN: f32 = 8.0;
/// How far from a corner the first attachment point sits.
const INSET: f32 = 18.0;
/// Distance between arrows that share a channel.
const LANE: f32 = 12.0;
/// Boxes closer than this (in the direction of travel) are joined side to side.
const MIN_SEPARATION: f32 = 36.0;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Rect {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

impl Rect {
    pub fn new(x: f32, y: f32, w: f32, h: f32) -> Self {
        Rect { x, y, w, h }
    }
    pub fn right(&self) -> f32 {
        self.x + self.w
    }
    pub fn bottom(&self) -> f32 {
        self.y + self.h
    }
    pub fn cx(&self) -> f32 {
        self.x + self.w / 2.0
    }
    pub fn cy(&self) -> f32 {
        self.y + self.h / 2.0
    }
    fn grown(&self, m: f32) -> Rect {
        Rect::new(self.x - m, self.y - m, self.w + 2.0 * m, self.h + 2.0 * m)
    }
    #[cfg(test)]
    fn overlaps(&self, o: &Rect) -> bool {
        self.x < o.right() && o.x < self.right() && self.y < o.bottom() && o.y < self.bottom()
    }
    /// Whether the (axis-aligned) segment passes through the inside.
    fn crossed_by(&self, a: (f32, f32), b: (f32, f32)) -> bool {
        a.0.max(b.0) > self.x && a.0.min(b.0) < self.right() && a.1.max(b.1) > self.y && a.1.min(b.1) < self.bottom()
    }
}

pub struct EdgeSpec<'a> {
    pub source: &'a str,
    pub target: &'a str,
    /// Size of the label this arrow carries; `(0, 0)` for none.
    pub label: (f32, f32),
}

#[derive(Clone, Debug, PartialEq)]
pub struct Route {
    /// From the source's edge to the target's edge, right-angled.
    pub points: Vec<(f32, f32)>,
    /// Where the centre of the label goes.
    pub label: (f32, f32),
}

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
enum Side {
    Top,
    Bottom,
    Left,
    Right,
}

/// The direction an arrow travels, from the source box to the target box.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Dir {
    Down,
    Up,
    Right,
    Left,
}

impl Dir {
    /// Maps a point into the frame where this direction is "down".
    fn to_frame(self, p: (f32, f32)) -> (f32, f32) {
        match self {
            Dir::Down => p,
            Dir::Up => (p.0, -p.1),
            Dir::Right => (p.1, p.0),
            Dir::Left => (p.1, -p.0),
        }
    }
    fn back(self, p: (f32, f32)) -> (f32, f32) {
        match self {
            Dir::Down => p,
            Dir::Up => (p.0, -p.1),
            Dir::Right => (p.1, p.0),
            Dir::Left => (-p.1, p.0),
        }
    }
    fn rect_to_frame(self, r: &Rect) -> Rect {
        let a = self.to_frame((r.x, r.y));
        let b = self.to_frame((r.right(), r.bottom()));
        Rect::new(a.0.min(b.0), a.1.min(b.1), (a.0 - b.0).abs(), (a.1 - b.1).abs())
    }
    fn exit(self) -> Side {
        match self {
            Dir::Down => Side::Bottom,
            Dir::Up => Side::Top,
            Dir::Right => Side::Right,
            Dir::Left => Side::Left,
        }
    }
    fn entry(self) -> Side {
        match self {
            Dir::Down => Side::Top,
            Dir::Up => Side::Bottom,
            Dir::Right => Side::Left,
            Dir::Left => Side::Right,
        }
    }
}

fn direction(a: &Rect, b: &Rect) -> Dir {
    if b.y >= a.bottom() + MIN_SEPARATION {
        Dir::Down
    } else if a.y >= b.bottom() + MIN_SEPARATION {
        Dir::Up
    } else if b.cx() >= a.cx() {
        Dir::Right
    } else {
        Dir::Left
    }
}

fn port(r: &Rect, side: Side, i: usize, k: usize) -> (f32, f32) {
    let t = (i + 1) as f32 / (k + 1) as f32;
    let along_x = r.x + INSET.min(r.w / 4.0) + (r.w - 2.0 * INSET.min(r.w / 4.0)) * t;
    let along_y = r.y + INSET.min(r.h / 4.0) + (r.h - 2.0 * INSET.min(r.h / 4.0)) * t;
    match side {
        Side::Top => (along_x, r.y),
        Side::Bottom => (along_x, r.bottom()),
        Side::Left => (r.x, along_y),
        Side::Right => (r.right(), along_y),
    }
}

fn simplify(path: Vec<(f32, f32)>) -> Vec<(f32, f32)> {
    let mut out: Vec<(f32, f32)> = vec![];
    for p in path {
        if out.last().is_some_and(|q| (q.0 - p.0).abs() < 0.01 && (q.1 - p.1).abs() < 0.01) {
            continue;
        }
        while out.len() >= 2 {
            let (a, b) = (out[out.len() - 2], out[out.len() - 1]);
            let straight = ((a.0 - b.0).abs() < 0.01 && (b.0 - p.0).abs() < 0.01)
                || ((a.1 - b.1).abs() < 0.01 && (b.1 - p.1).abs() < 0.01);
            if straight {
                out.pop();
            } else {
                break;
            }
        }
        out.push(p);
    }
    out
}

fn cost(path: &[(f32, f32)], obstacles: &[Rect]) -> f32 {
    let mut hits = 0.0;
    for w in path.windows(2) {
        for o in obstacles {
            if o.grown(6.0).crossed_by(w[0], w[1]) {
                hits += 1.0;
            }
        }
    }
    let bends = path.len().saturating_sub(2) as f32;
    let length: f32 = path.windows(2).map(|w| (w[0].0 - w[1].0).abs() + (w[0].1 - w[1].1).abs()).sum();
    hits * 100_000.0 + bends * 60.0 + length
}

/// The best right-angled path from `s` down to `t` around `obstacles`.
fn path_down(s: (f32, f32), t: (f32, f32), obstacles: &[Rect]) -> Vec<(f32, f32)> {
    // The free horizontal channels between `s` and `t`.
    let mut bands: Vec<(f32, f32)> = obstacles
        .iter()
        .filter(|o| o.bottom() > s.1 && o.y < t.1)
        .map(|o| (o.y - MARGIN, o.bottom() + MARGIN))
        .collect();
    bands.sort_by(|a, b| a.0.total_cmp(&b.0));
    let mut channels = vec![];
    let mut start = s.1;
    for (lo, hi) in bands {
        if lo - start >= 20.0 {
            channels.push((start + lo) / 2.0);
        }
        start = start.max(hi);
    }
    if t.1 - start >= 20.0 {
        channels.push((start + t.1) / 2.0);
    }
    if channels.is_empty() {
        channels.push((s.1 + t.1) / 2.0);
    }
    let middle = (s.1 + t.1) / 2.0;

    let mut candidates: Vec<(f32, Vec<(f32, f32)>)> = vec![];
    for &ym in &channels {
        candidates.push((ym - middle, vec![s, (s.0, ym), (t.0, ym), t]));
    }
    if channels.len() > 1 {
        let (y1, y2) = (channels[0], *channels.last().unwrap());
        let mut spans: Vec<(f32, f32)> = obstacles
            .iter()
            .filter(|o| o.bottom() > y1 && o.y < y2)
            .map(|o| (o.x - MARGIN, o.right() + MARGIN))
            .collect();
        spans.sort_by(|a, b| a.0.total_cmp(&b.0));
        let mut free: Vec<f32> = vec![];
        let left_edge = spans.first().map_or(s.0.min(t.0), |f| f.0).min(s.0).min(t.0);
        free.push(left_edge - 40.0);
        let mut reach = f32::MIN;
        let mut prev_hi: Option<f32> = None;
        for (lo, hi) in &spans {
            if let Some(p) = prev_hi
                && lo - p.max(reach) >= 24.0
            {
                free.push((p.max(reach) + lo) / 2.0);
            }
            reach = reach.max(*hi);
            prev_hi = Some(reach);
        }
        free.push(reach.max(s.0).max(t.0) + 40.0);
        for xc in free {
            candidates.push((
                (xc - (s.0 + t.0) / 2.0).abs() * 0.01,
                vec![s, (s.0, y1), (xc, y1), (xc, y2), (t.0, y2), t],
            ));
        }
    }

    let mut best: Option<(f32, Vec<(f32, f32)>)> = None;
    for (tie, path) in candidates {
        let path = simplify(path);
        let c = cost(&path, obstacles) + tie.abs();
        if best.as_ref().is_none_or(|(b, _)| c < *b) {
            best = Some((c, path));
        }
    }
    best.map(|b| b.1).unwrap_or_else(|| vec![s, t])
}

#[derive(Clone, Copy, PartialEq)]
enum Orient {
    Horizontal,
    Vertical,
}

/// Moves interior segments sideways so arrows that would share a channel
/// run side by side instead.
fn spread(routes: &mut [Option<Route>], obstacles: &[Vec<Rect>]) {
    let mut placed: Vec<(Orient, f32, f32, f32)> = vec![]; // orientation, coordinate, from, to
    let conflicts = |placed: &[(Orient, f32, f32, f32)], o: Orient, c: f32, lo: f32, hi: f32| {
        placed.iter().any(|p| p.0 == o && (p.1 - c).abs() < LANE - 2.0 && hi.min(p.3) - lo.max(p.2) > 2.0)
    };
    for (ri, route) in routes.iter_mut().enumerate() {
        let Some(route) = route else { continue };
        let obstacles = &obstacles[ri];
        let n = route.points.len();
        if n < 4 {
            continue;
        }
        for k in 1..n - 2 {
            let (a, b) = (route.points[k], route.points[k + 1]);
            let orient = if (a.1 - b.1).abs() < 0.01 { Orient::Horizontal } else { Orient::Vertical };
            let (lo, hi) = match orient {
                Orient::Horizontal => (a.0.min(b.0), a.0.max(b.0)),
                Orient::Vertical => (a.1.min(b.1), a.1.max(b.1)),
            };
            let coord = |p: (f32, f32)| if orient == Orient::Horizontal { p.1 } else { p.0 };
            let base = coord(a);
            let mut chosen = base;
            for step in [0.0, 1.0, -1.0, 2.0, -2.0, 3.0, -3.0] {
                let c = base + step * LANE;
                if conflicts(&placed, orient, c, lo, hi) {
                    continue;
                }
                if step != 0.0 {
                    let mut moved = route.points.clone();
                    for p in [k, k + 1] {
                        match orient {
                            Orient::Horizontal => moved[p].1 = c,
                            Orient::Vertical => moved[p].0 = c,
                        }
                    }
                    // The pieces on either side must keep their direction and some length.
                    let ok = [(k - 1, k), (k + 1, k + 2)].iter().all(|&(i, j)| {
                        let old = (route.points[j].0 - route.points[i].0, route.points[j].1 - route.points[i].1);
                        let new = (moved[j].0 - moved[i].0, moved[j].1 - moved[i].1);
                        old.0 * new.0 + old.1 * new.1 > 0.0 && new.0.abs() + new.1.abs() >= 8.0
                    }) && cost(&moved, obstacles) < 100_000.0;
                    if !ok {
                        continue;
                    }
                }
                chosen = c;
                break;
            }
            if chosen != base {
                for p in [k, k + 1] {
                    match orient {
                        Orient::Horizontal => route.points[p].1 = chosen,
                        Orient::Vertical => route.points[p].0 = chosen,
                    }
                }
            }
            placed.push((orient, chosen, lo, hi));
        }
    }
}

fn arc_middle(points: &[(f32, f32)]) -> (f32, f32) {
    let total: f32 = points.windows(2).map(|w| (w[0].0 - w[1].0).abs() + (w[0].1 - w[1].1).abs()).sum();
    let mut left = total / 2.0;
    for w in points.windows(2) {
        let len = (w[0].0 - w[1].0).abs() + (w[0].1 - w[1].1).abs();
        if left <= len && len > 0.0 {
            let t = left / len;
            return (w[0].0 + (w[1].0 - w[0].0) * t, w[0].1 + (w[1].1 - w[0].1) * t);
        }
        left -= len;
    }
    points.first().copied().unwrap_or((0.0, 0.0))
}

fn place_label(points: &[(f32, f32)], size: (f32, f32), boxes: &[Rect], taken: &[Rect]) -> (f32, f32) {
    if size.0 <= 0.0 {
        return arc_middle(points);
    }
    let mut candidates: Vec<(f32, (f32, f32))> = vec![];
    for w in points.windows(2) {
        let (a, b) = (w[0], w[1]);
        let len = (a.0 - b.0).abs() + (a.1 - b.1).abs();
        let bonus = if (a.1 - b.1).abs() < 0.5 { 80.0 } else { 0.0 };
        let at = |t: f32| (a.0 + (b.0 - a.0) * t, a.1 + (b.1 - a.1) * t);
        candidates.push((len + bonus, at(0.5)));
        if len > 3.0 * size.0.max(60.0) {
            candidates.push((len + bonus - 30.0, at(0.25)));
            candidates.push((len + bonus - 30.0, at(0.75)));
        }
    }
    candidates.push((0.0, arc_middle(points)));
    candidates.sort_by(|a, b| b.0.total_cmp(&a.0));
    // The first spot that covers nothing; failing that, the one that covers least.
    let area = |a: &Rect, b: &Rect| (a.right().min(b.right()) - a.x.max(b.x)).max(0.0) * (a.bottom().min(b.bottom()) - a.y.max(b.y)).max(0.0);
    let mut best: Option<(f32, (f32, f32))> = None;
    for (_, c) in candidates {
        let r = Rect::new(c.0 - size.0 / 2.0 - 4.0, c.1 - size.1 / 2.0 - 4.0, size.0 + 8.0, size.1 + 8.0);
        let covered: f32 = boxes.iter().map(|b| area(b, &r)).sum::<f32>() + 2.0 * taken.iter().map(|t| area(t, &r)).sum::<f32>();
        if covered == 0.0 {
            return c;
        }
        if best.is_none_or(|(b, _)| covered < b) {
            best = Some((covered, c));
        }
    }
    best.map_or_else(|| arc_middle(points), |b| b.1)
}

/// Routes every arrow. The result has one entry per edge, `None` when an end
/// has no box.
pub fn route(rects: &HashMap<String, Rect>, edges: &[EdgeSpec]) -> Vec<Option<Route>> {
    struct Plan {
        a: Rect,
        b: Rect,
        dir: Dir,
    }
    let plans: Vec<Option<Plan>> = edges
        .iter()
        .map(|e| {
            if e.source == e.target {
                return None;
            }
            let (a, b) = (*rects.get(e.source)?, *rects.get(e.target)?);
            Some(Plan { a, b, dir: direction(&a, &b) })
        })
        .collect();

    // Attachment points: arrows that share a side of a box are spread along
    // it, ordered by where they go so they don't cross each other.
    // Per side of a box: (where it goes, edge, end) with end 0 for the source, 1 for the target.
    type Group = Vec<(f32, usize, usize)>;
    let mut groups: HashMap<(&str, Side), Group> = HashMap::new();
    for (i, (e, plan)) in edges.iter().zip(&plans).enumerate() {
        let Some(p) = plan else { continue };
        let across = |r: &Rect, side: Side| if matches!(side, Side::Top | Side::Bottom) { r.cx() } else { r.cy() };
        groups.entry((e.source, p.dir.exit())).or_default().push((across(&p.b, p.dir.exit()), i, 0));
        groups.entry((e.target, p.dir.entry())).or_default().push((across(&p.a, p.dir.entry()), i, 1));
    }
    let mut ports: Vec<[(f32, f32); 2]> = vec![[(0.0, 0.0); 2]; edges.len()];
    let mut sole: Vec<[bool; 2]> = vec![[false; 2]; edges.len()];
    for ((id, side), list) in groups.iter_mut() {
        list.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)).then(a.2.cmp(&b.2)));
        let r = rects[*id];
        let k = list.len();
        for (n, &(_, i, end)) in list.iter().enumerate() {
            ports[i][end] = port(&r, *side, n, k);
            sole[i][end] = k == 1;
        }
    }
    // A single arrow between boxes that overlap sideways runs straight.
    for (i, plan) in plans.iter().enumerate() {
        let Some(p) = plan else { continue };
        if !(sole[i][0] && sole[i][1]) {
            continue;
        }
        match p.dir {
            Dir::Down | Dir::Up => {
                let (lo, hi) = (p.a.x.max(p.b.x) + INSET, p.a.right().min(p.b.right()) - INSET);
                if lo <= hi {
                    let x = ((p.a.cx() + p.b.cx()) / 2.0).clamp(lo, hi);
                    ports[i][0].0 = x;
                    ports[i][1].0 = x;
                }
            }
            Dir::Right | Dir::Left => {
                let (lo, hi) = (p.a.y.max(p.b.y) + INSET, p.a.bottom().min(p.b.bottom()) - INSET);
                if lo <= hi {
                    let y = ((p.a.cy() + p.b.cy()) / 2.0).clamp(lo, hi);
                    ports[i][0].1 = y;
                    ports[i][1].1 = y;
                }
            }
        }
    }

    let mut routes: Vec<Option<Route>> = vec![];
    let mut others: Vec<Vec<Rect>> = vec![];
    for (i, (e, plan)) in edges.iter().zip(&plans).enumerate() {
        let Some(p) = plan else {
            routes.push(None);
            others.push(vec![]);
            continue;
        };
        let absolute: Vec<Rect> = rects
            .iter()
            .filter(|(id, _)| id.as_str() != e.source && id.as_str() != e.target)
            .map(|(_, r)| *r)
            .collect();
        let obstacles: Vec<Rect> = absolute.iter().map(|r| p.dir.rect_to_frame(r)).collect();
        others.push(absolute);
        let path = path_down(p.dir.to_frame(ports[i][0]), p.dir.to_frame(ports[i][1]), &obstacles);
        routes.push(Some(Route { points: path.into_iter().map(|q| p.dir.back(q)).collect(), label: (0.0, 0.0) }));
    }

    let boxes: Vec<Rect> = rects.values().copied().collect();
    spread(&mut routes, &others);

    let mut taken: Vec<Rect> = vec![];
    for (e, route) in edges.iter().zip(routes.iter_mut()) {
        let Some(r) = route else { continue };
        r.label = place_label(&r.points, e.label, &boxes, &taken);
        if e.label.0 > 0.0 {
            taken.push(Rect::new(
                r.label.0 - e.label.0 / 2.0 - 4.0,
                r.label.1 - e.label.1 / 2.0 - 4.0,
                e.label.0 + 8.0,
                e.label.1 + 8.0,
            ));
        }
    }
    routes
}

#[cfg(test)]
mod tests {
    use super::*;

    const W: f32 = 240.0;
    const H: f32 = 120.0;

    fn boxes(list: &[(&str, f32, f32)]) -> HashMap<String, Rect> {
        list.iter().map(|&(id, x, y)| (id.to_string(), Rect::new(x, y, W, H))).collect()
    }

    fn edge<'a>(s: &'a str, t: &'a str) -> EdgeSpec<'a> {
        EdgeSpec { source: s, target: t, label: (0.0, 0.0) }
    }

    fn axis_aligned(r: &Route) -> bool {
        r.points.windows(2).all(|w| (w[0].0 - w[1].0).abs() < 0.01 || (w[0].1 - w[1].1).abs() < 0.01)
    }

    fn crosses(r: &Route, rect: &Rect) -> bool {
        r.points.windows(2).any(|w| rect.crossed_by(w[0], w[1]))
    }

    #[test]
    fn aligned_boxes_get_a_straight_arrow() {
        let rects = boxes(&[("a", 0.0, 0.0), ("b", 0.0, 250.0)]);
        let r = route(&rects, &[edge("a", "b")]).remove(0).unwrap();
        assert_eq!(r.points.len(), 2, "{:?}", r.points);
        assert_eq!(r.points[0].1, H);
        assert_eq!(r.points[1].1, 250.0);
    }

    #[test]
    fn offset_boxes_get_one_elbow_in_the_gap() {
        let rects = boxes(&[("a", 0.0, 0.0), ("b", 600.0, 250.0)]);
        let r = route(&rects, &[edge("a", "b")]).remove(0).unwrap();
        assert!(axis_aligned(&r) && r.points.len() == 4, "{:?}", r.points);
        assert!(r.points[1].1 > H && r.points[1].1 < 250.0);
        // It leaves the bottom of a and enters the top of b.
        assert_eq!(r.points[0].1, H);
        assert_eq!(r.points.last().unwrap().1, 250.0);
    }

    #[test]
    fn a_long_arrow_goes_around_the_box_in_between() {
        let rects = boxes(&[("a", 0.0, 0.0), ("m", 0.0, 250.0), ("c", 0.0, 500.0)]);
        let r = route(&rects, &[edge("a", "c")]).remove(0).unwrap();
        assert!(axis_aligned(&r), "{:?}", r.points);
        assert!(!crosses(&r, &rects["m"]), "{:?}", r.points);
    }

    #[test]
    fn arrows_going_up_enter_the_bottom() {
        let rects = boxes(&[("a", 0.0, 250.0), ("b", 0.0, 0.0)]);
        let r = route(&rects, &[edge("a", "b")]).remove(0).unwrap();
        assert_eq!(r.points[0].1, 250.0);
        assert_eq!(r.points.last().unwrap().1, H);
    }

    #[test]
    fn neighbours_in_a_row_join_side_to_side() {
        let rects = boxes(&[("a", 0.0, 0.0), ("b", 400.0, 0.0)]);
        let r = route(&rects, &[edge("a", "b")]).remove(0).unwrap();
        assert_eq!(r.points[0].0, W);
        assert_eq!(r.points.last().unwrap().0, 400.0);
    }

    #[test]
    fn a_box_between_in_a_row_is_gone_around() {
        let rects = boxes(&[("a", 0.0, 0.0), ("m", 400.0, 0.0), ("c", 800.0, 0.0)]);
        let r = route(&rects, &[edge("a", "c")]).remove(0).unwrap();
        assert!(axis_aligned(&r) && !crosses(&r, &rects["m"]), "{:?}", r.points);
    }

    #[test]
    fn arrows_leaving_one_side_start_at_different_points() {
        let rects = boxes(&[("a", 300.0, 0.0), ("b", 0.0, 250.0), ("c", 600.0, 250.0)]);
        let rs = route(&rects, &[edge("a", "b"), edge("a", "c")]);
        let (x1, x2) = (rs[0].as_ref().unwrap().points[0].0, rs[1].as_ref().unwrap().points[0].0);
        assert!((x1 - x2).abs() > 20.0);
        // The one going left starts left of the one going right, so they don't cross.
        assert!(x1 < x2);
    }

    #[test]
    fn arrows_that_would_share_a_channel_are_moved_apart() {
        let rects = boxes(&[("a", 0.0, 0.0), ("b", 300.0, 0.0), ("c", 0.0, 250.0), ("d", 300.0, 250.0)]);
        let rs = route(&rects, &[edge("a", "d"), edge("b", "c")]);
        let channel = |r: &Route| r.points[1].1;
        let (r1, r2) = (rs[0].as_ref().unwrap(), rs[1].as_ref().unwrap());
        assert!((channel(r1) - channel(r2)).abs() >= LANE - 1.0, "{:?} {:?}", r1.points, r2.points);
    }

    #[test]
    fn two_way_arrows_do_not_lie_on_top_of_each_other() {
        let rects = boxes(&[("a", 0.0, 0.0), ("b", 0.0, 250.0)]);
        let rs = route(&rects, &[edge("a", "b"), edge("b", "a")]);
        let (r1, r2) = (rs[0].as_ref().unwrap(), rs[1].as_ref().unwrap());
        assert_ne!(r1.points[0].0, r2.points.last().unwrap().0, "{:?} {:?}", r1.points, r2.points);
        assert!(axis_aligned(r1) && axis_aligned(r2));
    }

    #[test]
    fn labels_cover_neither_boxes_nor_each_other() {
        let rects = boxes(&[("a", 0.0, 0.0), ("b", 0.0, 250.0), ("c", 700.0, 250.0)]);
        let edges = [
            EdgeSpec { source: "a", target: "b", label: (120.0, 30.0) },
            EdgeSpec { source: "a", target: "c", label: (120.0, 30.0) },
            EdgeSpec { source: "b", target: "c", label: (120.0, 30.0) },
        ];
        let rs = route(&rects, &edges);
        let labels: Vec<Rect> = rs
            .iter()
            .map(|r| r.as_ref().unwrap().label)
            .map(|c| Rect::new(c.0 - 60.0, c.1 - 15.0, 120.0, 30.0))
            .collect();
        for (i, l) in labels.iter().enumerate() {
            assert!(rects.values().all(|b| !b.overlaps(l)), "label {i} covers a box");
            for o in &labels[i + 1..] {
                assert!(!l.overlaps(o), "labels overlap");
            }
        }
    }

    #[test]
    fn unknown_boxes_and_self_loops_have_no_route() {
        let rects = boxes(&[("a", 0.0, 0.0)]);
        let rs = route(&rects, &[edge("a", "x"), edge("a", "a")]);
        assert!(rs.iter().all(Option::is_none));
    }
}
