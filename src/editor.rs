//! The editor window: palette and model tree on the left, the diagram canvas
//! in the middle, the inspector on the right.

use std::{cell::Cell, collections::HashMap, path::PathBuf, rc::Rc, sync::Arc, time::{Duration, Instant, SystemTime}};

use gpui::{
    AnyElement, App, BoxShadow, Image, ImageFormat, img, ClickEvent, Context, Div, Entity, FocusHandle, FontWeight,
    MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, PathBuilder, PathPromptOptions,
    Pixels, ScrollDelta, ScrollEvent, SharedString, Stateful, Subscription, Window, actions,
    ClipboardItem, HighlightStyle, ScrollHandle, StyledText, canvas, deferred, div, fill, hsla, point, prelude::*, px, size,
};

use c4_core::{
    dsl,
    icons::IconIndex,
    mermaid,
    ops,
    model::{Diagram, Element, Kind, NODE_H, NODE_W, Pos, Shape, Workspace, box_exit, distance_to_segment},
    route::{self, EdgeSpec, Rect},
};
use crate::{
    palette,
    scripting::{self, Host, HostSelection, RunScript, Scripting},
    shortcuts::{self, Entry},
    text_input::{InputChanged, TextInput},
    theme::*,
};

actions!(
    c4,
    [
        Undo,
        Redo,
        Save,
        SaveAs,
        Open,
        NewWorkspace,
        ExportDsl,
        CopyMermaid,
        AutoLayout,
        ToggleArrowStyle,
        DeleteSelection,
        Rename,
        Cancel,
        Commit,
        FitView,
        ZoomIn,
        ZoomOut,
        ResetZoom,
        SelectNext,
        SelectPrevious,
        OpenSelected,
        GoUp,
        GoToLandscape,
        AddItem1,
        AddItem2,
        AddItem3,
        AddItem4,
        NudgeLeft,
        NudgeRight,
        NudgeUp,
        NudgeDown,
        NudgeLeftFar,
        NudgeRightFar,
        NudgeUpFar,
        NudgeDownFar,
        ShowShortcuts,
        ShowErrors,
        CommandPalette,
        OpenConfig,
        ReloadConfig,
        Quit,
    ]
);

const SIDEBAR_W: f32 = 248.0;
/// Arrow keys move a box by one grid step; with Shift, by five.
const NUDGE: f32 = 10.0;
const NUDGE_FAR: f32 = 50.0;

fn undo_key(cx: &App) -> String {
    shortcuts::display_for(&Undo, cx).unwrap_or_default()
}

/// A small key cap, like the ones printed on keyboards.
fn key_hint(binding: &str) -> Div {
    key_hint_text(&shortcuts::display(binding))
}

fn key_hint_text(text: &str) -> Div {
    div()
        .flex_none()
        .px(px(6.0))
        .py(px(1.0))
        .rounded(px(5.0))
        .border_1()
        .border_color(rgb_of(BORDER_STRONG))
        .bg(rgb_of(FIELD))
        .text_size(px(11.0))
        .text_color(rgb_of(TEXT_MUTED))
        .whitespace_nowrap()
        .child(text.to_string())
}

fn section_label_owned(text: String) -> Div {
    div()
        .text_size(px(10.5))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(rgb_of(TEXT_FAINT))
        .child(text)
}
const INSPECTOR_W: f32 = 312.0;
const TOPBAR_H: f32 = 52.0;
const HEAD: f32 = 46.0; // how far a person's head rises above the body
const CAP: f32 = 16.0; // height of a database cylinder's top ellipse (half)

#[derive(Clone, Debug, PartialEq)]
enum Selection {
    None,
    Element(String),
    Relationship(String),
}

enum Drag {
    None,
    Pan { start: (f32, f32), pan0: (f32, f32) },
    Move { id: String, grab: (f32, f32), pushed: bool },
    Connect { source: String, at: (f32, f32) },
}

#[derive(Clone, Copy)]
enum Field {
    Name,
    Description,
    Technology,
}

pub struct Editor {
    ws: Workspace,
    path: Option<PathBuf>,
    dirty: bool,
    focus: Option<String>,
    selection: Selection,
    pan: (f32, f32),
    zoom: f32,
    drag: Drag,
    hover: Option<String>,
    origin: Rc<Cell<(f32, f32)>>,
    undo: Vec<Workspace>,
    redo: Vec<Workspace>,
    name_input: Entity<TextInput>,
    desc_input: Entity<TextInput>,
    tech_input: Entity<TextInput>,
    text_snapshot_taken: bool,
    canvas_focus: FocusHandle,
    toast: Option<(Level, SharedString)>,
    toast_gen: usize,
    /// Errors and warnings so far, oldest first, for the errors menu.
    notices: Vec<Notice>,
    /// Errors since the errors menu was last opened.
    unread_errors: usize,
    errors_open: bool,
    needs_fit: bool,
    /// Arrows drawn as straight lines instead of routed elbows.
    straight_arrows: bool,
    icons: IconIndex,
    logo: Arc<Image>,
    icon_cache: HashMap<String, Option<Arc<Image>>>,
    icon_search: Entity<TextInput>,
    /// Modification time of the file as we last read or wrote it, so
    /// changes made by someone else (such as the `c4` CLI) can be picked up.
    disk_mtime: Option<SystemTime>,
    warned_mtime: Option<SystemTime>,
    /// Index of the open menu in the in-window menu bar (not used on macOS).
    open_menu: Option<usize>,
    /// Set when a click outside closed a menu, so the same click landing on
    /// that menu's title doesn't open it straight back up.
    menu_closed_by: Option<(usize, gpui::Point<Pixels>)>,
    shortcuts_open: bool,
    /// The command palette (Cmd/Ctrl+Shift+P).
    palette_open: bool,
    palette_input: Entity<TextInput>,
    palette_selected: usize,
    palette_scroll: ScrollHandle,
    /// Labels of recently run palette commands, newest first.
    palette_recent: Vec<String>,
    /// The element arrow keys are moving, so a run of nudges is one undo step.
    nudging: Option<String>,
    /// The user's init.lua.
    scripting: Option<Scripting>,
    _subs: Vec<Subscription>,
}

impl Editor {
    pub fn new(ws: Workspace, path: Option<PathBuf>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let name_input = cx.new(|cx| TextInput::new("Name", cx));
        let desc_input = cx.new(|cx| TextInput::new("What it does", cx));
        let tech_input = cx.new(|cx| TextInput::new("e.g. Rust, PostgreSQL", cx));
        let icon_search = cx.new(|cx| TextInput::new("Search icons", cx));
        let palette_input = cx.new(|cx| TextInput::new("Type a command", cx));
        let subs = vec![
            cx.subscribe(&palette_input, |this, _, _: &InputChanged, cx| {
                this.palette_selected = 0;
                this.palette_scroll.set_offset(point(px(0.0), px(0.0)));
                cx.notify();
            }),
            cx.subscribe(&icon_search, |_, _, _: &InputChanged, cx| cx.notify()),
            cx.subscribe(&name_input, |this, _, _: &InputChanged, cx| this.input_changed(Field::Name, cx)),
            cx.subscribe(&desc_input, |this, _, _: &InputChanged, cx| {
                this.input_changed(Field::Description, cx)
            }),
            cx.subscribe(&tech_input, |this, _, _: &InputChanged, cx| {
                this.input_changed(Field::Technology, cx)
            }),
        ];
        let canvas_focus = cx.focus_handle();
        window.focus(&canvas_focus, cx);
        let mut this = Self {
            ws,
            path,
            dirty: false,
            focus: None,
            selection: Selection::None,
            pan: (0.0, 0.0),
            zoom: 1.0,
            drag: Drag::None,
            hover: None,
            origin: Rc::new(Cell::new((SIDEBAR_W, TOPBAR_H))),
            undo: vec![],
            redo: vec![],
            name_input,
            desc_input,
            tech_input,
            text_snapshot_taken: false,
            canvas_focus,
            toast: None,
            toast_gen: 0,
            notices: vec![],
            unread_errors: 0,
            errors_open: false,
            needs_fit: true,
            straight_arrows: false,
            icons: IconIndex::load(None),
            logo: Arc::new(Image::from_bytes(
                ImageFormat::Svg,
                include_bytes!("../assets/icon/c4studio-small.svg").to_vec(),
            )),
            icon_cache: HashMap::new(),
            icon_search,
            disk_mtime: None,
            warned_mtime: None,
            open_menu: None,
            menu_closed_by: None,
            shortcuts_open: false,
            palette_open: false,
            palette_input,
            palette_selected: 0,
            palette_scroll: ScrollHandle::new(),
            palette_recent: vec![],
            nudging: None,
            scripting: None,
            _subs: subs,
        };
        this.watch_file(cx);
        this.sync_inputs(cx);
        this.load_config(false, cx);
        this
    }

    // ----- model plumbing -------------------------------------------------

    fn diagram(&self) -> Diagram {
        self.ws.diagram(self.focus.as_deref())
    }

    fn push_undo(&mut self) {
        self.undo.push(self.ws.clone());
        if self.undo.len() > 200 {
            self.undo.remove(0);
        }
        self.redo.clear();
        self.dirty = true;
    }

    fn restore(&mut self, ws: Workspace, cx: &mut Context<Self>) {
        self.ws = ws;
        if let Some(f) = &self.focus
            && self.ws.element(f).is_none()
        {
            self.focus = None;
            self.needs_fit = true;
        }
        let valid = match &self.selection {
            Selection::Element(id) => self.ws.element(id).is_some(),
            Selection::Relationship(id) => self.ws.relationship(id).is_some(),
            Selection::None => true,
        };
        if !valid {
            self.selection = Selection::None;
        }
        self.dirty = true;
        self.text_snapshot_taken = false;
        self.sync_inputs(cx);
        cx.notify();
    }

    fn undo(&mut self, _: &Undo, _: &mut Window, cx: &mut Context<Self>) {
        if let Some(prev) = self.undo.pop() {
            let current = std::mem::replace(&mut self.ws, prev.clone());
            self.redo.push(current);
            self.restore(prev, cx);
        }
    }

    fn redo(&mut self, _: &Redo, _: &mut Window, cx: &mut Context<Self>) {
        if let Some(next) = self.redo.pop() {
            self.undo.push(self.ws.clone());
            self.restore(next, cx);
        }
    }

    fn select(&mut self, sel: Selection, cx: &mut Context<Self>) {
        if sel != self.selection {
            self.selection = sel;
            self.nudging = None;
            self.text_snapshot_taken = false;
            self.sync_inputs(cx);
        }
        cx.notify();
    }

    /// Loads the selected item's text into the inspector fields.
    fn sync_inputs(&mut self, cx: &mut Context<Self>) {
        let (name, desc, tech, desc_ph) = match &self.selection {
            Selection::Element(id) => match self.ws.element(id) {
                Some(e) => (e.name.clone(), e.description.clone(), e.technology.clone(), "What it does"),
                None => Default::default(),
            },
            Selection::Relationship(id) => match self.ws.relationship(id) {
                Some(r) => (String::new(), r.description.clone(), r.technology.clone(), "e.g. Reads orders from"),
                None => Default::default(),
            },
            Selection::None => (
                self.ws.name.clone(),
                self.ws.description.clone(),
                String::new(),
                "What this workspace describes",
            ),
        };
        self.name_input.update(cx, |i, cx| i.set_content(&name, cx));
        self.desc_input.update(cx, |i, cx| {
            i.set_placeholder(desc_ph);
            i.set_content(&desc, cx)
        });
        self.tech_input.update(cx, |i, cx| i.set_content(&tech, cx));
    }

    fn input_changed(&mut self, field: Field, cx: &mut Context<Self>) {
        if !self.text_snapshot_taken {
            self.push_undo();
            self.text_snapshot_taken = true;
        }
        let text = match field {
            Field::Name => self.name_input.read(cx).content.to_string(),
            Field::Description => self.desc_input.read(cx).content.to_string(),
            Field::Technology => self.tech_input.read(cx).content.to_string(),
        };
        match self.selection.clone() {
            Selection::Element(id) => {
                if let Some(e) = self.ws.element_mut(&id) {
                    match field {
                        Field::Name => e.name = text,
                        Field::Description => e.description = text,
                        Field::Technology => e.technology = text,
                    }
                }
            }
            Selection::Relationship(id) => {
                if let Some(r) = self.ws.relationship_mut(&id) {
                    match field {
                        Field::Description => r.description = text,
                        Field::Technology => r.technology = text,
                        Field::Name => {}
                    }
                }
            }
            Selection::None => match field {
                Field::Name => self.ws.name = text,
                Field::Description => self.ws.description = text,
                Field::Technology => {}
            },
        }
        self.dirty = true;
        cx.notify();
    }

    fn navigate(&mut self, focus: Option<String>, cx: &mut Context<Self>) {
        if focus != self.focus {
            self.focus = focus;
            self.needs_fit = true;
            self.hover = None;
            self.drag = Drag::None;
            self.update_menus(cx);
        }
        self.select(Selection::None, cx);
    }

    /// What the palette (and the Add menu, keys 1-4) can add on this diagram.
    fn palette(&self) -> Vec<(Kind, bool, Shape, &'static str, &'static str)> {
        match self.focus.as_ref().and_then(|f| self.ws.element(f)).map(|e| e.kind) {
            None => vec![
                (Kind::Person, false, Shape::Box, "Person", "A user or role"),
                (Kind::SoftwareSystem, false, Shape::Box, "Software System", "Something you build"),
                (Kind::SoftwareSystem, true, Shape::Box, "External System", "A system you rely on"),
                (Kind::Person, true, Shape::Box, "External Person", "Someone outside the org"),
            ],
            Some(Kind::SoftwareSystem) => vec![
                (Kind::Container, false, Shape::Box, "Container", "App, service or function"),
                (Kind::Container, false, Shape::Database, "Database", "A data store"),
                (Kind::Person, false, Shape::Box, "Person", "A user or role"),
                (Kind::SoftwareSystem, true, Shape::Box, "External System", "A system you rely on"),
            ],
            Some(Kind::Container) => vec![
                (Kind::Component, false, Shape::Box, "Component", "A module inside it"),
                (Kind::Person, false, Shape::Box, "Person", "A user or role"),
                (Kind::SoftwareSystem, true, Shape::Box, "External System", "A system you rely on"),
            ],
            Some(_) => vec![
                (Kind::Code, false, Shape::Box, "Code", "A class, interface or function"),
            ],
        }
    }

    fn add_labels(&self) -> Vec<&'static str> {
        self.palette().iter().map(|p| p.3).collect()
    }

    fn update_menus(&self, cx: &mut Context<Self>) {
        if shortcuts::MAC {
            shortcuts::set_menus(cx, &self.add_labels());
        }
    }

    /// Shows the diagram an element appears in, with the element selected.
    fn reveal(&mut self, id: &str, cx: &mut Context<Self>) {
        let parent = self.ws.element(id).and_then(|e| e.parent.clone());
        self.navigate(parent, cx);
        self.select(Selection::Element(id.to_string()), cx);
    }

    fn add_element(&mut self, kind: Kind, external: bool, shape: Shape, window: &mut Window, cx: &mut Context<Self>) {
        self.push_undo();
        let parent = match kind {
            Kind::Container | Kind::Component | Kind::Code => self.focus.clone(),
            _ => None,
        };
        let name = match (kind, external, shape) {
            (_, _, Shape::Database) => "New Database".to_string(),
            (Kind::SoftwareSystem, true, _) => "External System".to_string(),
            (Kind::Person, true, _) => "External Person".to_string(),
            _ => format!("New {}", kind.label()),
        };
        let id = self.ws.add_element(kind, &name, parent.as_deref());
        if let Some(e) = self.ws.element_mut(&id) {
            e.external = external;
            e.shape = shape;
        }
        // Drop it near the middle of what's on screen, in a free spot.
        let d = self.diagram();
        let (cw, ch) = self.canvas_size(window);
        let c = self.to_world((cw / 2.0, ch / 2.0));
        let occupied: Vec<Pos> = d
            .nodes
            .iter()
            .filter(|n| **n != id)
            .filter_map(|n| self.ws.position(self.focus.as_deref(), n))
            .collect();
        let free = |p: &Pos| {
            occupied
                .iter()
                .all(|o| (o.x - p.x).abs() >= NODE_W + 20.0 || (o.y - p.y).abs() >= NODE_H + 40.0)
        };
        // Inner elements go beside their siblings, so the boundary drawn
        // around them doesn't swallow the surrounding context.
        let siblings: Vec<Pos> = d
            .nodes
            .iter()
            .filter(|n| **n != id && d.inner.contains(*n))
            .filter_map(|n| self.ws.position(self.focus.as_deref(), n))
            .collect();
        if parent.is_some() && !siblings.is_empty() {
            let x0 = siblings.iter().map(|p| p.x).fold(f32::MAX, f32::min);
            let y0 = siblings.iter().map(|p| p.y).fold(f32::MAX, f32::min);
            let x1 = siblings.iter().map(|p| p.x).fold(f32::MIN, f32::max);
            let y1 = siblings.iter().map(|p| p.y).fold(f32::MIN, f32::max);
            let (sx, sy) = (NODE_W + 60.0, NODE_H + 80.0);
            let rows = ((y1 - y0) / sy).round() as i32 + 1;
            let cols = ((x1 - x0) / sx).round() as i32 + 1;
            // Fill gaps first, then a new column to the right, then a new row.
            let candidates = (0..rows)
                .flat_map(|r| (0..=cols).map(move |c| (c, r)))
                .chain((0..=cols).map(|c| (c, rows)));
            for (c, r) in candidates {
                let p = Pos::new(x0 + c as f32 * sx, y0 + r as f32 * sy);
                if free(&p) {
                    self.ws.set_position(self.focus.as_deref(), &id, p);
                    self.select(Selection::Element(id), cx);
                    self.name_input.update(cx, |i, cx| i.focus_and_select(window, cx));
                    return;
                }
            }
        }
        let mut pos = Pos::new(snap(c.0 - NODE_W / 2.0), snap(c.1 - NODE_H / 2.0));
        'search: for ring in 0..8 {
            for (dx, dy) in [(0, 0), (1, 0), (0, 1), (-1, 0), (0, -1), (1, 1), (-1, 1), (1, -1), (-1, -1)] {
                let p = Pos::new(
                    pos.x + (dx * ring) as f32 * (NODE_W + 40.0),
                    pos.y + (dy * ring) as f32 * (NODE_H + 60.0),
                );
                if occupied
                    .iter()
                    .all(|o| (o.x - p.x).abs() >= NODE_W + 20.0 || (o.y - p.y).abs() >= NODE_H + 40.0)
                {
                    pos = p;
                    break 'search;
                }
            }
        }
        self.ws.set_position(self.focus.as_deref(), &id, pos);
        self.select(Selection::Element(id), cx);
        self.name_input.update(cx, |i, cx| i.focus_and_select(window, cx));
    }

    fn delete_selection(&mut self, _: &DeleteSelection, _: &mut Window, cx: &mut Context<Self>) {
        match self.selection.clone() {
            Selection::Element(id) => {
                let name = self.ws.name_of(&id);
                let nested = self.ws.child_count(&id);
                self.push_undo();
                self.ws.remove_element(&id);
                self.select(Selection::None, cx);
                let extra = if nested > 0 { " and everything inside it" } else { "" };
                self.show_toast(format!("Deleted {name}{extra}. Undo with {}.", undo_key(cx)), cx);
            }
            Selection::Relationship(id) => {
                self.push_undo();
                self.ws.remove_relationship(&id);
                self.select(Selection::None, cx);
                self.show_toast(format!("Deleted relationship. Undo with {}.", undo_key(cx)), cx);
            }
            Selection::None => {}
        }
    }

    fn cancel(&mut self, _: &Cancel, window: &mut Window, cx: &mut Context<Self>) {
        if self.open_menu.is_some() || self.shortcuts_open || self.errors_open {
            self.open_menu = None;
            self.shortcuts_open = false;
            self.errors_open = false;
        } else if !self.canvas_focus.is_focused(window) {
            window.focus(&self.canvas_focus, cx);
        } else if !matches!(self.drag, Drag::None) {
            self.drag = Drag::None;
        } else if self.selection != Selection::None {
            self.select(Selection::None, cx);
        } else if let Some(f) = self.focus.clone() {
            let parent = self.ws.element(&f).and_then(|e| e.parent.clone());
            self.navigate(parent, cx);
            self.select(Selection::Element(f), cx);
        }
        cx.notify();
    }

    fn commit(&mut self, _: &Commit, window: &mut Window, cx: &mut Context<Self>) {
        window.focus(&self.canvas_focus, cx);
        cx.notify();
    }

    fn show_toast(&mut self, msg: impl Into<SharedString>, cx: &mut Context<Self>) {
        self.notify_level(Level::Info, msg.into(), cx);
    }

    /// Shows a warning and keeps it in the errors menu.
    fn show_warning(&mut self, msg: impl Into<SharedString>, cx: &mut Context<Self>) {
        self.notify_level(Level::Warning, msg.into(), cx);
    }

    /// Shows an error and keeps it in the errors menu.
    fn show_error(&mut self, msg: impl Into<SharedString>, cx: &mut Context<Self>) {
        self.notify_level(Level::Error, msg.into(), cx);
    }

    fn notify_level(&mut self, level: Level, msg: SharedString, cx: &mut Context<Self>) {
        if level != Level::Info {
            match level {
                Level::Error => log::error!("{msg}"),
                _ => log::warn!("{msg}"),
            }
            // The same message again (a config saved twice with the same typo) counts up.
            match self.notices.last_mut() {
                Some(last) if last.text == msg && last.level == level => {
                    last.count += 1;
                    last.at = Instant::now();
                }
                _ => self.notices.push(Notice { level, text: msg.clone(), at: Instant::now(), count: 1 }),
            }
            if self.notices.len() > MAX_NOTICES {
                self.notices.remove(0);
            }
            if level == Level::Error && !self.errors_open {
                self.unread_errors += 1;
            }
        }
        self.toast_gen += 1;
        let generation = self.toast_gen;
        self.toast = Some((level, msg));
        let shown_for = match level {
            Level::Info => 2800,
            Level::Warning => 5000,
            Level::Error => 8000,
        };
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(Duration::from_millis(shown_for)).await;
            this.update(cx, |this, cx| {
                if this.toast_gen == generation {
                    this.toast = None;
                    cx.notify();
                }
            })
            .ok();
        })
        .detach();
        cx.notify();
    }

    // ----- files ----------------------------------------------------------

    fn start_dir(&self) -> PathBuf {
        self.path
            .as_ref()
            .and_then(|p| p.parent().map(|p| p.to_path_buf()))
            .or_else(dirs::document_dir)
            .or_else(dirs::home_dir)
            .unwrap_or_else(|| PathBuf::from("."))
    }

    fn file_stem(&self) -> String {
        let s: String = self
            .ws
            .name
            .chars()
            .map(|c| if c.is_alphanumeric() || c == '-' || c == '_' { c } else { ' ' })
            .collect();
        let s = s.split_whitespace().collect::<Vec<_>>().join("-");
        if s.is_empty() { "workspace".into() } else { s }
    }

    /// Where to write when there's no file picker: the usual folder, with
    /// a number added rather than overwriting an existing file.
    fn fallback_path(&self, name: &str) -> PathBuf {
        let dir = self.start_dir();
        let (stem, ext) = name.split_once('.').unwrap_or((name, ""));
        let mut path = dir.join(name);
        let mut n = 2;
        while path.exists() {
            path = dir.join(format!("{stem}-{n}.{ext}"));
            n += 1;
        }
        path
    }

    fn save(&mut self, _: &Save, window: &mut Window, cx: &mut Context<Self>) {
        match self.path.clone() {
            Some(path) => self.write_to(path, cx),
            None => self.save_as(&SaveAs, window, cx),
        }
    }

    fn save_as(&mut self, _: &SaveAs, _: &mut Window, cx: &mut Context<Self>) {
        let name = format!("{}.c4.json", self.file_stem());
        let fallback = self.fallback_path(&name);
        let rx = cx.prompt_for_new_path(&self.start_dir(), Some(&name));
        cx.spawn(async move |this, cx| {
            match rx.await {
                Ok(Ok(Some(path))) => {
                    this.update(cx, |this, cx| this.write_to(path, cx)).ok();
                }
                Ok(Ok(None)) => {} // cancelled
                // No file picker (e.g. WSL without a desktop portal): save
                // next to the other files instead of doing nothing.
                _ => {
                    this.update(cx, |this, cx| this.write_to(fallback, cx)).ok();
                }
            }
        })
        .detach();
    }

    fn write_to(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        match ops::save(&path, &self.ws) {
            Ok(()) => {
                let shown = path.display().to_string();
                self.disk_mtime = mtime(&path);
                if self.path.as_ref() != Some(&path) {
                    self.icons = IconIndex::load(Some(&path));
                }
                self.path = Some(path.clone());
                self.dirty = false;
                self.show_toast(format!("Saved to {shown}"), cx);
                self.run_hooks("save", Some(path), cx);
            }
            Err(err) => self.show_error(format!("Couldn't save: {err}"), cx),
        }
    }

    fn open(&mut self, _: &Open, _: &mut Window, cx: &mut Context<Self>) {
        let rx = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some("Open workspace".into()),
        });
        cx.spawn(async move |this, cx| {
            match rx.await {
                Ok(Ok(Some(paths))) => {
                    if let Some(path) = paths.into_iter().next() {
                        this.update(cx, |this, cx| this.load_from(path, cx)).ok();
                    }
                }
                Ok(Ok(None)) => {}
                _ => {
                    this.update(cx, |this, cx| {
                        this.show_warning(
                            "No file dialog is available here. Start C4 Studio with a file instead: c4studio path/to/model.c4.json",
                            cx,
                        )
                    })
                    .ok();
                }
            }
        })
        .detach();
    }

    pub fn load_from(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        let stamp = mtime(&path);
        match ops::load(&path) {
            Ok(ws) => {
                self.push_undo();
                self.ws = ws;
                self.icons = IconIndex::load(Some(&path));
                self.disk_mtime = stamp;
                self.path = Some(path.clone());
                self.dirty = false;
                self.navigate(None, cx);
                self.sync_inputs(cx);
                self.needs_fit = true;
                self.run_hooks("open", Some(path), cx);
            }
            Err(err) => self.show_error(format!("Couldn't open that file: {err}"), cx),
        }
    }

    fn new_workspace(&mut self, _: &NewWorkspace, _: &mut Window, cx: &mut Context<Self>) {
        self.push_undo();
        self.ws = Workspace::new("Untitled workspace");
        self.path = None;
        self.navigate(None, cx);
        self.sync_inputs(cx);
        self.show_toast(format!("New workspace. Undo with {} to get the old one back.", undo_key(cx)), cx);
    }

    fn export_dsl(&mut self, _: &ExportDsl, _: &mut Window, cx: &mut Context<Self>) {
        let text = dsl::to_structurizr_dsl(&self.ws);
        let name = format!("{}.dsl", self.file_stem());
        let fallback = self.fallback_path(&name);
        let rx = cx.prompt_for_new_path(&self.start_dir(), Some(&name));
        cx.spawn(async move |this, cx| {
            let path = match rx.await {
                Ok(Ok(Some(path))) => path,
                Ok(Ok(None)) => return,
                _ => fallback,
            };
            let res = std::fs::write(&path, text);
            this.update(cx, |this, cx| match res {
                Ok(()) => this.show_toast(format!("Exported Structurizr DSL to {}", path.display()), cx),
                Err(err) => this.show_error(format!("Couldn't export: {err}"), cx),
            })
            .ok();
        })
        .detach();
    }

    // ----- scripting (init.lua) -------------------------------------------

    /// (Re)loads init.lua and applies its key bindings and commands.
    fn load_config(&mut self, announce: bool, cx: &mut Context<Self>) {
        let loaded = Scripting::load();
        let path = loaded.scripting.path().display().to_string();
        cx.set_global(loaded.custom);
        shortcuts::bind_keys(cx);
        self.scripting = Some(loaded.scripting);
        self.update_menus(cx);
        if let Some(err) = loaded.error {
            let err = if err.starts_with("init.lua") { err } else { format!("init.lua: {err}") };
            self.show_error(err, cx);
        } else if let Some(last) = loaded.notices.last() {
            self.show_toast(last.clone(), cx);
        } else if announce {
            self.show_toast(format!("Reloaded {path}"), cx);
        }
        cx.notify();
    }

    fn reload_config(&mut self, _: &ReloadConfig, _: &mut Window, cx: &mut Context<Self>) {
        self.load_config(true, cx);
    }

    /// Opens init.lua in the system's editor, creating a starter file first.
    fn open_config(&mut self, _: &OpenConfig, _: &mut Window, cx: &mut Context<Self>) {
        let path = scripting::config_path();
        if !path.exists() {
            let created = path
                .parent()
                .map_or(Ok(()), std::fs::create_dir_all)
                .and_then(|_| std::fs::write(&path, scripting::STARTER_CONFIG));
            if let Err(err) = created {
                self.show_error(format!("Couldn't create {}: {err}", path.display()), cx);
                return;
            }
        }
        cx.open_with_system(&path);
        self.show_toast(format!("Opened {}. Changes apply when you save it.", path.display()), cx);
    }

    fn host(&self) -> Host {
        let selection = match &self.selection {
            Selection::None => HostSelection::None,
            Selection::Element(id) => HostSelection::Element(id.clone()),
            Selection::Relationship(id) => HostSelection::Relationship(id.clone()),
        };
        Host::new(self.ws.clone(), self.focus.clone(), selection, self.path.clone())
    }

    fn run_script(&mut self, action: &RunScript, _: &mut Window, cx: &mut Context<Self>) {
        let Some(scripting) = &self.scripting else { return };
        let result = scripting.run_script(action.id, self.host());
        self.apply_host(result, cx);
    }

    fn run_hooks(&mut self, event: &str, path: Option<PathBuf>, cx: &mut Context<Self>) {
        let Some(scripting) = self.scripting.as_ref().filter(|s| s.has_hooks(event)) else { return };
        let arg = path.map(|p| p.display().to_string());
        let result = scripting.run_hooks(event, arg, self.host());
        self.apply_host(result, cx);
    }

    /// Takes over what a script did: one undo step for its edits, then its
    /// navigation, selection and messages. A failed script changes nothing.
    fn apply_host(&mut self, result: Result<Host, String>, cx: &mut Context<Self>) {
        let host = match result {
            Ok(host) => host,
            Err(err) => {
                self.show_error(format!("Script error: {err}"), cx);
                return;
            }
        };
        if host.ws != self.ws {
            self.push_undo();
            self.ws = host.ws;
            let valid = match &self.selection {
                Selection::Element(id) => self.ws.element(id).is_some(),
                Selection::Relationship(id) => self.ws.relationship(id).is_some(),
                Selection::None => true,
            };
            if !valid {
                self.selection = Selection::None;
            }
            if self.focus.as_ref().is_some_and(|f| self.ws.element(f).is_none()) {
                self.focus = None;
                self.needs_fit = true;
            }
            self.text_snapshot_taken = false;
            self.sync_inputs(cx);
        }
        if let Some(focus) = host.navigate {
            self.navigate(focus, cx);
        }
        if let Some(sel) = host.select {
            let sel = match sel {
                HostSelection::None => Selection::None,
                HostSelection::Element(id) => {
                    // Show the diagram the element is on.
                    let parent = self.ws.element(&id).and_then(|e| e.parent.clone());
                    if parent != self.focus && !self.ws.diagram(self.focus.as_deref()).nodes.contains(&id) {
                        self.navigate(parent, cx);
                    }
                    Selection::Element(id)
                }
                HostSelection::Relationship(id) => Selection::Relationship(id),
            };
            self.select(sel, cx);
        }
        if let Some(msg) = host.notices.last() {
            self.show_toast(msg.clone(), cx);
        }
        cx.notify();
    }

    // ----- live reload ----------------------------------------------------

    /// Polls the open file and reloads it when another program (such as an
    /// agent using the `c4` CLI) changes it.
    fn watch_file(&mut self, cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
            let mut tick = 0u32;
            loop {
                cx.background_executor().timer(Duration::from_millis(700)).await;
                tick += 1;
                let alive = this.update(cx, |this, cx| {
                    this.check_disk(cx);
                    if this.scripting.as_ref().is_some_and(|s| s.changed_on_disk()) {
                        this.load_config(true, cx);
                    }
                    if tick % 12 == 0 {
                        this.refresh_icons(cx);
                    }
                });
                if alive.is_err() {
                    break;
                }
            }
        })
        .detach();
    }

    fn check_disk(&mut self, cx: &mut Context<Self>) {
        let Some(path) = self.path.clone() else { return };
        let Some(stamp) = mtime(&path) else { return };
        if Some(stamp) == self.disk_mtime {
            return;
        }
        if self.dirty {
            if self.warned_mtime != Some(stamp) {
                self.warned_mtime = Some(stamp);
                self.show_warning(
                    "The file was changed by another program. Save to keep your version, or Open it again to load theirs.",
                    cx,
                );
            }
            return;
        }
        // A half-written file just fails to parse; try again next tick.
        let Ok(ws) = ops::load(&path) else { return };
        self.disk_mtime = Some(stamp);
        if ws == self.ws {
            return;
        }
        self.undo.push(std::mem::replace(&mut self.ws, ws));
        self.redo.clear();
        if let Some(f) = &self.focus
            && self.ws.element(f).is_none()
        {
            self.focus = None;
            self.needs_fit = true;
        }
        let keep = match &self.selection {
            Selection::Element(id) => self.ws.element(id).is_some(),
            Selection::Relationship(id) => self.ws.relationship(id).is_some(),
            Selection::None => true,
        };
        if !keep {
            self.selection = Selection::None;
        }
        self.text_snapshot_taken = false;
        self.sync_inputs(cx);
        self.refresh_icons(cx);
        cx.notify();
    }

    fn refresh_icons(&mut self, cx: &mut Context<Self>) {
        let fresh = IconIndex::load(self.path.as_deref());
        let count = |i: &IconIndex| i.packs.iter().map(|p| p.icons.len()).sum::<usize>();
        if fresh.packs.len() != self.icons.packs.len() || count(&fresh) != count(&self.icons) {
            self.icons = fresh;
            self.icon_cache.clear();
            cx.notify();
        }
    }

    /// Loads (once) the images for these icon ids.
    fn warm_icons<'a>(&mut self, ids: impl IntoIterator<Item = &'a str>) {
        for id in ids {
            if !self.icon_cache.contains_key(id) {
                let image = self
                    .icons
                    .get(id)
                    .and_then(|i| i.svg_bytes())
                    .map(|bytes| Arc::new(Image::from_bytes(ImageFormat::Svg, bytes)));
                self.icon_cache.insert(id.to_string(), image);
            }
        }
    }

    fn icon_image(&self, id: Option<&str>) -> Option<Arc<Image>> {
        self.icon_cache.get(id?).cloned().flatten()
    }

    fn set_icon(&mut self, icon: Option<String>, cx: &mut Context<Self>) {
        if let Selection::Element(id) = self.selection.clone() {
            self.push_undo();
            if let Some(e) = self.ws.element_mut(&id) {
                e.icon = icon;
            }
            cx.notify();
        }
    }

    // ----- view transform -------------------------------------------------

    fn canvas_size(&self, window: &Window) -> (f32, f32) {
        let vp = window.viewport_size();
        (
            (f32::from(vp.width) - SIDEBAR_W - INSPECTOR_W).max(100.0),
            (f32::from(vp.height) - TOPBAR_H).max(100.0),
        )
    }

    fn to_screen(&self, p: (f32, f32)) -> (f32, f32) {
        (p.0 * self.zoom + self.pan.0, p.1 * self.zoom + self.pan.1)
    }

    fn to_world(&self, s: (f32, f32)) -> (f32, f32) {
        ((s.0 - self.pan.0) / self.zoom, (s.1 - self.pan.1) / self.zoom)
    }

    fn local(&self, p: gpui::Point<Pixels>) -> (f32, f32) {
        let o = self.origin.get();
        (f32::from(p.x) - o.0, f32::from(p.y) - o.1)
    }

    fn fit(&mut self, d: &Diagram, (cw, ch): (f32, f32)) {
        let f = self.focus.as_deref();
        let mut min = (f32::MAX, f32::MAX);
        let mut max = (f32::MIN, f32::MIN);
        for id in &d.nodes {
            if let Some(p) = self.ws.position(f, id) {
                min = (min.0.min(p.x), min.1.min(p.y - HEAD));
                max = (max.0.max(p.x + NODE_W), max.1.max(p.y + NODE_H));
            }
        }
        if min.0 == f32::MAX {
            self.zoom = 1.0;
            self.pan = (cw / 2.0 - NODE_W / 2.0, ch / 2.0 - NODE_H / 2.0);
            return;
        }
        if f.is_some() {
            min = (min.0 - 50.0, min.1 - 70.0);
            max = (max.0 + 50.0, max.1 + 50.0);
        }
        let (bw, bh) = (max.0 - min.0, max.1 - min.1);
        self.zoom = ((cw - 140.0) / bw).min((ch - 140.0) / bh).clamp(0.3, 1.1);
        self.pan = (
            cw / 2.0 - (min.0 + bw / 2.0) * self.zoom,
            ch / 2.0 - (min.1 + bh / 2.0) * self.zoom,
        );
    }

    fn zoom_at(&mut self, at: (f32, f32), factor: f32, cx: &mut Context<Self>) {
        let w = self.to_world(at);
        self.zoom = (self.zoom * factor).clamp(0.2, 2.5);
        self.pan = (at.0 - w.0 * self.zoom, at.1 - w.1 * self.zoom);
        cx.notify();
    }

    fn fit_view(&mut self, _: &FitView, window: &mut Window, cx: &mut Context<Self>) {
        let d = self.diagram();
        let size = self.canvas_size(window);
        self.fit(&d, size);
        cx.notify();
    }

    fn zoom_in(&mut self, _: &ZoomIn, window: &mut Window, cx: &mut Context<Self>) {
        let (w, h) = self.canvas_size(window);
        self.zoom_at((w / 2.0, h / 2.0), 1.2, cx);
    }

    fn zoom_out(&mut self, _: &ZoomOut, window: &mut Window, cx: &mut Context<Self>) {
        let (w, h) = self.canvas_size(window);
        self.zoom_at((w / 2.0, h / 2.0), 1.0 / 1.2, cx);
    }

    fn reset_zoom(&mut self, _: &ResetZoom, window: &mut Window, cx: &mut Context<Self>) {
        let (w, h) = self.canvas_size(window);
        self.zoom_at((w / 2.0, h / 2.0), 1.0 / self.zoom, cx);
    }

    // ----- keyboard commands ----------------------------------------------

    fn rename(&mut self, _: &Rename, window: &mut Window, cx: &mut Context<Self>) {
        // Relationships have no name; their description is what they're called.
        let input = match self.selection {
            Selection::Relationship(_) => &self.desc_input,
            _ => &self.name_input,
        };
        input.update(cx, |i, cx| i.focus_and_select(window, cx));
    }

    /// Elements on the current diagram in reading order (top to bottom, left to right).
    fn reading_order(&self) -> Vec<String> {
        let d = self.diagram();
        let mut nodes: Vec<(String, Pos)> = d
            .nodes
            .iter()
            .map(|id| (id.clone(), self.ws.position(self.focus.as_deref(), id).unwrap_or(Pos::new(0.0, 0.0))))
            .collect();
        nodes.sort_by(|a, b| {
            let row = |p: &Pos| (p.y / (NODE_H * 0.75)).round() as i64;
            row(&a.1).cmp(&row(&b.1)).then(a.1.x.total_cmp(&b.1.x))
        });
        nodes.into_iter().map(|(id, _)| id).collect()
    }

    fn step_selection(&mut self, forward: bool, cx: &mut Context<Self>) {
        let order = self.reading_order();
        if order.is_empty() {
            return;
        }
        let current = match &self.selection {
            Selection::Element(id) => order.iter().position(|n| n == id),
            _ => None,
        };
        let next = match (current, forward) {
            (None, true) => 0,
            (None, false) => order.len() - 1,
            (Some(i), true) => (i + 1) % order.len(),
            (Some(i), false) => (i + order.len() - 1) % order.len(),
        };
        self.select(Selection::Element(order[next].clone()), cx);
    }

    fn select_next(&mut self, _: &SelectNext, _: &mut Window, cx: &mut Context<Self>) {
        self.step_selection(true, cx);
    }

    fn select_previous(&mut self, _: &SelectPrevious, _: &mut Window, cx: &mut Context<Self>) {
        self.step_selection(false, cx);
    }

    fn open_selected(&mut self, _: &OpenSelected, window: &mut Window, cx: &mut Context<Self>) {
        match self.selection.clone() {
            Selection::Element(id) => {
                let opens = self.ws.element(&id).and_then(|e| e.kind.child_kind()).is_some();
                if opens {
                    self.navigate(Some(id), cx);
                } else {
                    self.rename(&Rename, window, cx);
                }
            }
            Selection::Relationship(_) => self.rename(&Rename, window, cx),
            Selection::None => {}
        }
    }

    fn go_up(&mut self, _: &GoUp, _: &mut Window, cx: &mut Context<Self>) {
        if let Some(f) = self.focus.clone() {
            let parent = self.ws.element(&f).and_then(|e| e.parent.clone());
            self.navigate(parent, cx);
            self.select(Selection::Element(f), cx);
        }
    }

    fn go_to_landscape(&mut self, _: &GoToLandscape, _: &mut Window, cx: &mut Context<Self>) {
        self.navigate(None, cx);
    }

    fn add_item(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        if let Some((kind, external, shape, _, _)) = self.palette().get(index).copied() {
            self.add_element(kind, external, shape, window, cx);
        }
    }

    fn nudge(&mut self, dx: f32, dy: f32, cx: &mut Context<Self>) {
        let Selection::Element(id) = self.selection.clone() else { return };
        let Some(p) = self.ws.position(self.focus.as_deref(), &id) else { return };
        if self.nudging.as_ref() != Some(&id) {
            self.push_undo();
            self.nudging = Some(id.clone());
        }
        self.ws.set_position(self.focus.as_deref(), &id, Pos::new(snap(p.x + dx), snap(p.y + dy)));
        self.dirty = true;
        cx.notify();
    }

    fn auto_layout(&mut self, _: &AutoLayout, _: &mut Window, cx: &mut Context<Self>) {
        let d = self.diagram();
        if d.nodes.is_empty() {
            return;
        }
        let was_dirty = self.dirty;
        self.push_undo();
        if self.ws.auto_layout(&d) {
            self.needs_fit = true;
            self.show_toast(format!("Arranged {} boxes. Undo with {}.", d.nodes.len(), undo_key(cx)), cx);
        } else {
            self.undo.pop();
            self.dirty = was_dirty;
            self.show_toast("Already arranged.".to_string(), cx);
        }
        cx.notify();
    }

    fn copy_mermaid(&mut self, _: &CopyMermaid, _: &mut Window, cx: &mut Context<Self>) {
        let text = mermaid::to_mermaid(&self.ws, self.focus.as_deref());
        cx.write_to_clipboard(ClipboardItem::new_string(text));
        let (level, name) = self.level();
        self.show_toast(format!("Copied the {level} {name} diagram as Mermaid"), cx);
    }

    // ----- errors menu ----------------------------------------------------

    fn show_errors(&mut self, _: &ShowErrors, _: &mut Window, cx: &mut Context<Self>) {
        self.toggle_errors(cx);
    }

    fn toggle_errors(&mut self, cx: &mut Context<Self>) {
        self.errors_open = !self.errors_open;
        if self.errors_open {
            self.open_menu = None;
            self.unread_errors = 0;
        }
        cx.notify();
    }

    /// The top bar button: "Errors", with a red count of unread ones.
    fn render_errors_button(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let unread = self.unread_errors;
        let label = div()
            .flex()
            .items_center()
            .gap(px(6.0))
            .child("Errors")
            .when(unread > 0, |s| {
                s.child(
                    div()
                        .min_w(px(18.0))
                        .h(px(18.0))
                        .px(px(5.0))
                        .flex()
                        .items_center()
                        .justify_center()
                        .rounded(px(999.0))
                        .bg(rgb_of(DANGER))
                        .text_color(rgb_of(APP_BG))
                        .text_size(px(11.0))
                        .font_weight(FontWeight::BOLD)
                        .child(if unread > 99 { "99+".to_string() } else { unread.to_string() }),
                )
            });
        let mut b = button("errors", "", cx, |this, _, cx| this.toggle_errors(cx)).child(label);
        if self.notices.is_empty() {
            b = b.text_color(rgb_of(TEXT_FAINT));
        }
        if self.errors_open {
            b = b.bg(rgb_of(PANEL_RAISED)).border_color(rgb_of(BORDER_STRONG));
        }
        div()
            .relative()
            .child(b)
            .when(self.errors_open, |s| {
                s.child(deferred(div().absolute().top(px(36.0)).right(px(0.0)).child(self.render_errors_panel(cx))))
            })
    }

    fn render_errors_panel(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let mut list = div().id("errors-list").max_h(px(440.0)).overflow_y_scroll().flex().flex_col();
        for (i, n) in self.notices.iter().enumerate().rev() {
            let text = n.text.clone();
            let color = match n.level {
                Level::Error => DANGER,
                _ => SELECT,
            };
            list = list.child(
                div()
                    .flex()
                    .gap(px(10.0))
                    .px(px(14.0))
                    .py(px(10.0))
                    .border_t_1()
                    .border_color(rgb_of(BORDER))
                    .child(div().flex_none().mt(px(5.0)).size(px(8.0)).rounded(px(999.0)).bg(rgb_of(color)))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .gap(px(4.0))
                            .child(div().text_size(px(12.5)).text_color(rgb_of(TEXT)).child(text.clone()))
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(px(10.0))
                                    .text_size(px(11.0))
                                    .text_color(rgb_of(TEXT_FAINT))
                                    .child(match n.count {
                                        1 => ago(n.at),
                                        c => format!("{} · {c} times", ago(n.at)),
                                    })
                                    .child(
                                        div()
                                            .id(SharedString::from(format!("copy-notice-{i}")))
                                            .cursor_pointer()
                                            .text_color(rgb_of(TEXT_MUTED))
                                            .hover(|s| s.text_color(rgb_of(ACCENT)))
                                            .child("Copy")
                                            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                                cx.write_to_clipboard(ClipboardItem::new_string(text.to_string()));
                                                this.show_toast("Copied", cx);
                                            })),
                                    ),
                            ),
                    ),
            );
        }
        if self.notices.is_empty() {
            list = list.child(
                div()
                    .px(px(14.0))
                    .py(px(18.0))
                    .border_t_1()
                    .border_color(rgb_of(BORDER))
                    .text_size(px(12.5))
                    .text_color(rgb_of(TEXT_FAINT))
                    .child("No errors. Problems with files, init.lua and scripts show up here."),
            );
        }
        div()
            .id("errors-panel")
            .w(px(440.0))
            .flex()
            .flex_col()
            .rounded(px(10.0))
            .bg(rgb_of(PANEL_RAISED))
            .border_1()
            .border_color(rgb_of(BORDER_STRONG))
            .shadow(vec![BoxShadow {
                color: hsla(0.0, 0.0, 0.0, 0.45),
                offset: point(px(0.0), px(10.0)),
                blur_radius: px(28.0),
                spread_radius: px(0.0),
                inset: false,
            }])
            .occlude()
            .on_mouse_down_out(cx.listener(|this, _: &MouseDownEvent, _, cx| {
                if this.errors_open {
                    this.errors_open = false;
                    cx.notify();
                }
            }))
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .px(px(14.0))
                    .py(px(10.0))
                    .child(div().font_weight(FontWeight::SEMIBOLD).child("Errors and warnings"))
                    .when(!self.notices.is_empty(), |s| {
                        s.child(
                            div()
                                .id("clear-notices")
                                .cursor_pointer()
                                .text_size(px(12.0))
                                .text_color(rgb_of(TEXT_MUTED))
                                .hover(|s| s.text_color(rgb_of(ACCENT)))
                                .child("Clear")
                                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                    this.notices.clear();
                                    this.unread_errors = 0;
                                    cx.notify();
                                })),
                        )
                    }),
            )
            .child(list)
    }

    // ----- command palette ------------------------------------------------

    fn command_palette(&mut self, _: &CommandPalette, window: &mut Window, cx: &mut Context<Self>) {
        if self.palette_open {
            self.close_palette(window, cx);
            return;
        }
        self.open_menu = None;
        self.shortcuts_open = false;
        self.palette_open = true;
        self.palette_selected = 0;
        self.palette_scroll.set_offset(point(px(0.0), px(0.0)));
        self.palette_input.update(cx, |input, cx| {
            input.set_content("", cx);
            input.focus_and_select(window, cx);
        });
        cx.notify();
    }

    fn close_palette(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.palette_open = false;
        window.focus(&self.canvas_focus, cx);
        cx.notify();
    }

    /// The palette's commands and what matches the search, best first.
    fn palette_results(&self, cx: &App) -> (Vec<palette::Item>, Vec<palette::Hit>) {
        let items = palette::items(shortcuts::groups(&self.add_labels(), cx));
        let query = self.palette_input.read(cx).content.to_string();
        let hits = palette::search(&items, &query, &self.palette_recent);
        (items, hits)
    }

    fn palette_move(&mut self, to: impl FnOnce(usize, usize) -> usize, cx: &mut Context<Self>) {
        let count = self.palette_results(cx).1.len();
        if count == 0 {
            return;
        }
        self.palette_selected = to(self.palette_selected.min(count - 1), count);
        self.palette_scroll.scroll_to_item(self.palette_selected);
        cx.notify();
    }

    /// Runs the `index`th result, as if its menu item was clicked.
    fn palette_run(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        let (mut items, hits) = self.palette_results(cx);
        let Some(hit) = hits.get(index) else { return };
        let item = items.swap_remove(hit.item);
        palette::remember(&mut self.palette_recent, &item.label);
        self.close_palette(window, cx);
        // The canvas has focus again, so canvas-only commands work too.
        window.dispatch_action(item.action, cx);
    }

    fn render_palette(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let (items, hits) = self.palette_results(cx);
        let selected = self.palette_selected.min(hits.len().saturating_sub(1));
        let accent: gpui::Hsla = rgb_of(ACCENT).into();

        let mut list = div()
            .id("palette-list")
            .track_scroll(&self.palette_scroll)
            .max_h(px(380.0))
            .overflow_y_scroll()
            .p(px(5.0))
            .flex()
            .flex_col();
        for (row, hit) in hits.iter().enumerate() {
            let item = &items[hit.item];
            // Byte ranges of the matched characters, for highlighting.
            let highlights: Vec<_> = item
                .label
                .char_indices()
                .enumerate()
                .filter(|(ci, _)| hit.matched.contains(ci))
                .map(|(_, (b, ch))| {
                    (b..b + ch.len_utf8(), HighlightStyle { color: Some(accent), font_weight: Some(FontWeight::SEMIBOLD), ..Default::default() })
                })
                .collect();
            let is_selected = row == selected;
            list = list.child(
                div()
                    .id(SharedString::from(format!("palette-{row}")))
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(16.0))
                    .px(px(10.0))
                    .py(px(6.0))
                    .rounded(px(6.0))
                    .cursor_pointer()
                    .when(is_selected, |s| s.bg(rgba_of(ACCENT, 0.22)))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .min_w_0()
                            .child(
                                div()
                                    .whitespace_nowrap()
                                    .text_size(px(13.0))
                                    .child(StyledText::new(item.label.clone()).with_highlights(highlights)),
                            )
                            .when_some(item.detail.clone(), |s, d| {
                                s.child(
                                    div()
                                        .text_size(px(11.5))
                                        .text_color(rgb_of(TEXT_FAINT))
                                        .whitespace_nowrap()
                                        .text_ellipsis()
                                        .child(d),
                                )
                            }),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_none()
                            .items_center()
                            .gap(px(8.0))
                            .child(div().text_size(px(11.5)).text_color(rgb_of(TEXT_FAINT)).child(item.group.clone()))
                            .when_some(item.key.clone(), |s, k| s.child(key_hint_text(&k))),
                    )
                    .on_mouse_move(cx.listener(move |this, _: &MouseMoveEvent, _, cx| {
                        if this.palette_selected != row {
                            this.palette_selected = row;
                            cx.notify();
                        }
                    }))
                    .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| this.palette_run(row, window, cx))),
            );
        }
        if hits.is_empty() {
            list = list.child(
                div().px(px(10.0)).py(px(10.0)).text_size(px(12.5)).text_color(rgb_of(TEXT_FAINT)).child("No matching commands"),
            );
        }

        div()
            .id("palette-overlay")
            .absolute()
            .inset_0()
            .flex()
            .flex_col()
            .items_center()
            .pt(px(72.0))
            .bg(hsla(220.0 / 360.0, 0.3, 0.03, 0.55))
            .occlude()
            .on_click(cx.listener(|this, _: &ClickEvent, window, cx| this.close_palette(window, cx)))
            .child(
                div()
                    .id("palette")
                    .key_context(palette::CONTEXT)
                    .w(px(600.0))
                    .max_w(gpui::relative(0.94))
                    .flex()
                    .flex_col()
                    .rounded(px(12.0))
                    .bg(rgb_of(PANEL_RAISED))
                    .border_1()
                    .border_color(rgb_of(BORDER_STRONG))
                    .shadow(vec![BoxShadow {
                        color: hsla(0.0, 0.0, 0.0, 0.5),
                        offset: point(px(0.0), px(16.0)),
                        blur_radius: px(40.0),
                        spread_radius: px(0.0),
                        inset: false,
                    }])
                    // Clicks inside don't close it.
                    .on_click(|_, _, cx| cx.stop_propagation())
                    .on_action(cx.listener(|this, _: &palette::SelectNext, _, cx| this.palette_move(|i, n| (i + 1) % n, cx)))
                    .on_action(cx.listener(|this, _: &palette::SelectPrev, _, cx| this.palette_move(|i, n| (i + n - 1) % n, cx)))
                    .on_action(cx.listener(|this, _: &palette::SelectFirst, _, cx| this.palette_move(|_, _| 0, cx)))
                    .on_action(cx.listener(|this, _: &palette::SelectLast, _, cx| this.palette_move(|_, n| n - 1, cx)))
                    .on_action(cx.listener(|this, _: &Commit, window, cx| this.palette_run(this.palette_selected, window, cx)))
                    .on_action(cx.listener(|this, _: &Cancel, window, cx| this.close_palette(window, cx)))
                    .child(
                        div()
                            .p(px(8.0))
                            .border_b_1()
                            .border_color(rgb_of(BORDER))
                            .child(self.palette_input.clone()),
                    )
                    .child(list),
            )
    }

    fn show_shortcuts(&mut self, _: &ShowShortcuts, _: &mut Window, cx: &mut Context<Self>) {
        self.open_menu = None;
        self.palette_open = false;
        self.shortcuts_open = !self.shortcuts_open;
        cx.notify();
    }

    // ----- hit testing ----------------------------------------------------

    fn node_at(&self, d: &Diagram, w: (f32, f32)) -> Option<String> {
        let f = self.focus.as_deref();
        d.nodes.iter().rev().find_map(|id| {
            let p = self.ws.position(f, id)?;
            let person = self.ws.element(id)?.kind == Kind::Person;
            let top = if person { p.y - HEAD } else { p.y };
            (w.0 >= p.x && w.0 <= p.x + NODE_W && w.1 >= top && w.1 <= p.y + NODE_H).then(|| id.clone())
        })
    }

    fn handle_center(&self, id: &str) -> Option<(f32, f32)> {
        let p = self.ws.position(self.focus.as_deref(), id)?;
        Some(self.to_screen((p.x + NODE_W, p.y + NODE_H / 2.0)))
    }

    /// Endpoints (world space) of every edge, in diagram order. Edges that
    /// run both ways between the same pair are pulled apart.
    fn edge_lines(&self, d: &Diagram) -> Vec<Option<((f32, f32), (f32, f32))>> {
        let f = self.focus.as_deref();
        d.edges
            .iter()
            .map(|e| {
                let a = self.ws.position(f, &e.source)?;
                let b = self.ws.position(f, &e.target)?;
                let ca = (a.x + NODE_W / 2.0, a.y + NODE_H / 2.0);
                let cb = (b.x + NODE_W / 2.0, b.y + NODE_H / 2.0);
                let two_way = d.edges.iter().any(|o| o.source == e.target && o.target == e.source);
                let (dx, dy) = (cb.0 - ca.0, cb.1 - ca.1);
                let len = (dx * dx + dy * dy).sqrt().max(1.0);
                let off = if two_way { 16.0 } else { 0.0 };
                let n = (-dy / len * off, dx / len * off);
                let ca = (ca.0 + n.0, ca.1 + n.1);
                let cb = (cb.0 + n.0, cb.1 + n.1);
                let start = box_exit(ca, NODE_W + 10.0, NODE_H + 10.0, cb);
                let end = box_exit(cb, NODE_W + 12.0, NODE_H + 12.0, ca);
                Some((start, end))
            })
            .collect()
    }

    /// The size a relationship's label takes, in world units.
    fn label_size(edge: &c4_core::model::Edge) -> (f32, f32) {
        if edge.description.is_empty() && edge.technology.is_empty() {
            return (0.0, 0.0);
        }
        let chars = edge.description.chars().count().max(edge.technology.chars().count() + 2);
        let w = (chars as f32 * 6.4 + 18.0).clamp(48.0, 190.0);
        let lines = f32::from(u8::from(!edge.description.is_empty())) * 16.0
            + f32::from(u8::from(!edge.technology.is_empty())) * 14.0;
        (w, lines + 8.0)
    }

    /// Where every arrow runs, in world space: a polyline from the source to
    /// the target, and where its label goes.
    fn edge_routes(&self, d: &Diagram) -> Vec<Option<route::Route>> {
        if self.straight_arrows {
            return self
                .edge_lines(d)
                .into_iter()
                .map(|l| {
                    l.map(|(a, b)| route::Route { points: vec![a, b], label: ((a.0 + b.0) / 2.0, (a.1 + b.1) / 2.0) })
                })
                .collect();
        }
        let f = self.focus.as_deref();
        let rects: std::collections::HashMap<String, Rect> = d
            .nodes
            .iter()
            .filter_map(|id| {
                let p = self.ws.position(f, id)?;
                let person = self.ws.element(id)?.kind == Kind::Person;
                let top = if person { p.y - HEAD } else { p.y };
                Some((id.clone(), Rect::new(p.x, top, NODE_W, p.y + NODE_H - top)))
            })
            .collect();
        let specs: Vec<EdgeSpec> = d
            .edges
            .iter()
            .map(|e| EdgeSpec { source: &e.source, target: &e.target, label: Self::label_size(e) })
            .collect();
        route::route(&rects, &specs)
    }

    fn edge_at(&self, d: &Diagram, s: (f32, f32)) -> Option<String> {
        let routes = self.edge_routes(d);
        let z = self.zoom;
        for (edge, route) in d.edges.iter().zip(routes).rev() {
            let Some(route) = route else { continue };
            let pts: Vec<(f32, f32)> = route.points.iter().map(|&p| self.to_screen(p)).collect();
            let label = self.to_screen(route.label);
            let (lw, lh) = Self::label_size(edge);
            let on_label = lw > 0.0 && (s.0 - label.0).abs() < lw / 2.0 * z + 4.0 && (s.1 - label.1).abs() < lh / 2.0 * z + 4.0;
            if on_label || pts.windows(2).any(|w| distance_to_segment(s, w[0], w[1]) < 7.0) {
                return edge.relationship_ids.first().cloned();
            }
        }
        None
    }

    // ----- mouse ----------------------------------------------------------

    fn mouse_down(&mut self, ev: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        window.focus(&self.canvas_focus, cx);
        let s = self.local(ev.position);
        let w = self.to_world(s);
        let d = self.diagram();

        // The "+" handle on the hovered or selected node starts a connection.
        let handle_owner = [self.hover.clone(), match &self.selection {
            Selection::Element(id) => Some(id.clone()),
            _ => None,
        }]
        .into_iter()
        .flatten()
        .find(|id| {
            d.nodes.contains(id)
                && self
                    .handle_center(id)
                    .is_some_and(|c| (c.0 - s.0).powi(2) + (c.1 - s.1).powi(2) < 13.0f32.powi(2))
        });
        if let Some(source) = handle_owner {
            self.drag = Drag::Connect { source, at: s };
            cx.notify();
            return;
        }

        if let Some(id) = self.node_at(&d, w) {
            let kind = self.ws.element(&id).map(|e| e.kind);
            if ev.click_count >= 2 && kind.and_then(Kind::child_kind).is_some() {
                self.navigate(Some(id), cx);
                return;
            }
            self.select(Selection::Element(id.clone()), cx);
            if ev.modifiers.alt || ev.modifiers.shift {
                self.drag = Drag::Connect { source: id, at: s };
            } else if let Some(p) = self.ws.position(self.focus.as_deref(), &id) {
                self.drag = Drag::Move { id, grab: (w.0 - p.x, w.1 - p.y), pushed: false };
            }
            return;
        }

        if let Some(rel) = self.edge_at(&d, s) {
            self.select(Selection::Relationship(rel), cx);
            return;
        }

        self.select(Selection::None, cx);
        self.drag = Drag::Pan { start: s, pan0: self.pan };
    }

    fn mouse_move(&mut self, ev: &MouseMoveEvent, _: &mut Window, cx: &mut Context<Self>) {
        let s = self.local(ev.position);
        let w = self.to_world(s);
        match &mut self.drag {
            Drag::None => {
                let d = self.ws.diagram(self.focus.as_deref());
                let hover = self.node_at(&d, w);
                // Keep the hover alive while the pointer sits on the handle,
                // which pokes out past the node's edge.
                let keep = self.hover.as_ref().is_some_and(|h| {
                    self.handle_center(h)
                        .is_some_and(|c| (c.0 - s.0).powi(2) + (c.1 - s.1).powi(2) < 14.0f32.powi(2))
                });
                if hover != self.hover && !(hover.is_none() && keep) {
                    self.hover = hover;
                    cx.notify();
                }
            }
            Drag::Pan { start, pan0 } => {
                self.pan = (pan0.0 + s.0 - start.0, pan0.1 + s.1 - start.1);
                cx.notify();
            }
            Drag::Move { id, grab, pushed } => {
                let id = id.clone();
                let grab = *grab;
                if !*pushed {
                    *pushed = true;
                    self.push_undo();
                }
                let pos = Pos::new(snap(w.0 - grab.0), snap(w.1 - grab.1));
                self.ws.set_position(self.focus.as_deref(), &id, pos);
                cx.notify();
            }
            Drag::Connect { at, .. } => {
                *at = s;
                let d = self.ws.diagram(self.focus.as_deref());
                self.hover = self.node_at(&d, w);
                cx.notify();
            }
        }
    }

    fn mouse_up(&mut self, ev: &MouseUpEvent, window: &mut Window, cx: &mut Context<Self>) {
        let drag = std::mem::replace(&mut self.drag, Drag::None);
        if let Drag::Connect { source, .. } = drag {
            let w = self.to_world(self.local(ev.position));
            let d = self.diagram();
            if let Some(target) = self.node_at(&d, w).filter(|t| *t != source) {
                let mut ws = self.ws.clone();
                if let Some(rel) = ws.add_relationship(&source, &target, "Uses") {
                    self.push_undo();
                    self.ws = ws;
                    self.select(Selection::Relationship(rel), cx);
                    self.desc_input.update(cx, |i, cx| i.focus_and_select(window, cx));
                } else {
                    self.show_warning("Those two can't be connected: one is inside the other.", cx);
                }
            }
        }
        cx.notify();
    }

    fn scroll(&mut self, ev: &ScrollEvent, _: &mut Window, cx: &mut Context<Self>) {
        let at = self.local(ev.position);
        let zoom_mod = ev.modifiers.control || ev.modifiers.platform;
        match ev.delta {
            ScrollDelta::Lines(l) if !ev.modifiers.shift => self.zoom_at(at, 1.12f32.powf(l.y), cx),
            ScrollDelta::Lines(l) => {
                self.pan.0 += (l.y + l.x) * 40.0;
                cx.notify();
            }
            ScrollDelta::Pixels(p) if zoom_mod => {
                self.zoom_at(at, (1.0 + f32::from(p.y) * 0.01).clamp(0.5, 1.5), cx)
            }
            ScrollDelta::Pixels(p) => {
                self.pan.0 += f32::from(p.x);
                self.pan.1 += f32::from(p.y);
                cx.notify();
            }
        }
    }
}

fn mtime(path: &std::path::Path) -> Option<SystemTime> {
    std::fs::metadata(path).and_then(|m| m.modified()).ok()
}

fn snap(v: f32) -> f32 {
    (v / 10.0).round() * 10.0
}

fn node_colors(e: &Element) -> (u32, u32) {
    let bg = match (e.kind, e.external) {
        (Kind::Person, true) => EXTERNAL_PERSON,
        (_, true) => EXTERNAL,
        (Kind::Person, _) => PERSON,
        (Kind::SoftwareSystem, _) => SYSTEM,
        (Kind::Container, _) => CONTAINER,
        (Kind::Component, _) => COMPONENT,
        (Kind::Code, _) => CODE,
    };
    let fg = if matches!(e.kind, Kind::Component | Kind::Code) && !e.external { 0x0b2545 } else { 0xffffff };
    (bg, fg)
}

fn type_line(e: &Element) -> String {
    let mut s = String::new();
    if e.external {
        s.push_str("External ");
    }
    s.push_str(match (e.kind, e.shape) {
        (Kind::Container, Shape::Database) => "Container: Database",
        (k, _) => k.label(),
    });
    if !e.technology.is_empty() {
        s.push_str(if e.shape == Shape::Database && e.kind == Kind::Container { ", " } else { ": " });
        s.push_str(&e.technology);
    }
    format!("[{s}]")
}

fn shadow(z: f32, strong: bool) -> Vec<BoxShadow> {
    vec![BoxShadow {
        color: hsla(0.0, 0.0, 0.0, if strong { 0.55 } else { 0.38 }),
        offset: point(px(0.0), px(8.0 * z)),
        blur_radius: px(22.0 * z),
        spread_radius: px(0.0),
        inset: false,
    }]
}

impl Editor {
    /// Current icon plus a searchable grid of icons from every installed pack.
    fn icon_picker(&self, current: Option<String>, cx: &mut Context<Self>) -> Div {
        let query = self.icon_search.read(cx).content.to_string();
        let hits = self.icons.search(&query, None, 30);
        let total: usize = self.icons.packs.iter().map(|p| p.icons.len()).sum();

        let mut header = div().flex().items_center().gap(px(10.0));
        match current.as_deref() {
            Some(icon) => {
                header = header
                    .child(match self.icon_image(Some(icon)) {
                        Some(image) => div()
                            .size(px(34.0))
                            .p(px(4.0))
                            .rounded(px(7.0))
                            .bg(rgb_of(0xffffff))
                            .child(img(image).size_full()),
                        None => div()
                            .size(px(34.0))
                            .rounded(px(7.0))
                            .border_1()
                            .border_dashed()
                            .border_color(rgb_of(BORDER_STRONG)),
                    })
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_size(px(12.0))
                            .text_color(rgb_of(TEXT))
                            .text_ellipsis()
                            .child(if self.icons.get(icon).is_some() {
                                icon.to_string()
                            } else {
                                format!("{icon} (not installed)")
                            }),
                    )
                    .child(button("icon-remove", "Remove", cx, |this, _, cx| this.set_icon(None, cx)));
            }
            None => {
                header = header.child(
                    div().text_size(px(12.0)).text_color(rgb_of(TEXT_MUTED)).child("No icon"),
                );
            }
        }

        let mut grid = div().flex().flex_wrap().gap(px(6.0));
        for icon in hits {
            let id = icon.id.clone();
            let selected = current.as_deref() == Some(id.as_str());
            let Some(image) = self.icon_image(Some(&id)) else { continue };
            grid = grid.child(
                div()
                    .id(SharedString::from(format!("icon-{id}")))
                    .size(px(38.0))
                    .p(px(5.0))
                    .rounded(px(7.0))
                    .bg(rgb_of(0xffffff))
                    .border_2()
                    .border_color(if selected { rgb_of(ACCENT) } else { rgba_of(0xffffff, 0.0) })
                    .cursor_pointer()
                    .hover(|s| s.border_color(rgba_of(ACCENT, 0.6)))
                    .tooltip({
                        let id = id.clone();
                        move |_, cx| cx.new(|_| Tip(id.clone().into())).into()
                    })
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| this.set_icon(Some(id.clone()), cx)))
                    .child(img(image).size_full()),
            );
        }

        div()
            .flex()
            .flex_col()
            .gap(px(8.0))
            .child(section_label("ICON"))
            .child(header)
            .child(self.icon_search.clone())
            .child(grid)
            .child(
                div()
                    .text_size(px(11.0))
                    .text_color(rgb_of(TEXT_FAINT))
                    .child(format!(
                        "{total} icons in {} pack(s). Add packs with `c4 icons import`.",
                        self.icons.packs.len()
                    )),
            )
    }
}

struct Tip(SharedString);

impl Render for Tip {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .px(px(8.0))
            .py(px(4.0))
            .rounded(px(5.0))
            .bg(rgb_of(PANEL_RAISED))
            .border_1()
            .border_color(rgb_of(BORDER_STRONG))
            .text_size(px(11.0))
            .text_color(rgb_of(TEXT))
            .child(self.0.clone())
    }
}

fn section_label(text: &'static str) -> Div {
    div()
        .text_size(px(10.5))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(rgb_of(TEXT_FAINT))
        .child(text)
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Level {
    Info,
    Warning,
    Error,
}

struct Notice {
    level: Level,
    text: SharedString,
    /// When it last happened.
    at: Instant,
    /// How many times in a row.
    count: usize,
}

const MAX_NOTICES: usize = 100;

/// "just now", "3 min ago", "2 h ago".
fn ago(at: Instant) -> String {
    let s = at.elapsed().as_secs();
    match s {
        0..=59 => "just now".into(),
        60..=3599 => format!("{} min ago", s / 60),
        _ => format!("{} h ago", s / 3600),
    }
}

fn button(
    id: impl Into<SharedString>,
    label: impl Into<SharedString>,
    cx: &mut Context<Editor>,
    on_click: impl Fn(&mut Editor, &mut Window, &mut Context<Editor>) + 'static,
) -> Stateful<Div> {
    div()
        .id(id.into())
        .flex()
        .items_center()
        .justify_center()
        .h(px(30.0))
        .px(px(11.0))
        .rounded(px(7.0))
        .text_size(px(12.5))
        .font_weight(FontWeight::MEDIUM)
        .text_color(rgb_of(TEXT))
        .bg(rgb_of(PANEL_RAISED))
        .border_1()
        .border_color(rgb_of(BORDER))
        .cursor_pointer()
        .hover(|s| s.bg(shade(PANEL_RAISED, 0.08)).border_color(rgb_of(BORDER_STRONG)))
        .active(|s| s.opacity(0.85))
        .child(label.into())
        .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| on_click(this, window, cx)))
}

fn swatch(kind: Kind, external: bool, shape: Shape, s: f32) -> Div {
    let color = match (kind, external) {
        (Kind::Person, true) => EXTERNAL_PERSON,
        (_, true) => EXTERNAL,
        (Kind::Person, _) => PERSON,
        (Kind::SoftwareSystem, _) => SYSTEM,
        (Kind::Container, _) => CONTAINER,
        (Kind::Component, _) => COMPONENT,
        (Kind::Code, _) => CODE,
    };
    let base = div().flex_none().bg(rgb_of(color)).border_1().border_color(shade(color, 0.25));
    match (kind, shape) {
        (Kind::Person, _) => base.size(px(s)).rounded_full(),
        (_, Shape::Database) => base.w(px(s)).h(px(s)).rounded_t(px(s / 2.0)).rounded_b(px(s / 3.0)),
        _ => base.size(px(s)).rounded(px(s / 4.0)),
    }
}

impl Render for Editor {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let d = self.diagram();
        self.ws.ensure_layout(&d);
        let wanted: Vec<String> = d
            .nodes
            .iter()
            .filter_map(|id| self.ws.element(id).and_then(|e| e.icon.clone()))
            .chain(match &self.selection {
                Selection::Element(id) => {
                    let query = self.icon_search.read(cx).content.to_string();
                    let mut ids: Vec<String> = self.icons.search(&query, None, 30).iter().map(|i| i.id.clone()).collect();
                    ids.extend(self.ws.element(id).and_then(|e| e.icon.clone()));
                    ids
                }
                _ => vec![],
            })
            .collect();
        self.warm_icons(wanted.iter().map(String::as_str));
        if self.needs_fit {
            let size = self.canvas_size(window);
            self.fit(&d, size);
            self.needs_fit = false;
        }
        window.set_window_title(&format!(
            "{}{} — C4 Studio",
            if self.dirty { "• " } else { "" },
            self.ws.name
        ));

        div()
            .relative()
            .size_full()
            .flex()
            .flex_col()
            .bg(rgb_of(APP_BG))
            .text_color(rgb_of(TEXT))
            .font_family("Inter")
            .text_size(px(13.0))
            .on_action(cx.listener(Self::undo))
            .on_action(cx.listener(Self::redo))
            .on_action(cx.listener(Self::save))
            .on_action(cx.listener(Self::save_as))
            .on_action(cx.listener(Self::open))
            .on_action(cx.listener(Self::new_workspace))
            .on_action(cx.listener(Self::export_dsl))
            .on_action(cx.listener(Self::cancel))
            .on_action(cx.listener(Self::commit))
            .on_action(cx.listener(Self::fit_view))
            .on_action(cx.listener(Self::zoom_in))
            .on_action(cx.listener(Self::zoom_out))
            .on_action(cx.listener(Self::reset_zoom))
            .on_action(cx.listener(Self::delete_selection))
            .on_action(cx.listener(Self::rename))
            .on_action(cx.listener(Self::select_next))
            .on_action(cx.listener(Self::select_previous))
            .on_action(cx.listener(Self::open_selected))
            .on_action(cx.listener(Self::go_up))
            .on_action(cx.listener(Self::go_to_landscape))
            .on_action(cx.listener(Self::copy_mermaid))
            .on_action(cx.listener(Self::show_shortcuts))
            .on_action(cx.listener(Self::command_palette))
            .on_action(cx.listener(Self::show_errors))
            .on_action(cx.listener(Self::run_script))
            .on_action(cx.listener(Self::open_config))
            .on_action(cx.listener(Self::reload_config))
            .on_action(cx.listener(|this, _: &AddItem1, w, cx| this.add_item(0, w, cx)))
            .on_action(cx.listener(|this, _: &AddItem2, w, cx| this.add_item(1, w, cx)))
            .on_action(cx.listener(|this, _: &AddItem3, w, cx| this.add_item(2, w, cx)))
            .on_action(cx.listener(|this, _: &AddItem4, w, cx| this.add_item(3, w, cx)))
            .on_action(cx.listener(Self::auto_layout))
            .on_action(cx.listener(|this, _: &ToggleArrowStyle, _, cx| {
                this.straight_arrows = !this.straight_arrows;
                let style = if this.straight_arrows { "Straight arrows" } else { "Elbow arrows" };
                this.show_toast(style, cx);
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &NudgeLeft, _, cx| this.nudge(-NUDGE, 0.0, cx)))
            .on_action(cx.listener(|this, _: &NudgeRight, _, cx| this.nudge(NUDGE, 0.0, cx)))
            .on_action(cx.listener(|this, _: &NudgeUp, _, cx| this.nudge(0.0, -NUDGE, cx)))
            .on_action(cx.listener(|this, _: &NudgeDown, _, cx| this.nudge(0.0, NUDGE, cx)))
            .on_action(cx.listener(|this, _: &NudgeLeftFar, _, cx| this.nudge(-NUDGE_FAR, 0.0, cx)))
            .on_action(cx.listener(|this, _: &NudgeRightFar, _, cx| this.nudge(NUDGE_FAR, 0.0, cx)))
            .on_action(cx.listener(|this, _: &NudgeUpFar, _, cx| this.nudge(0.0, -NUDGE_FAR, cx)))
            .on_action(cx.listener(|this, _: &NudgeDownFar, _, cx| this.nudge(0.0, NUDGE_FAR, cx)))
            .child(self.render_topbar(cx))
            .child(
                div()
                    .flex()
                    .flex_row()
                    .flex_1()
                    .min_h_0()
                    .child(self.render_sidebar(cx))
                    .child(self.render_canvas(&d, cx))
                    .child(self.render_inspector(&d, cx)),
            )
            .when(self.shortcuts_open, |s| s.child(self.render_shortcuts(cx)))
            .when(self.palette_open, |s| s.child(self.render_palette(cx)))
    }
}

impl Editor {
    fn level(&self) -> (&'static str, &'static str) {
        match self.focus.as_ref().and_then(|f| self.ws.element(f)).map(|e| e.kind) {
            None => ("Level 1", "System Context"),
            Some(Kind::SoftwareSystem) => ("Level 2", "Containers"),
            Some(Kind::Container) => ("Level 3", "Components"),
            Some(_) => ("Level 4", "Code"),
        }
    }

    fn render_topbar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let mut crumbs: Vec<(Option<String>, String)> = vec![(None, "Landscape".into())];
        if let Some(f) = &self.focus {
            for id in self.ws.chain(f) {
                crumbs.push((Some(id.clone()), self.ws.name_of(&id)));
            }
        }
        let last = crumbs.len() - 1;
        let (level, level_name) = self.level();

        let mut trail = div().flex().items_center().gap(px(4.0)).min_w_0();
        for (i, (target, label)) in crumbs.into_iter().enumerate() {
            if i > 0 {
                trail = trail.child(div().text_color(rgb_of(TEXT_FAINT)).child("/"));
            }
            let current = i == last;
            trail = trail.child(
                div()
                    .id(SharedString::from(format!("crumb-{i}")))
                    .px(px(8.0))
                    .py(px(4.0))
                    .rounded(px(6.0))
                    .text_size(px(13.5))
                    .font_weight(if current { FontWeight::SEMIBOLD } else { FontWeight::NORMAL })
                    .text_color(rgb_of(if current { TEXT } else { TEXT_MUTED }))
                    .whitespace_nowrap()
                    .cursor_pointer()
                    .hover(|s| s.bg(rgb_of(PANEL_RAISED)))
                    .child(label)
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| this.navigate(target.clone(), cx))),
            );
        }

        div()
            .flex_none()
            .h(px(TOPBAR_H))
            .flex()
            .items_center()
            .justify_between()
            .gap(px(12.0))
            .px(px(14.0))
            .bg(rgb_of(PANEL))
            .border_b_1()
            .border_color(rgb_of(BORDER))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(12.0))
                    .min_w_0()
                    .when(!shortcuts::MAC, |s| {
                        s.child(self.render_menubar(cx))
                            .child(div().flex_none().w(px(1.0)).h(px(20.0)).bg(rgb_of(BORDER)))
                    })
                    .child(
                        div()
                            .flex_none()
                            .flex()
                            .items_center()
                            .gap(px(6.0))
                            .px(px(9.0))
                            .py(px(3.0))
                            .rounded(px(999.0))
                            .bg(rgba_of(ACCENT, 0.12))
                            .border_1()
                            .border_color(rgba_of(ACCENT, 0.35))
                            .text_size(px(11.5))
                            .child(div().font_weight(FontWeight::BOLD).text_color(rgb_of(ACCENT)).child(level))
                            .child(div().text_color(rgb_of(TEXT)).child(level_name)),
                    )
                    .child(trail),
            )
            .child(
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap(px(6.0))
                    .child(self.render_errors_button(cx))
                    .child(div().w(px(1.0)).h(px(20.0)).mx(px(4.0)).bg(rgb_of(BORDER)))
                    .child(button("undo", "Undo", cx, |this, w, cx| this.undo(&Undo, w, cx)))
                    .child(button("redo", "Redo", cx, |this, w, cx| this.redo(&Redo, w, cx)))
                    .child(button("fit", "Fit", cx, |this, w, cx| this.fit_view(&FitView, w, cx)))
                    .child(div().w(px(1.0)).h(px(20.0)).mx(px(4.0)).bg(rgb_of(BORDER)))
                    .child(button("new", "New", cx, |this, w, cx| this.new_workspace(&NewWorkspace, w, cx)))
                    .child(button("open", "Open…", cx, |this, w, cx| this.open(&Open, w, cx)))
                    .child(button("save", "Save", cx, |this, w, cx| this.save(&Save, w, cx)))
                    .child(
                        button("export", "Export DSL", cx, |this, w, cx| this.export_dsl(&ExportDsl, w, cx))
                            .bg(rgba_of(ACCENT, 0.16))
                            .border_color(rgba_of(ACCENT, 0.45)),
                    ),
            )
    }

    /// File / Edit / … menus drawn in the window, for Windows and Linux.
    fn render_menubar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let mut bar = div().flex().flex_none().items_center().gap(px(2.0));
        for (i, group) in shortcuts::groups(&self.add_labels(), cx).into_iter().filter(|g| g.in_menu).enumerate() {
            let open = self.open_menu == Some(i);
            let mut title = div()
                .id(SharedString::from(format!("menu-{i}")))
                .relative()
                .child(
                    div()
                        .px(px(8.0))
                        .py(px(4.0))
                        .rounded(px(6.0))
                        .text_size(px(13.0))
                        .text_color(rgb_of(if open { TEXT } else { TEXT_MUTED }))
                        .when(open, |s| s.bg(rgb_of(PANEL_RAISED)))
                        .hover(|s| s.bg(rgb_of(PANEL_RAISED)).text_color(rgb_of(TEXT)))
                        .child(group.title.clone()),
                )
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, ev: &MouseDownEvent, _, cx| {
                        let just_closed = this.menu_closed_by.take() == Some((i, ev.position));
                        this.open_menu = if just_closed || this.open_menu == Some(i) { None } else { Some(i) };
                        cx.stop_propagation();
                        cx.notify();
                    }),
                )
                .on_hover(cx.listener(move |this, hovered: &bool, _, cx| {
                    // Like a native menu bar: once one menu is open, hovering
                    // another title switches to it.
                    if *hovered && this.open_menu.is_some_and(|o| o != i) {
                        this.open_menu = Some(i);
                        cx.notify();
                    }
                }));
            if open {
                title = title.child(
                    deferred(div().absolute().top(px(26.0)).left(px(0.0)).child(self.render_menu(i, group, cx)))
                        .with_priority(1),
                );
            }
            bar = bar.child(title);
        }
        bar
    }

    fn render_menu(&self, index: usize, group: shortcuts::Group, cx: &mut Context<Self>) -> impl IntoElement {
        let mut menu = div()
            .id(SharedString::from(format!("menu-list-{index}")))
            .mt(px(6.0))
            .min_w(px(250.0))
            .p(px(5.0))
            .flex()
            .flex_col()
            .rounded(px(9.0))
            .bg(rgb_of(PANEL_RAISED))
            .border_1()
            .border_color(rgb_of(BORDER_STRONG))
            .shadow(vec![BoxShadow {
                color: hsla(0.0, 0.0, 0.0, 0.45),
                offset: point(px(0.0), px(10.0)),
                blur_radius: px(28.0),
                spread_radius: px(0.0),
                inset: false,
            }])
            .occlude()
            .on_mouse_down_out(cx.listener(move |this, ev: &MouseDownEvent, _, cx| {
                if this.open_menu == Some(index) {
                    this.open_menu = None;
                    this.menu_closed_by = Some((index, ev.position));
                    cx.notify();
                }
            }));
        for (j, entry) in group.entries.into_iter().enumerate() {
            match entry {
                Entry::Separator => {
                    menu = menu.child(div().h(px(1.0)).mx(px(6.0)).my(px(4.0)).bg(rgb_of(BORDER)));
                }
                Entry::Command(c) => {
                    let action = c.action;
                    menu = menu.child(
                        div()
                            .id(SharedString::from(format!("menu-{index}-{j}")))
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap(px(24.0))
                            .px(px(10.0))
                            .py(px(6.0))
                            .rounded(px(6.0))
                            .text_size(px(13.0))
                            .cursor_pointer()
                            .hover(|s| s.bg(rgba_of(ACCENT, 0.22)))
                            .child(div().whitespace_nowrap().child(c.label))
                            .when_some(c.keys.first(), |s, k| {
                                s.child(
                                    div()
                                        .text_size(px(12.0))
                                        .text_color(rgb_of(TEXT_FAINT))
                                        .whitespace_nowrap()
                                        .child(shortcuts::display(&k.binding)),
                                )
                            })
                            .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                                this.open_menu = None;
                                window.dispatch_action(action.boxed_clone(), cx);
                                cx.notify();
                            })),
                    );
                }
            }
        }
        menu
    }

    /// Every shortcut, grouped like the menus, plus what the mouse does.
    fn render_shortcuts(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let row = |label: String, keys: Vec<String>| {
            div()
                .flex()
                .items_center()
                .justify_between()
                .gap(px(12.0))
                .py(px(3.0))
                .child(div().text_size(px(12.5)).text_color(rgb_of(TEXT_MUTED)).child(label))
                .child(div().flex().gap(px(4.0)).children(keys.into_iter().map(|k| key_hint_text(&k))))
        };
        let column = |title: &str, rows: Vec<Div>| {
            div()
                .w(px(268.0))
                .flex()
                .flex_col()
                .gap(px(2.0))
                .child(div().mb(px(4.0)).child(section_label_owned(title.to_uppercase())))
                .children(rows)
        };

        let mut columns = vec![];
        for group in shortcuts::groups(&self.add_labels(), cx) {
            let rows = group
                .entries
                .into_iter()
                .filter_map(|e| match e {
                    Entry::Command(c) => {
                        let keys = c.keys.iter().take(c.shown).map(|k| shortcuts::display(&k.binding)).collect();
                        Some(row(c.label, keys))
                    }
                    Entry::Separator => None,
                })
                .collect();
            columns.push(column(&group.title, rows));
        }
        let mouse = [
            ("Move a box", "Drag it"),
            ("Pan", "Drag the background"),
            ("Zoom", "Scroll"),
            ("Open a system, container or component", "Double-click"),
            ("Connect two boxes", "Drag the + handle"),
            ("Connect (alternative)", "Shift-drag a box"),
        ];
        columns.push(column(
            "Mouse",
            mouse
                .into_iter()
                .map(|(what, how)| {
                    div()
                        .flex()
                        .justify_between()
                        .gap(px(12.0))
                        .py(px(3.0))
                        .text_size(px(12.5))
                        .child(div().text_color(rgb_of(TEXT_MUTED)).child(what))
                        .child(div().text_color(rgb_of(TEXT_FAINT)).child(how))
                })
                .collect(),
        ));

        div()
            .id("shortcuts-overlay")
            .absolute()
            .inset_0()
            .flex()
            .items_center()
            .justify_center()
            .bg(hsla(220.0 / 360.0, 0.3, 0.03, 0.72))
            .occlude()
            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                this.shortcuts_open = false;
                cx.notify();
            }))
            .child(
                div()
                    .id("shortcuts-panel")
                    .w(px(980.0))
                    .max_w(gpui::relative(0.94))
                    .max_h(gpui::relative(0.9))
                    .overflow_y_scroll()
                    .p(px(24.0))
                    .rounded(px(14.0))
                    .bg(rgb_of(PANEL))
                    .border_1()
                    .border_color(rgb_of(BORDER_STRONG))
                    .shadow(vec![BoxShadow {
                        color: hsla(0.0, 0.0, 0.0, 0.5),
                        offset: point(px(0.0), px(16.0)),
                        blur_radius: px(48.0),
                        spread_radius: px(0.0),
                        inset: false,
                    }])
                    // Clicks inside the panel don't close it.
                    .on_click(|_, _, cx| cx.stop_propagation())
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .mb(px(18.0))
                            .child(div().text_size(px(18.0)).font_weight(FontWeight::SEMIBOLD).child("Keyboard shortcuts"))
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(px(8.0))
                                    .text_size(px(12.0))
                                    .text_color(rgb_of(TEXT_FAINT))
                                    .child("Close with")
                                    .child(key_hint("escape")),
                            ),
                    )
                    .child(div().flex().flex_wrap().gap_x(px(36.0)).gap_y(px(22.0)).children(columns)),
            )
    }

    fn render_sidebar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = self.palette();

        let mut items = div().flex().flex_col().gap(px(4.0));
        for (i, (kind, external, shape, label, hint)) in palette.into_iter().enumerate() {
            items = items.child(
                div()
                    .id(SharedString::from(format!("add-{i}")))
                    .flex()
                    .items_center()
                    .gap(px(10.0))
                    .px(px(10.0))
                    .py(px(8.0))
                    .rounded(px(8.0))
                    .border_1()
                    .border_color(rgb_of(BORDER))
                    .bg(rgb_of(PANEL_RAISED))
                    .cursor_pointer()
                    .hover(|s| s.border_color(rgba_of(ACCENT, 0.6)).bg(shade(PANEL_RAISED, 0.05)))
                    .active(|s| s.opacity(0.8))
                    .child(swatch(kind, external, shape, 18.0))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .min_w_0()
                            .child(div().font_weight(FontWeight::MEDIUM).child(label))
                            .child(
                                div()
                                    .text_size(px(11.5))
                                    .text_color(rgb_of(TEXT_MUTED))
                                    .whitespace_nowrap()
                                    .overflow_hidden()
                                    .text_ellipsis()
                                    .child(hint),
                            ),
                    )
                    .child(key_hint(&(i + 1).to_string()).ml_auto())
                    .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                        this.add_element(kind, external, shape, window, cx)
                    })),
            );
        }

        // The model tree, depth first.
        let mut rows = vec![];
        fn walk(ws: &Workspace, parent: Option<&str>, depth: usize, out: &mut Vec<(String, usize)>) {
            let mut kids: Vec<&Element> = ws.children(parent).collect();
            kids.sort_by_key(|e| (e.kind as u8, e.external, e.name.to_lowercase()));
            for e in kids {
                out.push((e.id.clone(), depth));
                walk(ws, Some(&e.id), depth + 1, out);
            }
        }
        walk(&self.ws, None, 0, &mut rows);

        let selected = match &self.selection {
            Selection::Element(id) => Some(id.clone()),
            _ => None,
        };
        let mut tree = div().flex().flex_col().gap(px(1.0));
        for (id, depth) in rows {
            let Some(e) = self.ws.element(&id) else { continue };
            let is_sel = selected.as_deref() == Some(id.as_str());
            let is_focus = self.focus.as_deref() == Some(id.as_str());
            let target = id.clone();
            tree = tree.child(
                div()
                    .id(SharedString::from(format!("tree-{id}")))
                    .flex()
                    .items_center()
                    .gap(px(8.0))
                    .pl(px(8.0 + depth as f32 * 14.0))
                    .pr(px(8.0))
                    .py(px(5.0))
                    .rounded(px(6.0))
                    .cursor_pointer()
                    .when(is_sel, |s| s.bg(rgba_of(ACCENT, 0.16)))
                    .when(!is_sel, |s| s.hover(|s| s.bg(rgb_of(PANEL_RAISED))))
                    .child(swatch(e.kind, e.external, e.shape, 10.0))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_size(px(12.5))
                            .font_weight(if is_focus { FontWeight::SEMIBOLD } else { FontWeight::NORMAL })
                            .text_color(rgb_of(if is_sel || is_focus { TEXT } else { TEXT_MUTED }))
                            .child(e.name.clone()),
                    )
                    .on_click(cx.listener(move |this, ev: &ClickEvent, _, cx| {
                        if ev.click_count() >= 2
                            && this.ws.element(&target).and_then(|e| e.kind.child_kind()).is_some()
                        {
                            this.navigate(Some(target.clone()), cx);
                        } else {
                            this.reveal(&target, cx);
                        }
                    })),
            );
        }

        div()
            .flex_none()
            .w(px(SIDEBAR_W))
            .h_full()
            .flex()
            .flex_col()
            .bg(rgb_of(PANEL))
            .border_r_1()
            .border_color(rgb_of(BORDER))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(10.0))
                    .px(px(16.0))
                    .pt(px(16.0))
                    .pb(px(14.0))
                    .child(img(self.logo.clone()).size(px(30.0)).flex_none())
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .child(div().text_size(px(15.0)).font_weight(FontWeight::BOLD).child("C4 Studio"))
                            .child(
                                div()
                                    .text_size(px(11.0))
                                    .text_color(rgb_of(TEXT_FAINT))
                                    .child("Software architecture diagrams"),
                            ),
                    ),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(8.0))
                    .px(px(12.0))
                    .pb(px(14.0))
                    .child(div().px(px(4.0)).child(section_label("ADD TO THIS DIAGRAM")))
                    .child(items),
            )
            .child(div().h(px(1.0)).mx(px(12.0)).bg(rgb_of(BORDER)))
            .child(
                div()
                    .px(px(16.0))
                    .pt(px(12.0))
                    .pb(px(6.0))
                    .flex()
                    .justify_between()
                    .child(section_label("MODEL"))
                    .child(
                        div()
                            .text_size(px(10.5))
                            .text_color(rgb_of(TEXT_FAINT))
                            .child(format!("{} elements", self.ws.elements.len())),
                    ),
            )
            .child(
                div()
                    .id("tree")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .px(px(8.0))
                    .pb(px(12.0))
                    .child(tree),
            )
    }

    fn render_canvas(&self, d: &Diagram, cx: &mut Context<Self>) -> impl IntoElement {
        let z = self.zoom;
        let f = self.focus.as_deref();
        let selected_el = match &self.selection {
            Selection::Element(id) => Some(id.clone()),
            _ => None,
        };
        let selected_rel = match &self.selection {
            Selection::Relationship(id) => Some(id.clone()),
            _ => None,
        };
        let connecting = matches!(self.drag, Drag::Connect { .. });
        let dragging = !matches!(self.drag, Drag::None);

        // Screen positions of nodes.
        let nodes: Vec<(String, f32, f32)> = d
            .nodes
            .iter()
            .filter_map(|id| {
                let p = self.ws.position(f, id)?;
                let s = self.to_screen((p.x, p.y));
                Some((id.clone(), s.0, s.1))
            })
            .collect();

        // Edges in screen space. The arrows of the box the pointer is on (or
        // that is selected) stand out and the rest recede.
        #[derive(Clone, Copy, PartialEq, PartialOrd)]
        enum Tone {
            Dim,
            Normal,
            Hot,
        }
        struct EdgePaint {
            points: Vec<(f32, f32)>,
            selected: bool,
            tone: Tone,
        }
        let spotlight: Option<String> = selected_el.clone().or_else(|| if dragging { None } else { self.hover.clone() });
        let routes = self.edge_routes(d);
        let mut edge_paints = vec![];
        let mut labels = vec![];
        for (edge, route) in d.edges.iter().zip(routes) {
            let Some(route) = route else { continue };
            let points: Vec<(f32, f32)> = route.points.iter().map(|&p| self.to_screen(p)).collect();
            let selected = selected_rel.as_ref().is_some_and(|r| edge.relationship_ids.contains(r));
            let tone = match &spotlight {
                Some(id) if edge.source == *id || edge.target == *id => Tone::Hot,
                Some(_) if !selected => Tone::Dim,
                _ => Tone::Normal,
            };
            edge_paints.push(EdgePaint { points, selected, tone });
            labels.push((self.to_screen(route.label), edge.clone(), selected, tone == Tone::Dim));
        }
        // Dim arrows first and highlighted ones last, so they end up on top.
        edge_paints.sort_by(|a, b| (a.selected, a.tone).partial_cmp(&(b.selected, b.tone)).unwrap_or(std::cmp::Ordering::Equal));

        // Database bodies are painted, since a div can't be a cylinder.
        let mut cylinders = vec![];
        for (id, x, y) in &nodes {
            let Some(e) = self.ws.element(id) else { continue };
            if e.shape == Shape::Database && e.kind != Kind::Person {
                let (bg, _) = node_colors(e);
                let ring = if selected_el.as_deref() == Some(id.as_str()) {
                    Some(SELECT)
                } else if self.hover.as_deref() == Some(id.as_str()) && !(dragging && !connecting) {
                    Some(ACCENT)
                } else {
                    None
                };
                cylinders.push((*x, *y, bg, ring));
            }
        }

        let preview = match &self.drag {
            Drag::Connect { source, at } => self
                .ws
                .position(f, source)
                .map(|p| (self.to_screen((p.x + NODE_W / 2.0, p.y + NODE_H / 2.0)), *at)),
            _ => None,
        };

        let pan = self.pan;
        let origin = self.origin.clone();
        let paint = canvas(
            move |bounds, _, _| {
                origin.set((f32::from(bounds.origin.x), f32::from(bounds.origin.y)));
            },
            move |bounds, _, window, _| {
                let o = bounds.origin;
                let pt = |x: f32, y: f32| point(o.x + px(x), o.y + px(y));
                let (w, h) = (f32::from(bounds.size.width), f32::from(bounds.size.height));

                // Dot grid.
                let mut step = 24.0 * z;
                while step < 12.0 {
                    step *= 2.0;
                }
                let r = (1.6 * z.sqrt()).clamp(1.0, 2.2);
                let mut x = pan.0.rem_euclid(step);
                while x < w {
                    let mut y = pan.1.rem_euclid(step);
                    while y < h {
                        window.paint_quad(
                            fill(gpui::Bounds::new(pt(x - r / 2.0, y - r / 2.0), size(px(r), px(r))), rgb_of(GRID_DOT))
                                .corner_radii(px(r / 2.0)),
                        );
                        y += step;
                    }
                    x += step;
                }

                // Relationships: dashed elbows with rounded corners, a dot at the
                // source and a filled arrowhead at the target.
                let az = z.clamp(0.6, 1.3);
                let dist = |a: (f32, f32), b: (f32, f32)| ((a.0 - b.0).powi(2) + (a.1 - b.1).powi(2)).sqrt().max(0.001);
                for e in &edge_paints {
                    let color = if e.selected {
                        rgb_of(SELECT)
                    } else {
                        match e.tone {
                            Tone::Hot => rgb_of(ACCENT),
                            Tone::Normal => rgb_of(EDGE),
                            Tone::Dim => rgb_of(EDGE_DIM),
                        }
                    };
                    let width = if e.selected { 2.4 } else if e.tone == Tone::Hot { 2.2 } else { 1.6 };
                    let n = e.points.len();
                    if n < 2 {
                        continue;
                    }
                    let (last, prev) = (e.points[n - 1], e.points[n - 2]);
                    let len = dist(last, prev);
                    if len < 2.0 {
                        continue;
                    }
                    let (ux, uy) = ((last.0 - prev.0) / len, (last.1 - prev.1) / len);
                    let head = 12.0 * az;
                    let mut pts = e.points.clone();
                    pts[n - 1] = (last.0 - ux * head * 0.8, last.1 - uy * head * 0.8);
                    let mut line = PathBuilder::stroke(px(width)).dash_array(&[px(7.0 * az), px(5.0 * az)]);
                    line.move_to(pt(pts[0].0, pts[0].1));
                    for i in 1..n {
                        let p = pts[i];
                        if i + 1 < n {
                            let (before, after) = (pts[i - 1], pts[i + 1]);
                            let (d1, d2) = (dist(before, p), dist(p, after));
                            let r = (10.0 * az).min(d1 / 2.0).min(d2 / 2.0);
                            let a = (p.0 + (before.0 - p.0) / d1 * r, p.1 + (before.1 - p.1) / d1 * r);
                            let b = (p.0 + (after.0 - p.0) / d2 * r, p.1 + (after.1 - p.1) / d2 * r);
                            line.line_to(pt(a.0, a.1));
                            line.curve_to(pt(b.0, b.1), pt(p.0, p.1));
                        } else {
                            line.line_to(pt(p.0, p.1));
                        }
                    }
                    if let Ok(path) = line.build() {
                        window.paint_path(path, color);
                    }
                    let dot = 3.2 * az;
                    window.paint_quad(
                        fill(
                            gpui::Bounds::new(pt(e.points[0].0 - dot, e.points[0].1 - dot), size(px(dot * 2.0), px(dot * 2.0))),
                            color,
                        )
                        .corner_radii(px(dot)),
                    );
                    let (nx, ny) = (-uy, ux);
                    let half = 5.5 * az;
                    let mut tip = PathBuilder::fill();
                    tip.move_to(pt(last.0, last.1));
                    tip.line_to(pt(last.0 - ux * head + nx * half, last.1 - uy * head + ny * half));
                    tip.line_to(pt(last.0 - ux * head - nx * half, last.1 - uy * head - ny * half));
                    tip.close();
                    if let Ok(path) = tip.build() {
                        window.paint_path(path, color);
                    }
                }

                // Database cylinders.
                for (x, y, bg, ring) in &cylinders {
                    let (cw, ch) = (NODE_W * z, NODE_H * z);
                    let ry = CAP * z;
                    let rx = cw / 2.0;
                    let body = |b: &mut PathBuilder| {
                        b.move_to(pt(*x, y + ry));
                        b.line_to(pt(*x, y + ch - ry));
                        b.arc_to(point(px(rx), px(ry)), px(0.0), false, false, pt(x + cw, y + ch - ry));
                        b.line_to(pt(x + cw, y + ry));
                        b.arc_to(point(px(rx), px(ry)), px(0.0), false, false, pt(*x, y + ry));
                        b.close();
                    };
                    let mut b = PathBuilder::fill();
                    body(&mut b);
                    if let Ok(path) = b.build() {
                        window.paint_path(path, rgb_of(*bg));
                    }
                    let ellipse = |b: &mut PathBuilder| {
                        b.move_to(pt(*x, y + ry));
                        b.arc_to(point(px(rx), px(ry)), px(0.0), false, true, pt(x + cw, y + ry));
                        b.arc_to(point(px(rx), px(ry)), px(0.0), false, true, pt(*x, y + ry));
                        b.close();
                    };
                    let mut cap = PathBuilder::fill();
                    ellipse(&mut cap);
                    if let Ok(path) = cap.build() {
                        window.paint_path(path, shade(*bg, 0.18));
                    }
                    let stroke_color = match ring {
                        Some(c) => rgb_of(*c),
                        None => shade(*bg, 0.3),
                    };
                    let width = if ring.is_some() { 2.0 } else { 1.0 };
                    let mut s = PathBuilder::stroke(px(width));
                    body(&mut s);
                    if let Ok(path) = s.build() {
                        window.paint_path(path, stroke_color);
                    }
                    let mut s = PathBuilder::stroke(px(width));
                    ellipse(&mut s);
                    if let Ok(path) = s.build() {
                        window.paint_path(path, stroke_color);
                    }
                }

                // Connection being drawn.
                if let Some((a, b)) = preview {
                    let mut line = PathBuilder::stroke(px(2.0)).dash_array(&[px(6.0), px(4.0)]);
                    line.move_to(pt(a.0, a.1));
                    line.line_to(pt(b.0, b.1));
                    if let Ok(path) = line.build() {
                        window.paint_path(path, rgb_of(ACCENT));
                    }
                }
            },
        )
        .absolute()
        .top_0()
        .left_0()
        .size_full();

        let mut root = div()
            .id("canvas")
            .relative()
            .flex_1()
            .min_w_0()
            .h_full()
            .overflow_hidden()
            .bg(rgb_of(CANVAS))
            .key_context(shortcuts::CANVAS)
            .track_focus(&self.canvas_focus)
            .cursor(match self.drag {
                Drag::Pan { .. } => gpui::CursorStyle::ClosedHand,
                Drag::Connect { .. } => gpui::CursorStyle::Crosshair,
                _ => gpui::CursorStyle::Arrow,
            })
            .on_mouse_down(MouseButton::Left, cx.listener(Self::mouse_down))
            .on_mouse_move(cx.listener(Self::mouse_move))
            .on_mouse_up(MouseButton::Left, cx.listener(Self::mouse_up))
            .on_mouse_up_out(MouseButton::Left, cx.listener(Self::mouse_up))
            .on_scroll(cx.listener(Self::scroll));

        // Boundary around the focus element's insides.
        if let Some(focus_el) = f.and_then(|id| self.ws.element(id)) {
            let inner: Vec<&(String, f32, f32)> = nodes.iter().filter(|(id, _, _)| d.inner.contains(id)).collect();
            let (x0, y0, x1, y1) = if inner.is_empty() {
                let c = self.to_screen((NODE_W / 2.0, NODE_H / 2.0));
                (c.0 - 220.0 * z, c.1 - 140.0 * z, c.0 + 220.0 * z, c.1 + 140.0 * z)
            } else {
                let mut b = (f32::MAX, f32::MAX, f32::MIN, f32::MIN);
                for (id, x, y) in &inner {
                    let head = if self.ws.element(id).is_some_and(|e| e.kind == Kind::Person) { HEAD * z } else { 0.0 };
                    b = (b.0.min(*x), b.1.min(*y - head), b.2.max(x + NODE_W * z), b.3.max(y + NODE_H * z));
                }
                (b.0 - 36.0 * z, b.1 - 58.0 * z, b.2 + 36.0 * z, b.3 + 36.0 * z)
            };
            root = root.child(
                div()
                    .absolute()
                    .left(px(x0))
                    .top(px(y0))
                    .w(px(x1 - x0))
                    .h(px(y1 - y0))
                    .rounded(px(16.0 * z))
                    .border_2()
                    .border_dashed()
                    .border_color(rgba_of(0x8fa3c4, 0.45))
                    .bg(rgba_of(0x5aa9ff, 0.035))
                    .child(
                        div()
                            .absolute()
                            .left(px(16.0 * z))
                            .top(px(12.0 * z))
                            .flex()
                            .flex_col()
                            .child(
                                div()
                                    .text_size(px(15.0 * z))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(rgb_of(TEXT))
                                    .child(focus_el.name.clone()),
                            )
                            .child(
                                div()
                                    .text_size(px(11.0 * z))
                                    .text_color(rgb_of(TEXT_MUTED))
                                    .child(type_line(focus_el)),
                            ),
                    ),
            );
        }

        root = root.child(paint);

        for (id, x, y) in &nodes {
            if let Some(e) = self.ws.element(id) {
                let selected = selected_el.as_deref() == Some(id.as_str());
                let hovered = self.hover.as_deref() == Some(id.as_str());
                root = root.child(self.render_node(e, *x, *y, z, selected, hovered, connecting));
            }
        }

        for ((mx, my), edge, selected, dim) in labels {
            if edge.description.is_empty() && edge.technology.is_empty() {
                continue;
            }
            let w = 190.0 * z;
            let (_, lh) = Self::label_size(&edge);
            root = root.child(
                div()
                    .absolute()
                    .left(px(mx - w / 2.0))
                    .top(px(my - lh / 2.0 * z))
                    .w(px(w))
                    .h(px(lh * z))
                    .flex()
                    .justify_center()
                    .items_center()
                    .when(dim, |s| s.opacity(0.35))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .items_center()
                            .px(px(7.0 * z))
                            .py(px(3.0 * z))
                            .rounded(px(6.0 * z))
                            .bg(rgba_of(CANVAS, 0.92))
                            .border_1()
                            .border_color(if selected { rgb_of(SELECT) } else { rgba_of(EDGE, 0.0) })
                            .when(!edge.description.is_empty(), |s| {
                                s.child(
                                    div()
                                        .text_size(px(12.0 * z))
                                        .text_color(rgb_of(TEXT))
                                        .text_center()
                                        .line_clamp(2)
                        .text_ellipsis()
                                        .child(edge.description.clone()),
                                )
                            })
                            .when(!edge.technology.is_empty(), |s| {
                                s.child(
                                    div()
                                        .text_size(px(10.5 * z))
                                        .text_color(rgb_of(TEXT_MUTED))
                                        .child(format!("[{}]", edge.technology)),
                                )
                            }),
                    ),
            );
        }

        // "+" connect handle.
        if !dragging {
            let owners = [self.hover.clone(), selected_el.clone()];
            for owner in owners.iter().flatten() {
                if d.nodes.contains(owner)
                    && let Some(c) = self.handle_center(owner)
                {
                    root = root.child(
                        div()
                            .absolute()
                            .left(px(c.0 - 10.0))
                            .top(px(c.1 - 10.0))
                            .size(px(20.0))
                            .rounded_full()
                            .bg(rgb_of(ACCENT))
                            .border_2()
                            .border_color(rgb_of(CANVAS))
                            .flex()
                            .items_center()
                            .justify_center()
                            .text_size(px(14.0))
                            .font_weight(FontWeight::BOLD)
                            .text_color(rgb_of(0x08111f))
                            .child("+"),
                    );
                    break;
                }
            }
        }

        // Empty state.
        if d.nodes.is_empty() {
            let (title, hint) = match f.and_then(|id| self.ws.element(id)) {
                None => ("Start your model", "Add a person or a software system from the left panel."),
                Some(e) if e.kind == Kind::SoftwareSystem => {
                    ("No containers yet", "Add the apps, services and databases this system is made of.")
                }
                Some(e) if e.kind == Kind::Container => {
                    ("No components yet", "Add the main modules inside this container.")
                }
                Some(_) => ("No code yet", "Add the classes, interfaces or functions this component is made of."),
            };
            root = root.child(
                div()
                    .absolute()
                    .top_0()
                    .left_0()
                    .size_full()
                    .flex()
                    .flex_col()
                    .items_center()
                    .justify_center()
                    .gap(px(6.0))
                    .child(div().text_size(px(17.0)).font_weight(FontWeight::SEMIBOLD).child(title))
                    .child(div().text_color(rgb_of(TEXT_MUTED)).child(hint)),
            );
        }

        // Status strip.
        root = root.child(
            div()
                .absolute()
                .left(px(14.0))
                .bottom(px(12.0))
                .flex()
                .items_center()
                .gap(px(10.0))
                .text_size(px(11.5))
                .text_color(rgb_of(TEXT_FAINT))
                .child(
                    div()
                        .px(px(8.0))
                        .py(px(3.0))
                        .rounded(px(6.0))
                        .bg(rgb_of(PANEL))
                        .border_1()
                        .border_color(rgb_of(BORDER))
                        .text_color(rgb_of(TEXT_MUTED))
                        .child(format!("{:.0}%", z * 100.0)),
                )
                .child("Drag the background to pan · Scroll to zoom · Double-click a box to open it · Drag + to connect"),
        );

        if let Some((level, msg)) = &self.toast {
            let level = *level;
            let color = match level {
                Level::Info => None,
                Level::Warning => Some(SELECT),
                Level::Error => Some(DANGER),
            };
            let toast = div()
                .id("toast")
                .max_w(px(720.0))
                .flex()
                .items_center()
                .gap(px(10.0))
                .px(px(14.0))
                .py(px(8.0))
                .rounded(px(8.0))
                .bg(rgb_of(PANEL_RAISED))
                .border_1()
                .border_color(color.map_or(rgb_of(BORDER_STRONG), |c| rgba_of(c, 0.7)))
                .shadow(shadow(1.0, true))
                .when_some(color, |s, c| s.child(div().flex_none().size(px(8.0)).rounded(px(999.0)).bg(rgb_of(c))))
                .child(div().min_w_0().child(msg.clone()))
                .when(level != Level::Info, |s| {
                    s.cursor_pointer()
                        .child(div().flex_none().text_size(px(11.5)).text_color(rgb_of(TEXT_FAINT)).child("View all"))
                        .child(
                            div()
                                .id("toast-close")
                                .flex_none()
                                .px(px(4.0))
                                .text_color(rgb_of(TEXT_FAINT))
                                .hover(|s| s.text_color(rgb_of(TEXT)))
                                .child("×")
                                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                    this.toast = None;
                                    cx.stop_propagation();
                                    cx.notify();
                                })),
                        )
                        .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                            this.toast = None;
                            if !this.errors_open {
                                this.toggle_errors(cx);
                            }
                        }))
                });
            root = root.child(div().absolute().bottom(px(44.0)).left_0().w_full().flex().justify_center().child(toast));
        }

        root
    }

    #[allow(clippy::too_many_arguments)]
    fn render_node(&self, e: &Element, x: f32, y: f32, z: f32, selected: bool, hovered: bool, connecting: bool) -> AnyElement {
        let (bg, fg) = node_colors(e);
        let (w, h) = (NODE_W * z, NODE_H * z);
        let ring = if selected {
            Some(rgb_of(SELECT))
        } else if hovered && (connecting || matches!(self.drag, Drag::None)) {
            Some(rgb_of(ACCENT))
        } else {
            None
        };
        let children = self.ws.child_count(&e.id);
        let child_kind = e.kind.child_kind();

        let content = div()
            .size_full()
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .gap(px(4.0 * z))
            .px(px(14.0 * z))
            .text_color(rgb_of(fg))
            .when_some(self.icon_image(e.icon.as_deref()), |s, image| {
                s.child(
                    div()
                        .flex_none()
                        .size(px(30.0 * z))
                        .p(px(3.0 * z))
                        .rounded(px(7.0 * z))
                        .bg(rgb_of(0xffffff))
                        .child(img(image).size_full()),
                )
            })
            .child(
                div()
                    .text_size(px(15.0 * z))
                    .line_height(px(19.0 * z))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_center()
                    .line_clamp(2)
                        .text_ellipsis()
                    .child(e.name.clone()),
            )
            .child(
                div()
                    .text_size(px(10.5 * z))
                    .line_height(px(13.0 * z))
                    .opacity(0.78)
                    .text_center()
                    .line_clamp(1)
                        .text_ellipsis()
                    .child(type_line(e)),
            )
            .when(!e.description.is_empty(), |s| {
                s.child(
                    div()
                        .mt(px(2.0 * z))
                        .text_size(px(11.5 * z))
                        .line_height(px(15.0 * z))
                        .opacity(0.92)
                        .text_center()
                        .line_clamp(if children > 0 || e.icon.is_some() { 2 } else { 3 })
                        .text_ellipsis()
                        .child(e.description.clone()),
                )
            })
            .when(children > 0, |s| {
                let kind = child_kind.map(|k| k.plural()).unwrap_or("items");
                s.child(
                    div()
                        .mt(px(3.0 * z))
                        .px(px(7.0 * z))
                        .py(px(1.0 * z))
                        .rounded(px(999.0))
                        .bg(rgba_of(0x000000, 0.2))
                        .text_size(px(10.0 * z))
                        .font_weight(FontWeight::MEDIUM)
                        .child(format!("{children} {kind}  ›")),
                )
            });

        match (e.kind, e.shape) {
            (Kind::Person, _) => {
                let head = 64.0 * z;
                let border = ring.unwrap_or(shade(bg, 0.25));
                let bw = if ring.is_some() { 2.0 } else { 1.0 };
                div()
                    .absolute()
                    .left(px(x))
                    .top(px(y - HEAD * z))
                    .w(px(w))
                    .h(px(h + HEAD * z))
                    .child(
                        div()
                            .absolute()
                            .left(px((w - head) / 2.0))
                            .top_0()
                            .size(px(head))
                            .rounded_full()
                            .bg(shade(bg, 0.06))
                            .border(px(bw))
                            .border_color(border)
                            .shadow(shadow(z, selected)),
                    )
                    .child(
                        div()
                            .absolute()
                            .left_0()
                            .top(px(HEAD * z))
                            .w(px(w))
                            .h(px(h))
                            .rounded(px(34.0 * z))
                            .bg(rgb_of(bg))
                            .border(px(bw))
                            .border_color(border)
                            .shadow(shadow(z, selected))
                            .child(content),
                    )
                    .into_any_element()
            }
            (_, Shape::Database) => div()
                .absolute()
                .left(px(x))
                .top(px(y))
                .w(px(w))
                .h(px(h))
                .pt(px(CAP * 2.0 * z - 4.0 * z))
                .child(content)
                .into_any_element(),
            _ => {
                let radius = match e.kind {
                    Kind::SoftwareSystem => 12.0,
                    Kind::Container => 10.0,
                    _ => 8.0,
                };
                div()
                    .absolute()
                    .left(px(x))
                    .top(px(y))
                    .w(px(w))
                    .h(px(h))
                    .rounded(px(radius * z))
                    .bg(rgb_of(bg))
                    .border(px(if ring.is_some() { 2.0 } else { 1.0 }))
                    .border_color(ring.unwrap_or(shade(bg, 0.25)))
                    .when(e.external, |s| s.border_dashed())
                    .shadow(shadow(z, selected))
                    .child(content)
                    .into_any_element()
            }
        }
    }

    fn render_inspector(&self, d: &Diagram, cx: &mut Context<Self>) -> impl IntoElement {
        let field = |label: &'static str, input: Entity<TextInput>| {
            div().flex().flex_col().gap(px(6.0)).child(section_label(label)).child(input)
        };

        let body: AnyElement = match &self.selection {
            Selection::Element(id) => match self.ws.element(id) {
                Some(e) => self.inspect_element(e, d, field, cx).into_any_element(),
                None => div().into_any_element(),
            },
            Selection::Relationship(id) => match self.ws.relationship(id) {
                Some(r) => {
                    let (src, tgt) = (r.source.clone(), r.target.clone());
                    let rid = r.id.clone();
                    let drawn_as = d.edges.iter().find(|e| e.relationship_ids.contains(&rid));
                    let note = drawn_as.filter(|e| e.implied).map(|e| {
                        format!(
                            "Shown here between {} and {}, because they contain the elements this relationship connects.",
                            self.ws.name_of(&e.source),
                            self.ws.name_of(&e.target)
                        )
                    });
                    let endpoint = |id: String, role: &'static str, cx: &mut Context<Self>| {
                        let e = self.ws.element(&id).cloned();
                        div()
                            .id(SharedString::from(format!("ep-{role}")))
                            .flex()
                            .items_center()
                            .gap(px(10.0))
                            .p(px(10.0))
                            .rounded(px(8.0))
                            .bg(rgb_of(PANEL_RAISED))
                            .border_1()
                            .border_color(rgb_of(BORDER))
                            .cursor_pointer()
                            .hover(|s| s.border_color(rgba_of(ACCENT, 0.6)))
                            .when_some(e.clone(), |s, e| s.child(swatch(e.kind, e.external, e.shape, 14.0)))
                            .child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .min_w_0()
                                    .child(div().text_size(px(10.5)).text_color(rgb_of(TEXT_FAINT)).child(role))
                                    .child(
                                        div()
                                            .truncate()
                                            .font_weight(FontWeight::MEDIUM)
                                            .child(e.map(|e| e.name).unwrap_or_default()),
                                    ),
                            )
                            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| this.reveal(&id, cx)))
                    };
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(16.0))
                        .child(self.inspector_header("Relationship", None))
                        .child(
                            div()
                                .flex()
                                .flex_col()
                                .gap(px(6.0))
                                .child(endpoint(src, "FROM", cx))
                                .child(div().pl(px(16.0)).text_color(rgb_of(TEXT_FAINT)).child("↓"))
                                .child(endpoint(tgt, "TO", cx)),
                        )
                        .child(field("DESCRIPTION", self.desc_input.clone()))
                        .child(field("TECHNOLOGY / PROTOCOL", self.tech_input.clone()))
                        .when_some(note, |s, note| {
                            s.child(
                                div()
                                    .p(px(10.0))
                                    .rounded(px(8.0))
                                    .bg(rgba_of(ACCENT, 0.08))
                                    .text_size(px(12.0))
                                    .text_color(rgb_of(TEXT_MUTED))
                                    .child(note),
                            )
                        })
                        .child(
                            div()
                                .flex()
                                .gap(px(8.0))
                                .child(button("reverse", "Reverse direction", cx, move |this, _, cx| {
                                    this.push_undo();
                                    if let Some(r) = this.ws.relationship_mut(&rid) {
                                        std::mem::swap(&mut r.source, &mut r.target);
                                    }
                                    cx.notify();
                                }))
                                .child(
                                    button("delete-rel", "Delete", cx, |this, w, cx| {
                                        this.delete_selection(&DeleteSelection, w, cx)
                                    })
                                    .text_color(rgb_of(DANGER)),
                                ),
                        )
                        .into_any_element()
                }
                None => div().into_any_element(),
            },
            Selection::None => {
                let (level, level_name) = self.level();
                let mut counts = div().flex().flex_col().gap(px(6.0));
                for (kind, n) in self.ws.counts() {
                    counts = counts.child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(10.0))
                            .child(swatch(kind, false, Shape::Box, 12.0))
                            .child(div().flex_1().text_color(rgb_of(TEXT_MUTED)).child(kind.label()))
                            .child(div().font_weight(FontWeight::SEMIBOLD).child(n.to_string())),
                    );
                }
                let shortcuts: [(&str, Option<String>); 7] = [
                    ("Add from the palette", Some("1 – 4".into())),
                    ("Open a system, container or component", shortcuts::display_for(&OpenSelected, cx)),
                    ("Go up a level", shortcuts::display_for(&GoUp, cx)),
                    ("Select next box", shortcuts::display_for(&SelectNext, cx)),
                    ("Move the selected box", Some("← ↑ → ↓".into())),
                    ("Rename", shortcuts::display_for(&Rename, cx)),
                    ("Fit to screen", shortcuts::display_for(&FitView, cx)),
                ];
                let mut keys = div().flex().flex_col().gap(px(7.0));
                for (what, key) in shortcuts {
                    keys = keys.child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap(px(8.0))
                            .text_size(px(12.0))
                            .child(div().text_color(rgb_of(TEXT_MUTED)).child(what))
                            .child(div().text_color(rgb_of(TEXT_FAINT)).whitespace_nowrap().child(key.unwrap_or_default())),
                    );
                }
                let all_key = shortcuts::display_for(&ShowShortcuts, cx).unwrap_or_default();
                keys = keys.child(
                    button("all-shortcuts", format!("All keyboard shortcuts  ·  {all_key}"), cx, |this, w, cx| {
                        this.show_shortcuts(&ShowShortcuts, w, cx)
                    })
                    .mt(px(4.0)),
                );
                div()
                    .flex()
                    .flex_col()
                    .gap(px(16.0))
                    .child(self.inspector_header("Workspace", None))
                    .child(field("NAME", self.name_input.clone()))
                    .child(field("DESCRIPTION", self.desc_input.clone()))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(10.0))
                            .p(px(12.0))
                            .rounded(px(10.0))
                            .bg(rgb_of(PANEL_RAISED))
                            .border_1()
                            .border_color(rgb_of(BORDER))
                            .child(section_label("IN THIS MODEL"))
                            .child(counts)
                            .child(
                                div()
                                    .text_size(px(12.0))
                                    .text_color(rgb_of(TEXT_FAINT))
                                    .child(format!(
                                        "{} relationships · viewing {level}, {level_name}",
                                        self.ws.relationships.len()
                                    )),
                            ),
                    )
                    .child(div().flex().flex_col().gap(px(10.0)).child(section_label("SHORTCUTS")).child(keys))
                    .into_any_element()
            }
        };

        div()
            .id("inspector")
            .flex_none()
            .w(px(INSPECTOR_W))
            .h_full()
            .overflow_y_scroll()
            .bg(rgb_of(PANEL))
            .border_l_1()
            .border_color(rgb_of(BORDER))
            .p(px(16.0))
            .child(body)
    }

    fn inspector_header(&self, title: &str, el: Option<&Element>) -> impl IntoElement {
        div()
            .flex()
            .items_center()
            .gap(px(10.0))
            .when_some(el, |s, e| s.child(swatch(e.kind, e.external, e.shape, 16.0)))
            .child(div().text_size(px(16.0)).font_weight(FontWeight::SEMIBOLD).child(title.to_string()))
            .when(el.is_some_and(|e| e.external), |s| {
                s.child(
                    div()
                        .px(px(7.0))
                        .py(px(1.0))
                        .rounded(px(999.0))
                        .bg(rgba_of(EXTERNAL, 0.35))
                        .text_size(px(11.0))
                        .text_color(rgb_of(TEXT_MUTED))
                        .child("External"),
                )
            })
    }

    fn inspect_element(
        &self,
        e: &Element,
        d: &Diagram,
        field: impl Fn(&'static str, Entity<TextInput>) -> Div,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let id = e.id.clone();
        let kind = e.kind;

        let toggle = |label: &'static str, on: bool, key: &'static str, cx: &mut Context<Self>, f: Box<dyn Fn(&mut Element)>| {
            let id = id.clone();
            div()
                .id(key)
                .flex()
                .items_center()
                .justify_between()
                .cursor_pointer()
                .child(div().text_color(rgb_of(TEXT_MUTED)).child(label))
                .child(
                    div()
                        .w(px(34.0))
                        .h(px(20.0))
                        .rounded_full()
                        .p(px(2.0))
                        .flex()
                        .when(on, |s| s.justify_end().bg(rgb_of(ACCENT)))
                        .when(!on, |s| s.bg(rgb_of(BORDER_STRONG)))
                        .child(div().size(px(16.0)).rounded_full().bg(rgb_of(0xffffff))),
                )
                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                    this.push_undo();
                    if let Some(e) = this.ws.element_mut(&id) {
                        f(e);
                    }
                    cx.notify();
                }))
        };

        let mut col = div()
            .flex()
            .flex_col()
            .gap(px(16.0))
            .child(self.inspector_header(kind.label(), Some(e)))
            .child(field("NAME", self.name_input.clone()))
            .child(field("DESCRIPTION", self.desc_input.clone()));
        if kind.has_technology() {
            col = col.child(field("TECHNOLOGY", self.tech_input.clone()));
        }
        if kind.can_be_external() {
            col = col.child(toggle(
                "Outside your organisation",
                e.external,
                "toggle-external",
                cx,
                Box::new(|e: &mut Element| e.external = !e.external),
            ));
        }
        if kind == Kind::Container {
            col = col.child(toggle(
                "Draw as a database",
                e.shape == Shape::Database,
                "toggle-db",
                cx,
                Box::new(|e: &mut Element| {
                    e.shape = if e.shape == Shape::Database { Shape::Box } else { Shape::Database }
                }),
            ));
        }

        col = col.child(self.icon_picker(e.icon.clone(), cx));

        let mut actions = div().flex().flex_wrap().gap(px(8.0));
        if let Some(child) = kind.child_kind() {
            let target = id.clone();
            actions = actions.child(
                button("open-diagram", format!("Open {} diagram", child.label().to_lowercase()), cx, move |this, _, cx| {
                    this.navigate(Some(target.clone()), cx)
                })
                .bg(rgba_of(ACCENT, 0.16))
                .border_color(rgba_of(ACCENT, 0.45)),
            );
        }
        let pinned = self
            .ws
            .layouts
            .get(&c4_core::model::view_key(self.focus.as_deref()))
            .is_some_and(|l| l.contains_key(&id));
        if self.focus.is_some() && !d.inner.contains(&id) && pinned {
            let target = id.clone();
            actions = actions.child(button("hide", "Hide from diagram", cx, move |this, _, cx| {
                this.push_undo();
                let f = this.focus.clone();
                this.ws.hide_from_view(f.as_deref(), &target);
                this.select(Selection::None, cx);
            }));
        }
        actions = actions.child(
            button("delete-el", "Delete", cx, |this, w, cx| this.delete_selection(&DeleteSelection, w, cx))
                .text_color(rgb_of(DANGER)),
        );
        col = col.child(actions);

        // Relationships in and out of this element.
        let mut rels = div().flex().flex_col().gap(px(4.0));
        let mut count = 0;
        for r in &self.ws.relationships {
            // Include relationships of everything nested inside, since
            // those are what this element's lines are drawn from.
            let inside = |x: &str| x == id || self.ws.is_ancestor(&id, x);
            let (arrow, other, via) = match (inside(&r.source), inside(&r.target)) {
                (true, false) => ("→", &r.target, &r.source),
                (false, true) => ("←", &r.source, &r.target),
                _ => continue,
            };
            let via = (*via != id).then(|| format!("via {}", self.ws.name_of(via)));
            count += 1;
            let rid = r.id.clone();
            rels = rels.child(
                div()
                    .id(SharedString::from(format!("rel-{rid}")))
                    .flex()
                    .flex_col()
                    .gap(px(1.0))
                    .px(px(10.0))
                    .py(px(7.0))
                    .rounded(px(7.0))
                    .bg(rgb_of(PANEL_RAISED))
                    .cursor_pointer()
                    .hover(|s| s.bg(shade(PANEL_RAISED, 0.06)))
                    .child(
                        div()
                            .flex()
                            .gap(px(6.0))
                            .child(div().text_color(rgb_of(ACCENT)).child(arrow))
                            .child(div().truncate().font_weight(FontWeight::MEDIUM).child(self.ws.name_of(other))),
                    )
                    .when(!r.description.is_empty(), |s| {
                        s.child(
                            div()
                                .text_size(px(11.5))
                                .text_color(rgb_of(TEXT_MUTED))
                                .truncate()
                                .child(r.description.clone()),
                        )
                    })
                    .when_some(via, |s, via| {
                        s.child(div().text_size(px(10.5)).text_color(rgb_of(TEXT_FAINT)).truncate().child(via))
                    })
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        this.select(Selection::Relationship(rid.clone()), cx)
                    })),
            );
        }
        col.child(
            div()
                .flex()
                .flex_col()
                .gap(px(8.0))
                .child(section_label("RELATIONSHIPS"))
                .child(if count == 0 {
                    div()
                        .text_size(px(12.0))
                        .text_color(rgb_of(TEXT_FAINT))
                        .child("None yet. Drag the + handle onto another element.")
                } else {
                    rels
                }),
        )
    }
}

