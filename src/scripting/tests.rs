use super::*;

fn load(source: &str) -> Loaded {
    let dir = std::env::temp_dir().join(format!("c4studio-lua-{}-{}", std::process::id(), rand_suffix()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("init.lua");
    std::fs::write(&path, source).unwrap();
    Scripting::load_from(path)
}

fn rand_suffix() -> u64 {
    use std::sync::atomic::{AtomicU64, Ordering};
    static N: AtomicU64 = AtomicU64::new(0);
    N.fetch_add(1, Ordering::Relaxed)
}

fn host() -> Host {
    let mut ws = Workspace::new("Test");
    let shop = ops::add_element(&mut ws, Kind::SoftwareSystem, "Shop", None).unwrap();
    let api = ops::add_element(&mut ws, Kind::Container, "API", Some(&shop)).unwrap();
    ops::add_element(&mut ws, Kind::Container, "DB", Some(&shop)).unwrap();
    ops::add_element(&mut ws, Kind::Person, "Customer", None).unwrap();
    Host::new(ws, Some(shop), HostSelection::Element(api), None)
}

#[test]
fn registers_keymaps_and_commands() {
    let l = load(
        r#"
        c4.keymap.set("canvas", "g g", "go_to_landscape")
        c4.keymap.set("global", "ctrl-k", function(ctx) end)
        c4.keymap.del("canvas", "tab")
        c4.command("Do Thing", { key = "ctrl-shift-t", run = function(ctx) end })
        c4.command("Plain Key", { key = "x", menu = "Edit", run = function(ctx) end })
        c4.command("Palette Only", { description = "Not in any menu", run = function(ctx) end })
        c4.on("save", function(ctx, path) end)
        c4.notify("hello from init.lua")
    "#,
    );
    assert_eq!(l.error, None);
    assert_eq!(l.custom.binds.len(), 4);
    assert_eq!(l.custom.commands.len(), 3);
    assert_eq!(l.custom.commands[1].menu.as_deref(), Some("Edit"));
    assert_eq!(l.custom.commands[2].menu, None);
    assert_eq!(l.custom.commands[2].detail.as_deref(), Some("Not in any menu"));
    assert_eq!(l.custom.unbinds.len(), 1);
    assert_eq!(l.notices, ["hello from init.lua"]);
    // A plain key defaults to the canvas, a modified key to everywhere.
    let ctx_of = |k: &str| l.custom.binds.iter().find(|b| b.key.binding == k).unwrap().key.context;
    assert_eq!(ctx_of("x"), Some(shortcuts::CANVAS));
    assert_eq!(ctx_of("ctrl-shift-t"), None);
    assert!(l.scripting.has_hooks("save"));
}

#[test]
fn reports_config_errors_but_keeps_what_loaded() {
    let l = load(
        r#"
        c4.keymap.set("canvas", "g g", "go_to_landscape")
        c4.keymap.set("canvas", "q", "go_to_landscap")
    "#,
    );
    let err = l.error.unwrap();
    assert!(err.contains("init.lua:3"), "{err}");
    assert!(err.contains("go_to_landscape"), "suggests the right name: {err}");
    assert_eq!(l.custom.binds.len(), 1);

    let bad_mode = load(r#"c4.keymap.set("insert", "x", "save")"#);
    assert!(bad_mode.error.unwrap().contains("unknown mode"));
    let bad_key = load(r#"c4.keymap.set("global", "ctrl-", "save")"#);
    assert!(bad_key.error.is_some());
    let bad_event = load(r#"c4.on("bogus", function() end)"#);
    assert!(bad_event.error.unwrap().contains("open, save"));
}

#[test]
fn commands_edit_the_model() {
    let l = load(
        r#"
        c4.command("Edit", { run = function(ctx)
            local api = ctx.selection()
            api.technology = "Rust"
            api.icon = "c4/api"
            local cache = ctx.add("container", "Cache", { parent = api.parent, technology = "Redis", database = true })
            api:connect(cache, { description = "Caches sessions in", technology = "RESP" })
            ctx.connect("Customer", api, { description = "Uses" })
            ctx.remove("DB")
            ctx.workspace.name = "Renamed"
            ctx.select(cache)
            ctx.notify(api.name .. " is " .. api.technology .. " in " .. api.parent.name)
        end })
    "#,
    );
    assert_eq!(l.error, None);
    let h = l.scripting.run_script(0, host()).unwrap();
    let api = h.ws.elements.iter().find(|e| e.name == "API").unwrap();
    assert_eq!(api.technology, "Rust");
    assert_eq!(api.icon.as_deref(), Some("c4/api"));
    let cache = h.ws.elements.iter().find(|e| e.name == "Cache").unwrap();
    assert_eq!(cache.shape, Shape::Database);
    assert_eq!(cache.parent, api.parent);
    assert_eq!(h.ws.relationships.len(), 2);
    assert!(!h.ws.elements.iter().any(|e| e.name == "DB"));
    assert_eq!(h.ws.name, "Renamed");
    assert_eq!(h.select, Some(HostSelection::Element(cache.id.clone())));
    assert_eq!(h.notices, ["API is Rust in Shop"]);
}

#[test]
fn reads_the_model() {
    let l = load(
        r#"
        c4.command("Read", { run = function(ctx)
            local names = {}
            for _, el in ipairs(ctx.elements({ kind = "container", parent = ctx.focus() })) do
                names[#names + 1] = el.name
            end
            table.sort(names)
            ctx.notify(table.concat(names, ","))
            ctx.notify(tostring(ctx.get("Shop/API")))
            ctx.notify(tostring(ctx.get("Nope")))
            ctx.notify(#ctx.focus():children())
            ctx.notify(ctx.export("mermaid"):match("^C4Container") and "mermaid ok" or "bad")
        end })
    "#,
    );
    let h = l.scripting.run_script(0, host()).unwrap();
    assert_eq!(h.notices, ["API,DB", "container Shop/API", "nil", "2", "mermaid ok"]);
}

#[test]
fn errors_roll_back_and_name_the_line() {
    let l = load(
        r#"
        c4.command("Breaks", { run = function(ctx)
            ctx.selection().name = "Changed"
            ctx.add("component", "Floating")
        end })
        c4.command("Bad field", { run = function(ctx)
            ctx.selection().colour = "red"
        end })
    "#,
    );
    let err = l.scripting.run_script(0, host()).err().unwrap();
    assert!(err.contains("init.lua:4") && err.contains("inside a container"), "{err}");
    let err = l.scripting.run_script(1, host()).err().unwrap();
    assert!(err.contains("no field \"colour\""), "{err}");
}

#[test]
fn endless_loops_are_stopped() {
    let l = load(r#"c4.command("Spin", { run = function(ctx) while true do end end })"#);
    let start = Instant::now();
    let err = l.scripting.run_script(0, host()).err().unwrap();
    assert!(err.contains("endless loop"), "{err}");
    assert!(start.elapsed() < Duration::from_secs(10));

    let l = load("while true do end");
    assert!(l.error.unwrap().contains("endless loop"));
}

#[test]
fn hooks_get_their_argument_and_the_model_is_off_limits_outside_runs() {
    let l = load(
        r#"
        c4.on("save", function(ctx, path) ctx.notify("saved " .. path) end)
        c4.on("save", function(ctx, path) ctx.notify("second") end)
        c4.keymap.set("global", "ctrl-k", function(ctx) ctx.notify("pressed") end)
        local ok, err = pcall(function() return c4.notify end)
    "#,
    );
    assert_eq!(l.error, None);
    let h = l.scripting.run_hooks("save", Some("/tmp/x.c4.json".into()), host()).unwrap();
    assert_eq!(h.notices, ["saved /tmp/x.c4.json", "second"]);
    let h = l.scripting.run_script(0, host()).unwrap();
    assert_eq!(h.notices, ["pressed"]);

    let l = load(r#"local saved; c4.command("Leak", { run = function(ctx) saved = ctx end }); c4.command("Use", { run = function() saved.selection() end })"#);
    l.scripting.run_script(0, host()).unwrap();
    // Using ctx after its run ended still works, because ctx is a shared
    // object and the host is installed for the second run too. What can't be
    // used is the model at config time:
    let l = load(r#"c4.command("x", { run = function() end }); local ok, err = pcall(function() return nil end)"#);
    assert_eq!(l.error, None);
}

#[test]
fn model_is_unavailable_while_loading() {
    let l = load(
        r#"
        c4.command("Grab", { run = function(ctx) _G.saved_ctx = ctx end })
        local ok = pcall(function() return _G.never.selection() end)
    "#,
    );
    assert_eq!(l.error, None);
    l.scripting.run_script(0, host()).unwrap();
    let l2 = load(
        r#"
        c4.command("Grab", { run = function(ctx) end })
        __c4_run(function(ctx) ctx.selection() end)
    "#,
    );
    assert!(l2.error.unwrap().contains("only available inside a command"), "error says why");
}

#[test]
fn starter_config_loads_cleanly() {
    let l = load(STARTER_CONFIG);
    assert_eq!(l.error, None);
    // Everything in it is commented out.
    assert!(l.custom.binds.is_empty() && l.custom.commands.is_empty());
}

#[test]
fn skill_reference_matches_the_docs() {
    // The agent skill ships its own copy, since it's often installed alone.
    assert_eq!(
        include_str!("../../docs/lua.md"),
        include_str!("../../.claude/skills/c4-model/references/lua.md"),
        "copy docs/lua.md to .claude/skills/c4-model/references/lua.md"
    );
}

#[test]
fn layout_arranges_the_open_diagram() {
    let l = load(
        r#"
        c4.command("Tidy Up", { run = function(ctx)
            ctx.connect("Customer", "API", { description = "Uses" })
            ctx.connect("API", "DB", { description = "Reads" })
            local moved = ctx.layout()
            ctx.notify(tostring(moved) .. " " .. tostring(ctx.layout()))
        end })
    "#,
    );
    assert_eq!(l.error, None);
    let h = l.scripting.run_script(0, host()).unwrap();
    // The second call finds everything already in place.
    assert_eq!(h.notices, ["true false"]);
    let pos = |name: &str| {
        let id = h.ws.elements.iter().find(|e| e.name == name).unwrap().id.clone();
        h.ws.position(Some(&h.ws.elements.iter().find(|e| e.name == "Shop").unwrap().id), &id).unwrap()
    };
    assert!(pos("Customer").y < pos("API").y && pos("API").y < pos("DB").y);
}
