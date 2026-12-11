//! Lua customization, in the spirit of Neovim's init.lua.
//!
//! At startup (and whenever the file changes) the app runs the user's
//! `init.lua`. It can rebind keys (`c4.keymap.set/del`), add commands to the
//! command palette, with an optional menu entry and shortcut (`c4.command`), and react to events (`c4.on`).
//!
//! Commands and hooks get a `ctx` object to read and edit the model. Each
//! run works on a copy: when it finishes the copy replaces the model as one
//! undo step, and when it fails (or runs too long) nothing changes.

use std::{
    cell::RefCell,
    collections::HashMap,
    path::{Path, PathBuf},
    rc::Rc,
    time::{Duration, Instant, SystemTime},
};

use c4_core::{
    dsl, mermaid,
    model::{Element, Kind, Relationship, Shape, Workspace},
    ops,
};
use mlua::{Function, HookTriggers, Lua, RegistryKey, Table, Value, VmState};

use crate::shortcuts::{self, Bind, Custom, CustomCommand, Key, Target};

/// Runs a Lua function registered by `init.lua`.
#[derive(Clone, PartialEq, Debug, gpui::Action)]
#[action(namespace = c4, no_json)]
pub struct RunScript {
    pub id: usize,
}

/// How long one command, hook or config load may run.
const TIME_LIMIT: Duration = Duration::from_secs(3);

/// Events scripts can hook with `c4.on`.
pub const EVENTS: &[(&str, &str)] = &[
    ("open", "after a model file is opened (argument: its path)"),
    ("save", "after the model is saved (argument: its path)"),
];

/// Where the config lives: `$C4STUDIO_CONFIG`, else
/// `~/.config/c4studio/init.lua` (or `$XDG_CONFIG_HOME/…`) on macOS and Linux,
/// `%APPDATA%\c4studio\init.lua` on Windows.
pub fn config_path() -> PathBuf {
    if let Some(p) = std::env::var_os("C4STUDIO_CONFIG") {
        return p.into();
    }
    let base = if cfg!(windows) {
        dirs::config_dir()
    } else {
        std::env::var_os("XDG_CONFIG_HOME")
            .map(PathBuf::from)
            .filter(|p| p.is_absolute())
            .or_else(|| dirs::home_dir().map(|h| h.join(".config")))
    };
    base.unwrap_or_else(|| PathBuf::from(".")).join("c4studio").join("init.lua")
}

/// A commented starter config, written when the user first opens it.
pub const STARTER_CONFIG: &str = include_str!("starter.lua");

/// The editor state a script sees and changes.
#[derive(Clone, Debug, PartialEq)]
pub enum HostSelection {
    None,
    Element(String),
    Relationship(String),
}

pub struct Host {
    pub ws: Workspace,
    pub focus: Option<String>,
    pub selection: HostSelection,
    pub model_path: Option<PathBuf>,
    // What the script asked for, applied by the editor afterwards.
    pub notices: Vec<String>,
    pub navigate: Option<Option<String>>,
    pub select: Option<HostSelection>,
}

impl Host {
    pub fn new(ws: Workspace, focus: Option<String>, selection: HostSelection, model_path: Option<PathBuf>) -> Self {
        Self { ws, focus, selection, model_path, notices: vec![], navigate: None, select: None }
    }
}

/// What registering functions collect while `init.lua` runs.
#[derive(Default)]
struct Registry {
    custom: Custom,
    scripts: Vec<RegistryKey>,
    hooks: HashMap<String, Vec<RegistryKey>>,
    notices: Vec<String>,
}

pub struct Scripting {
    lua: Lua,
    path: PathBuf,
    mtime: Option<SystemTime>,
    scripts: Vec<RegistryKey>,
    hooks: HashMap<String, Vec<RegistryKey>>,
}

/// The result of loading the config.
pub struct Loaded {
    pub scripting: Scripting,
    pub custom: Custom,
    /// Messages from `c4.notify` while loading.
    pub notices: Vec<String>,
    /// Why loading stopped early. What registered before the error still applies.
    pub error: Option<String>,
}

impl Scripting {
    /// Runs the user's config. Never fails: problems come back in `error`.
    pub fn load() -> Loaded {
        Self::load_from(config_path())
    }

    pub fn load_from(path: PathBuf) -> Loaded {
        let lua = Lua::new();
        let registry = Rc::new(RefCell::new(Registry::default()));
        let mtime = mtime(&path);

        let mut error = install_api(&lua, &registry, &path)
            .and_then(|_| lua.load(include_str!("prelude.lua")).set_name("@prelude.lua").exec())
            .err()
            .map(|e| format!("internal error in the Lua prelude: {}", tidy(&e)));

        if error.is_none() && path.exists() {
            let result = std::fs::read_to_string(&path)
                .map_err(|e| format!("couldn't read {}: {e}", path.display()))
                .and_then(|source| {
                    with_time_limit(&lua, || lua.load(&source).set_name("@init.lua").exec()).map_err(|e| tidy(&e))
                });
            error = result.err();
        }

        let registry = std::mem::take(&mut *registry.borrow_mut());
        Loaded {
            scripting: Scripting { lua, path, mtime, scripts: registry.scripts, hooks: registry.hooks },
            custom: registry.custom,
            notices: registry.notices,
            error,
        }
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    /// True when `init.lua` was created, changed or deleted since it was loaded.
    pub fn changed_on_disk(&self) -> bool {
        mtime(&self.path) != self.mtime
    }

    /// How many functions are registered for each event.
    pub fn hook_counts(&self) -> Vec<(&str, usize)> {
        EVENTS.iter().map(|(e, _)| (*e, self.hooks.get(*e).map_or(0, Vec::len))).collect()
    }

    pub fn has_hooks(&self, event: &str) -> bool {
        self.hooks.get(event).is_some_and(|h| !h.is_empty())
    }

    /// Runs a command registered with `c4.command` or `c4.keymap.set`.
    pub fn run_script(&self, id: usize, host: Host) -> Result<Host, String> {
        let key = self.scripts.get(id).ok_or_else(|| format!("no script {id}; was init.lua reloaded?"))?;
        let func: Function = self.lua.registry_value(key).map_err(|e| tidy(&e))?;
        self.run(host, |lua| {
            let run: Function = lua.globals().get("__c4_run")?;
            run.call::<()>(func)
        })
    }

    /// Runs every hook for `event`, in the order they were registered.
    pub fn run_hooks(&self, event: &str, arg: Option<String>, host: Host) -> Result<Host, String> {
        let Some(keys) = self.hooks.get(event) else { return Ok(host) };
        let funcs: Vec<Function> =
            keys.iter().map(|k| self.lua.registry_value(k)).collect::<mlua::Result<_>>().map_err(|e| tidy(&e))?;
        self.run(host, |lua| {
            let run: Function = lua.globals().get("__c4_run")?;
            for f in &funcs {
                run.call::<()>((f.clone(), arg.clone()))?;
            }
            Ok(())
        })
    }

    /// Runs `body` with the host functions available, on a copy of the model.
    fn run(&self, host: Host, body: impl FnOnce(&Lua) -> mlua::Result<()>) -> Result<Host, String> {
        let state = RefCell::new(host);
        let lua = &self.lua;
        let result = lua.scope(|scope| {
            let h = lua.create_table()?;
            let st = &state;

            h.set(
                "get",
                scope.create_function(move |lua, r: String| {
                    let s = st.borrow();
                    match lookup(&s.ws, &r)? {
                        Some(id) => element_table(lua, &s.ws, s.ws.element(&id).unwrap()).map(Value::Table),
                        None => Ok(Value::Nil),
                    }
                })?,
            )?;
            h.set(
                "get_rel",
                scope.create_function(move |lua, id: String| {
                    let s = st.borrow();
                    match s.ws.relationship(&id) {
                        Some(r) => relationship_table(lua, &s.ws, r).map(Value::Table),
                        None => Ok(Value::Nil),
                    }
                })?,
            )?;
            h.set(
                "elements",
                scope.create_function(move |lua, filter: Table| {
                    let s = st.borrow();
                    let kind = filter.get::<Option<String>>("kind")?.map(|k| parse_kind(&k)).transpose()?;
                    let parent = filter.get::<Option<String>>("parent")?.map(|p| resolve(&s.ws, &p)).transpose()?;
                    let name = filter.get::<Option<String>>("name")?.map(|n| n.to_lowercase());
                    let external = filter.get::<Option<bool>>("external")?;
                    let out = lua.create_table()?;
                    for e in s.ws.elements.iter().filter(|e| {
                        kind.is_none_or(|k| e.kind == k)
                            && (parent.is_none() || e.parent == parent)
                            && name.as_ref().is_none_or(|n| e.name.to_lowercase().contains(n))
                            && external.is_none_or(|x| e.external == x)
                    }) {
                        out.push(element_table(lua, &s.ws, e)?)?;
                    }
                    Ok(out)
                })?,
            )?;
            h.set(
                "relationships",
                scope.create_function(move |lua, of: Option<String>| {
                    let s = st.borrow();
                    let of = of.map(|r| resolve(&s.ws, &r)).transpose()?;
                    let inside = |x: &str| of.as_ref().is_none_or(|o| x == o || s.ws.is_ancestor(o, x));
                    let out = lua.create_table()?;
                    for r in s.ws.relationships.iter().filter(|r| match &of {
                        None => true,
                        Some(_) => inside(&r.source) != inside(&r.target),
                    }) {
                        out.push(relationship_table(lua, &s.ws, r)?)?;
                    }
                    Ok(out)
                })?,
            )?;
            h.set(
                "add",
                scope.create_function(move |lua, (kind, name, opts): (String, String, Option<Table>)| {
                    let mut s = st.borrow_mut();
                    let kind = parse_kind(&kind)?;
                    let opts = match opts { Some(t) => t, None => lua.create_table()? };
                    let parent = opts.get::<Option<String>>("parent")?.map(|p| resolve(&s.ws, &p)).transpose()?;
                    let id = ops::add_element(&mut s.ws, kind, &name, parent.as_deref()).map_err(runtime)?;
                    for key in ["description", "technology", "external", "database", "icon"] {
                        let v: Value = opts.get(key)?;
                        if !v.is_nil() {
                            set_element_field(&mut s.ws, &id, key, v)?;
                        }
                    }
                    Ok(id)
                })?,
            )?;
            h.set(
                "set",
                scope.create_function(move |_, (id, key, value): (String, String, Value)| {
                    let mut s = st.borrow_mut();
                    let id = resolve(&s.ws, &id)?;
                    set_element_field(&mut s.ws, &id, &key, value)
                })?,
            )?;
            h.set(
                "set_rel",
                scope.create_function(move |_, (id, key, value): (String, String, Value)| {
                    let mut s = st.borrow_mut();
                    let id = ops::resolve_relationship(&s.ws, &id).map_err(runtime)?;
                    let text = || -> mlua::Result<String> {
                        match &value {
                            Value::Nil => Ok(String::new()),
                            Value::String(t) => Ok(t.to_str()?.to_string()),
                            _ => Err(runtime(format!("{key} must be a string"))),
                        }
                    };
                    let r = s.ws.relationship_mut(&id).unwrap();
                    match key.as_str() {
                        "description" => r.description = text()?,
                        "technology" => r.technology = text()?,
                        _ => return Err(runtime(format!("a relationship's {key} can't be changed (only description and technology)"))),
                    }
                    Ok(())
                })?,
            )?;
            h.set(
                "connect",
                scope.create_function(move |lua, (a, b, opts): (String, String, Option<Table>)| {
                    let mut s = st.borrow_mut();
                    let (a, b) = (resolve(&s.ws, &a)?, resolve(&s.ws, &b)?);
                    let opts = match opts { Some(t) => t, None => lua.create_table()? };
                    let desc: Option<String> = opts.get("description")?;
                    let tech: Option<String> = opts.get("technology")?;
                    let id = s.ws.add_relationship(&a, &b, desc.as_deref().unwrap_or("")).ok_or_else(|| {
                        runtime(format!(
                            "can't connect {} and {}: they're the same element or one is inside the other",
                            ops::path_of(&s.ws, &a),
                            ops::path_of(&s.ws, &b)
                        ))
                    })?;
                    if let Some(t) = tech {
                        s.ws.relationship_mut(&id).unwrap().technology = t;
                    }
                    Ok(id)
                })?,
            )?;
            h.set(
                "remove",
                scope.create_function(move |_, r: String| {
                    let mut s = st.borrow_mut();
                    if s.ws.relationship(&r).is_some() {
                        s.ws.remove_relationship(&r);
                    } else {
                        let id = resolve(&s.ws, &r)?;
                        s.ws.remove_element(&id);
                    }
                    Ok(())
                })?,
            )?;
            h.set(
                "selection",
                scope.create_function(move |lua, ()| {
                    let s = st.borrow();
                    let sel = s.select.clone().unwrap_or_else(|| s.selection.clone());
                    let (kind, id) = match sel {
                        HostSelection::Element(id) if s.ws.element(&id).is_some() => ("element", id),
                        HostSelection::Relationship(id) if s.ws.relationship(&id).is_some() => ("relationship", id),
                        _ => return Ok(Value::Nil),
                    };
                    let t = lua.create_table()?;
                    t.set("type", kind)?;
                    t.set("id", id)?;
                    Ok(Value::Table(t))
                })?,
            )?;
            h.set(
                "focus",
                scope.create_function(move |_, ()| {
                    let s = st.borrow();
                    Ok(s.navigate.clone().unwrap_or_else(|| s.focus.clone()))
                })?,
            )?;
            h.set(
                "select",
                scope.create_function(move |_, r: Option<String>| {
                    let mut s = st.borrow_mut();
                    let sel = match r {
                        None => HostSelection::None,
                        Some(r) if s.ws.relationship(&r).is_some() => HostSelection::Relationship(r),
                        Some(r) => HostSelection::Element(resolve(&s.ws, &r)?),
                    };
                    s.select = Some(sel);
                    Ok(())
                })?,
            )?;
            h.set(
                "open",
                scope.create_function(move |_, r: Option<String>| {
                    let mut s = st.borrow_mut();
                    let target = match r {
                        None => None,
                        Some(r) => {
                            let id = resolve(&s.ws, &r)?;
                            if s.ws.element(&id).and_then(|e| e.kind.child_kind()).is_none() {
                                return Err(runtime(format!(
                                    "{} has no diagram inside it; only systems and containers do",
                                    ops::path_of(&s.ws, &id)
                                )));
                            }
                            Some(id)
                        }
                    };
                    s.navigate = Some(target);
                    s.select = Some(HostSelection::None);
                    Ok(())
                })?,
            )?;
            h.set(
                "notify",
                scope.create_function(move |_, msg: String| {
                    st.borrow_mut().notices.push(msg);
                    Ok(())
                })?,
            )?;
            h.set(
                "layout",
                scope.create_function(move |_, ()| {
                    let mut s = st.borrow_mut();
                    let focus = s.navigate.clone().unwrap_or_else(|| s.focus.clone());
                    let d = s.ws.diagram(focus.as_deref());
                    Ok(s.ws.auto_layout(&d))
                })?,
            )?;
            h.set(
                "export",
                scope.create_function(move |_, (format, path): (String, Option<String>)| {
                    let s = st.borrow();
                    let focus = s.navigate.clone().unwrap_or_else(|| s.focus.clone());
                    let text = match format.to_lowercase().as_str() {
                        "mermaid" => mermaid::to_mermaid(&s.ws, focus.as_deref()),
                        "dsl" | "structurizr" => dsl::to_structurizr_dsl(&s.ws),
                        "json" => serde_json::to_string_pretty(&s.ws).map_err(runtime)?,
                        other => return Err(runtime(format!("unknown export format \"{other}\"; use mermaid, dsl or json"))),
                    };
                    if let Some(p) = path {
                        let p = PathBuf::from(p);
                        let full = if p.is_absolute() {
                            p
                        } else {
                            let base = s.model_path.as_deref().and_then(Path::parent).filter(|d| !d.as_os_str().is_empty());
                            base.map(|b| b.join(&p)).unwrap_or(p)
                        };
                        if let Some(dir) = full.parent().filter(|d| !d.as_os_str().is_empty()) {
                            std::fs::create_dir_all(dir).map_err(runtime)?;
                        }
                        std::fs::write(&full, &text).map_err(|e| runtime(format!("couldn't write {}: {e}", full.display())))?;
                    }
                    Ok(text)
                })?,
            )?;
            h.set(
                "workspace",
                scope.create_function(move |lua, ()| {
                    let s = st.borrow();
                    let t = lua.create_table()?;
                    t.set("name", s.ws.name.clone())?;
                    t.set("description", s.ws.description.clone())?;
                    t.set("path", s.model_path.as_ref().map(|p| p.display().to_string()))?;
                    Ok(t)
                })?,
            )?;
            h.set(
                "set_workspace",
                scope.create_function(move |_, (key, value): (String, String)| {
                    let mut s = st.borrow_mut();
                    match key.as_str() {
                        "name" => s.ws.name = value,
                        "description" => s.ws.description = value,
                        _ => return Err(runtime(format!("the workspace's {key} can't be changed (only name and description)"))),
                    }
                    Ok(())
                })?,
            )?;

            lua.globals().set("__c4_host", h)?;
            let result = with_time_limit(lua, || body(lua));
            lua.globals().set("__c4_host", Value::Nil)?;
            result
        });
        result.map(|_| state.into_inner()).map_err(|e| tidy(&e))
    }
}

// ----- config-time API ---------------------------------------------------------

fn install_api(lua: &Lua, registry: &Rc<RefCell<Registry>>, path: &Path) -> mlua::Result<()> {
    let c4 = lua.create_table()?;
    c4.set("version", env!("CARGO_PKG_VERSION"))?;
    c4.set("config_path", path.display().to_string())?;
    c4.set("platform", if cfg!(target_os = "macos") { "macos" } else if cfg!(windows) { "windows" } else { "linux" })?;

    let builtin = shortcuts::builtin_ids();

    // c4.keymap.set(mode, keys, target)
    let keymap = lua.create_table()?;
    let reg = registry.clone();
    let known = builtin.clone();
    keymap.set(
        "set",
        lua.create_function(move |lua, (mode, keys, target): (String, String, Value)| {
            let context = parse_mode(&mode)?;
            shortcuts::validate_binding(&keys).map_err(runtime)?;
            let target = match target {
                Value::String(name) => {
                    let name = name.to_str()?.to_string();
                    if !known.iter().any(|(id, _)| *id == name) {
                        return Err(runtime(format!(
                            "no built-in command \"{name}\"{}. c4.commands() lists them all",
                            suggest(&name, known.iter().map(|(id, _)| id.as_str()))
                        )));
                    }
                    Target::Builtin(name)
                }
                Value::Function(f) => {
                    let mut r = reg.borrow_mut();
                    r.scripts.push(lua.create_registry_value(f)?);
                    Target::Script(r.scripts.len() - 1)
                }
                _ => return Err(runtime("the third argument must be a command name or a function")),
            };
            reg.borrow_mut().custom.binds.push(Bind { key: Key { binding: keys, context }, target });
            Ok(())
        })?,
    )?;

    // c4.keymap.del(mode, keys)
    let reg = registry.clone();
    keymap.set(
        "del",
        lua.create_function(move |_, (mode, keys): (String, String)| {
            let context = parse_mode(&mode)?;
            shortcuts::validate_binding(&keys).map_err(runtime)?;
            let mut r = reg.borrow_mut();
            let key = Key { binding: keys, context };
            // Also drops the user's own earlier binding of that key.
            r.custom.binds.retain(|b| b.key != key);
            r.custom.unbinds.push(key);
            Ok(())
        })?,
    )?;
    c4.set("keymap", keymap)?;

    // c4.command(label, { run = fn, key = "...", mode = "...", menu = "Tools", description = "..." })
    // Every command is in the command palette; with `menu` it's in that menu too.
    let reg = registry.clone();
    c4.set(
        "command",
        lua.create_function(move |lua, (label, opts): (String, Table)| {
            let run: Function = opts
                .get::<Option<Function>>("run")?
                .ok_or_else(|| runtime(format!("c4.command(\"{label}\", …) needs a run = function(ctx) … end")))?;
            let keys: Vec<String> = match opts.get::<Value>("key")? {
                Value::Nil => vec![],
                Value::String(s) => vec![s.to_str()?.to_string()],
                Value::Table(t) => t.sequence_values::<String>().collect::<mlua::Result<_>>()?,
                _ => return Err(runtime("key must be a string or a list of strings")),
            };
            let mode: Option<String> = opts.get("mode")?;
            // No menu: the command lives in the command palette only.
            let menu: Option<String> = opts.get::<Option<String>>("menu")?.filter(|m| !m.trim().is_empty());
            let detail: Option<String> = opts.get::<Option<String>>("description")?.filter(|d| !d.trim().is_empty());
            if label.trim().is_empty() {
                return Err(runtime("a command needs a name"));
            }
            for k in &keys {
                shortcuts::validate_binding(k).map_err(runtime)?;
            }
            let mut r = reg.borrow_mut();
            r.scripts.push(lua.create_registry_value(run)?);
            let script = r.scripts.len() - 1;
            for k in keys {
                // Plain keys default to the canvas, so they don't break typing.
                let context = match &mode {
                    Some(m) => parse_mode(m)?,
                    None if has_modifier(&k) => None,
                    None => Some(shortcuts::CANVAS),
                };
                r.custom.binds.push(Bind { key: Key { binding: k, context }, target: Target::Script(script) });
            }
            r.custom.commands.push(CustomCommand { label, menu, detail, script });
            Ok(())
        })?,
    )?;

    // c4.on(event, fn)
    let reg = registry.clone();
    c4.set(
        "on",
        lua.create_function(move |lua, (event, f): (String, Function)| {
            if !EVENTS.iter().any(|(e, _)| *e == event) {
                let names: Vec<&str> = EVENTS.iter().map(|(e, _)| *e).collect();
                return Err(runtime(format!("unknown event \"{event}\"; use one of: {}", names.join(", "))));
            }
            let key = lua.create_registry_value(f)?;
            reg.borrow_mut().hooks.entry(event).or_default().push(key);
            Ok(())
        })?,
    )?;

    // c4.notify(msg) while loading; the prelude makes it work inside commands too.
    let reg = registry.clone();
    c4.set(
        "notify",
        lua.create_function(move |_, msg: String| {
            reg.borrow_mut().notices.push(msg);
            Ok(())
        })?,
    )?;

    // c4.commands() lists the built-in commands: { { id = "save", label = "Save" }, … }
    c4.set(
        "commands",
        lua.create_function(move |lua, ()| {
            let out = lua.create_table()?;
            for (id, label) in &builtin {
                let t = lua.create_table()?;
                t.set("id", id.as_str())?;
                t.set("label", label.as_str())?;
                out.push(t)?;
            }
            Ok(out)
        })?,
    )?;

    lua.globals().set("c4", c4)?;

    // __c4_locate(err): the error's text, prefixed with the innermost init.lua
    // line on the stack. The prelude uses it, then removes it from _G.
    lua.globals().set(
        "__c4_locate",
        lua.create_function(|lua, err: Value| {
            let text = match &err {
                Value::Error(e) => tidy(e),
                other => other.to_string().map(|s| tidy(&mlua::Error::runtime(s)))?,
            };
            if text.starts_with("init.lua:") {
                return Ok(text);
            }
            Ok(match user_line(lua) {
                Some(line) => format!("init.lua:{line}: {text}"),
                None => text,
            })
        })?,
    )?;
    Ok(())
}

/// The line of init.lua that is running, innermost first.
fn user_line(lua: &Lua) -> Option<usize> {
    (0..64)
        .map_while(|level| {
            lua.inspect_stack(level, |d| {
                (d.source().source.as_deref() == Some("@init.lua")).then(|| d.current_line()).flatten()
            })
        })
        .flatten()
        .next()
}

// ----- helpers -------------------------------------------------------------------

fn mtime(path: &Path) -> Option<SystemTime> {
    std::fs::metadata(path).and_then(|m| m.modified()).ok()
}

fn runtime(e: impl std::fmt::Display) -> mlua::Error {
    mlua::Error::runtime(e.to_string())
}

/// Lua's error text without the stack trace, which is mostly noise here.
fn tidy(e: &mlua::Error) -> String {
    let text = match e {
        mlua::Error::CallbackError { cause, .. } => return tidy(cause),
        other => other.to_string(),
    };
    let text = text.split("\nstack traceback:").next().unwrap_or(&text);
    let text = text.strip_prefix("runtime error: ").unwrap_or(text);
    text.trim().to_string()
}

fn with_time_limit<R>(lua: &Lua, f: impl FnOnce() -> mlua::Result<R>) -> mlua::Result<R> {
    let start = Instant::now();
    lua.set_hook(HookTriggers::new().every_nth_instruction(10_000), move |_, _| {
        if start.elapsed() > TIME_LIMIT {
            Err(runtime(format!("stopped after {} seconds; is there an endless loop?", TIME_LIMIT.as_secs())))
        } else {
            Ok(VmState::Continue)
        }
    })?;
    let result = f();
    lua.remove_hook();
    result
}

fn parse_mode(mode: &str) -> mlua::Result<Option<&'static str>> {
    match mode {
        "global" | "" => Ok(None),
        "canvas" => Ok(Some(shortcuts::CANVAS)),
        other => Err(runtime(format!(
            "unknown mode \"{other}\"; use \"global\" (anywhere) or \"canvas\" (only on the diagram)"
        ))),
    }
}

fn has_modifier(binding: &str) -> bool {
    let first = binding.split_whitespace().next().unwrap_or("");
    ["ctrl-", "cmd-", "alt-", "secondary-", "super-", "win-"].iter().any(|m| first.contains(m))
        || first.starts_with('f') && first[1..].parse::<u8>().is_ok()
}

fn parse_kind(s: &str) -> mlua::Result<Kind> {
    ops::parse_kind(s).map_err(runtime)
}

fn resolve(ws: &Workspace, r: &str) -> mlua::Result<String> {
    ops::resolve(ws, r).map_err(runtime)
}

/// Like [`resolve`], but "not found" is `None` instead of an error.
fn lookup(ws: &Workspace, r: &str) -> mlua::Result<Option<String>> {
    match ops::resolve(ws, r) {
        Ok(id) => Ok(Some(id)),
        Err(e) if e.to_string().starts_with("no element") => Ok(None),
        Err(e) => Err(runtime(e)),
    }
}

fn suggest<'a>(name: &str, options: impl Iterator<Item = &'a str>) -> String {
    let near: Vec<&str> = options.filter(|o| o.contains(name) || name.contains(*o)).take(3).collect();
    if near.is_empty() { String::new() } else { format!(" (did you mean {}?)", near.join(", ")) }
}

fn element_table(lua: &Lua, ws: &Workspace, e: &Element) -> mlua::Result<Table> {
    let t = lua.create_table()?;
    t.set("type", "element")?;
    t.set("id", e.id.as_str())?;
    t.set("kind", e.kind.keyword())?;
    t.set("name", e.name.as_str())?;
    t.set("path", ops::path_of(ws, &e.id))?;
    t.set("description", e.description.as_str())?;
    t.set("technology", e.technology.as_str())?;
    t.set("external", e.external)?;
    t.set("database", e.shape == Shape::Database)?;
    t.set("icon", e.icon.as_deref())?;
    t.set("parent", e.parent.as_deref())?;
    Ok(t)
}

fn relationship_table(lua: &Lua, ws: &Workspace, r: &Relationship) -> mlua::Result<Table> {
    let t = lua.create_table()?;
    t.set("type", "relationship")?;
    t.set("id", r.id.as_str())?;
    t.set("source", r.source.as_str())?;
    t.set("target", r.target.as_str())?;
    t.set("source_path", ops::path_of(ws, &r.source))?;
    t.set("target_path", ops::path_of(ws, &r.target))?;
    t.set("description", r.description.as_str())?;
    t.set("technology", r.technology.as_str())?;
    Ok(t)
}

fn set_element_field(ws: &mut Workspace, id: &str, key: &str, value: Value) -> mlua::Result<()> {
    let kind = ws.element(id).map(|e| e.kind).ok_or_else(|| runtime(format!("no element {id}")))?;
    let text = |what: &str| -> mlua::Result<String> {
        match &value {
            Value::Nil => Ok(String::new()),
            Value::String(s) => Ok(s.to_str()?.to_string()),
            _ => Err(runtime(format!("{what} must be a string"))),
        }
    };
    let flag = |what: &str| -> mlua::Result<bool> {
        match value {
            Value::Boolean(b) => Ok(b),
            Value::Nil => Ok(false),
            _ => Err(runtime(format!("{what} must be true or false"))),
        }
    };
    match key {
        "name" => {
            let name = text("name")?;
            if name.trim().is_empty() {
                return Err(runtime("name can't be empty"));
            }
            ws.element_mut(id).unwrap().name = name;
        }
        "description" => ws.element_mut(id).unwrap().description = text("description")?,
        "technology" => ws.element_mut(id).unwrap().technology = text("technology")?,
        "external" => {
            let v = flag("external")?;
            if v && !kind.can_be_external() {
                return Err(runtime("only people and systems can be external"));
            }
            ws.element_mut(id).unwrap().external = v;
        }
        "database" => {
            ws.element_mut(id).unwrap().shape = if flag("database")? { Shape::Database } else { Shape::Box };
        }
        "icon" => {
            let icon = match &value {
                Value::Nil | Value::Boolean(false) => None,
                Value::String(s) => Some(s.to_str()?.to_lowercase()).filter(|s| !s.is_empty()),
                _ => return Err(runtime("icon must be \"pack/name\" or nil")),
            };
            ws.element_mut(id).unwrap().icon = icon;
        }
        "id" | "kind" | "path" | "parent" | "type" => {
            return Err(runtime(format!("an element's {key} can't be changed")));
        }
        other => {
            return Err(runtime(format!(
                "elements have no field \"{other}\" (use name, description, technology, external, database or icon)"
            )));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests;
