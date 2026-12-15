//! `c4`: read and edit C4 Studio models from the command line.
//!
//! Every command works on one model file (`--file`, or `$C4_FILE`). Elements
//! can be named by id, by name when it's unique, or by path
//! ("Bookshop/Store API"). Add `--json` for machine-readable output.

use std::{
    path::{Path, PathBuf},
    process::ExitCode,
};

use anyhow::{Context, Result, anyhow, bail};
use c4_core::{
    dsl,
    icons::{self, IconIndex},
    mermaid,
    model::{Element, Kind, Relationship, Shape, Workspace},
    ops::{self, Level, path_of, resolve, resolve_relationship},
};
use clap::{Parser, Subcommand, ValueEnum};
use serde::Serialize;
use serde_json::json;

#[derive(Parser)]
#[command(name = "c4", version, about = "Read and edit C4 Studio models (.c4.json)", long_about = None)]
struct Cli {
    /// Model file. Defaults to $C4_FILE.
    #[arg(short, long, global = true, env = "C4_FILE")]
    file: Option<PathBuf>,

    /// Print JSON instead of text.
    #[arg(long, global = true)]
    json: bool,

    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Create a new, empty model file.
    Init {
        #[arg(long, default_value = "Untitled workspace")]
        name: String,
        #[arg(short, long, default_value = "")]
        description: String,
        /// Overwrite an existing file.
        #[arg(long)]
        force: bool,
    },
    /// Show the whole model, or one element and everything inside it, as a tree.
    Show { element: Option<String> },
    /// List elements, optionally filtered.
    List {
        #[arg(long)]
        kind: Option<String>,
        /// Only direct children of this element.
        #[arg(long = "in")]
        parent: Option<String>,
        /// Only elements whose name contains this text.
        #[arg(long)]
        name: Option<String>,
    },
    /// Everything about one element: fields, children and relationships.
    Get { element: String },
    /// What a diagram shows: the landscape (no argument), or the inside of a
    /// system, container or component, with relationships lifted to that level.
    View { element: Option<String> },
    /// Add a person, system, container, component or code element. Prints its id.
    Add {
        /// person, system, container, component or code (a class, interface or function)
        kind: String,
        name: String,
        /// The system (for a container), container (for a component) or component (for code) it belongs to.
        #[arg(long = "in")]
        parent: Option<String>,
        #[arg(short, long, default_value = "")]
        description: String,
        #[arg(short, long, default_value = "")]
        technology: String,
        /// Outside your organisation (people and systems).
        #[arg(long)]
        external: bool,
        /// Draw as a database cylinder.
        #[arg(long)]
        database: bool,
        /// Icon as pack/name, e.g. aws/lambda. See `c4 icons search`.
        #[arg(long)]
        icon: Option<String>,
    },
    /// Change an element's fields.
    Update {
        element: String,
        #[arg(long)]
        name: Option<String>,
        #[arg(short, long)]
        description: Option<String>,
        #[arg(short, long)]
        technology: Option<String>,
        #[arg(long)]
        external: Option<bool>,
        #[arg(long, value_enum)]
        shape: Option<ShapeArg>,
        /// pack/name, or "none" to remove the icon.
        #[arg(long)]
        icon: Option<String>,
    },
    /// Delete an element, everything inside it and their relationships.
    Remove { element: String },
    /// Add a relationship ("source uses target"). Prints its id.
    Connect {
        source: String,
        target: String,
        /// What the source does with the target, e.g. "Reads orders from".
        #[arg(short, long, default_value = "")]
        description: String,
        /// Protocol or technology, e.g. "JSON/HTTPS".
        #[arg(short, long, default_value = "")]
        technology: String,
    },
    /// Change a relationship. Name it by id or as "Source -> Target".
    UpdateRel {
        relationship: String,
        #[arg(short, long)]
        description: Option<String>,
        #[arg(short, long)]
        technology: Option<String>,
        /// Swap source and target.
        #[arg(long)]
        reverse: bool,
    },
    /// Delete a relationship. Name it by id or as "Source -> Target".
    Disconnect { relationship: String },
    /// Check the model. Exits with status 1 if it has errors.
    Validate {
        /// Also exit with status 1 on warnings.
        #[arg(long)]
        strict: bool,
    },
    /// Export as Structurizr DSL, Mermaid C4 or JSON.
    Export {
        #[arg(long, value_enum, default_value = "mermaid")]
        format: Format,
        /// For Mermaid: the system, container or component whose inside to draw.
        #[arg(long)]
        view: Option<String>,
        /// Write to a file instead of printing.
        #[arg(short, long)]
        output: Option<PathBuf>,
    },
    /// Arrange the boxes top to bottom along the relationships.
    Layout {
        /// Only this system's or container's diagram ("landscape" for the top
        /// level). Without it, every diagram is arranged.
        view: Option<String>,
    },
    /// Icon packs.
    #[command(subcommand)]
    Icons(IconsCommand),
}

#[derive(Subcommand)]
enum IconsCommand {
    /// List installed icon packs.
    Packs,
    /// Find icons by name.
    Search {
        query: String,
        #[arg(long)]
        pack: Option<String>,
        #[arg(long, default_value_t = 20)]
        limit: usize,
    },
    /// Import a folder of SVG icons (e.g. the unzipped AWS Architecture
    /// Icons package) as a pack.
    Import {
        /// Short pack name used in icon references, e.g. aws.
        pack: String,
        folder: PathBuf,
        #[arg(long)]
        title: Option<String>,
        /// Install for this user instead of next to the model file.
        #[arg(long)]
        user: bool,
    },
}

#[derive(Clone, Copy, ValueEnum)]
enum ShapeArg {
    Box,
    Database,
}

#[derive(Clone, Copy, ValueEnum)]
enum Format {
    Mermaid,
    Dsl,
    Json,
}

fn main() -> ExitCode {
    let cli = Cli::parse();
    match run(cli) {
        Ok(code) => code,
        Err(err) => {
            eprintln!("error: {err:#}");
            ExitCode::from(2)
        }
    }
}

// ----- output shapes ---------------------------------------------------------

#[derive(Serialize)]
struct ElementOut {
    id: String,
    kind: &'static str,
    name: String,
    path: String,
    description: String,
    technology: String,
    external: bool,
    shape: &'static str,
    parent: Option<String>,
    icon: Option<String>,
}

fn element_out(ws: &Workspace, e: &Element) -> ElementOut {
    ElementOut {
        id: e.id.clone(),
        kind: e.kind.keyword(),
        name: e.name.clone(),
        path: path_of(ws, &e.id),
        description: e.description.clone(),
        technology: e.technology.clone(),
        external: e.external,
        shape: if e.shape == Shape::Database { "database" } else { "box" },
        parent: e.parent.clone(),
        icon: e.icon.clone(),
    }
}

fn rel_out(ws: &Workspace, r: &Relationship) -> serde_json::Value {
    json!({
        "id": r.id,
        "source": r.source,
        "source_path": path_of(ws, &r.source),
        "target": r.target,
        "target_path": path_of(ws, &r.target),
        "description": r.description,
        "technology": r.technology,
    })
}

/// "container · Rust, Axum · external · database"
fn tags(e: &Element) -> String {
    let mut t = vec![e.kind.keyword().to_string()];
    if !e.technology.is_empty() {
        t.push(e.technology.clone());
    }
    if e.external {
        t.push("external".into());
    }
    if e.shape == Shape::Database {
        t.push("database".into());
    }
    if let Some(i) = &e.icon {
        t.push(format!("icon {i}"));
    }
    t.join(" · ")
}

fn print_json(v: impl Serialize) -> Result<()> {
    println!("{}", serde_json::to_string_pretty(&v)?);
    Ok(())
}

// ----- commands --------------------------------------------------------------

fn file_of(cli: &Cli) -> Result<&Path> {
    cli.file
        .as_deref()
        .ok_or_else(|| anyhow!("no model file. Pass --file path/to/model.c4.json or set C4_FILE."))
}

fn run(cli: Cli) -> Result<ExitCode> {
    let json_out = cli.json;

    // Commands that don't need an existing model.
    match &cli.command {
        Command::Init { name, description, force } => {
            let path = file_of(&cli)?;
            if path.exists() && !force {
                bail!("{} already exists. Add --force to overwrite it.", path.display());
            }
            let mut ws = Workspace::new(name.clone());
            if !description.is_empty() {
                ws.description = description.clone();
            }
            ops::save(path, &ws)?;
            if json_out {
                print_json(json!({ "file": path, "name": ws.name, "elements": ws.elements.len() }))?;
            } else {
                println!("Created {} ({} elements)", path.display(), ws.elements.len());
            }
            return Ok(ExitCode::SUCCESS);
        }
        Command::Icons(cmd) => return icons_command(cmd, cli.file.as_deref(), json_out),
        _ => {}
    }

    let path = file_of(&cli)?.to_path_buf();
    let mut ws = ops::load(&path)?;
    let index = || IconIndex::load(Some(&path));

    match cli.command {
        Command::Init { .. } | Command::Icons(_) => unreachable!(),

        Command::Show { element } => {
            let root = element.map(|e| resolve(&ws, &e)).transpose()?;
            if json_out {
                fn tree(ws: &Workspace, id: &str) -> serde_json::Value {
                    let mut v = serde_json::to_value(element_out(ws, ws.element(id).unwrap())).unwrap();
                    let kids: Vec<_> = ws.children(Some(id)).map(|c| tree(ws, &c.id)).collect();
                    v["children"] = json!(kids);
                    v
                }
                let roots: Vec<_> = match &root {
                    Some(id) => vec![tree(&ws, id)],
                    None => ws.children(None).map(|e| tree(&ws, &e.id)).collect(),
                };
                print_json(json!({
                    "name": ws.name,
                    "description": ws.description,
                    "elements": roots,
                    "relationships": ws.relationships.len(),
                }))?;
            } else {
                if root.is_none() {
                    println!("{}", ws.name);
                    if !ws.description.is_empty() {
                        println!("{}", ws.description);
                    }
                    println!();
                }
                fn walk(ws: &Workspace, e: &Element, depth: usize) {
                    let pad = "  ".repeat(depth);
                    println!("{pad}{}  [{}]  {}", e.name, tags(e), e.id);
                    if !e.description.is_empty() {
                        println!("{pad}    {}", e.description);
                    }
                    let mut kids: Vec<&Element> = ws.children(Some(&e.id)).collect();
                    kids.sort_by_key(|k| (k.kind as u8, k.name.to_lowercase()));
                    for k in kids {
                        walk(ws, k, depth + 1);
                    }
                }
                match &root {
                    Some(id) => walk(&ws, ws.element(id).unwrap(), 0),
                    None => {
                        let mut top: Vec<&Element> = ws.children(None).collect();
                        top.sort_by_key(|k| (k.kind as u8, k.external, k.name.to_lowercase()));
                        for e in top {
                            walk(&ws, e, 0);
                        }
                    }
                }
                if root.is_none() {
                    println!("\n{} elements, {} relationships", ws.elements.len(), ws.relationships.len());
                }
            }
        }

        Command::List { kind, parent, name } => {
            let kind = kind.map(|k| ops::parse_kind(&k)).transpose()?;
            let parent = parent.map(|p| resolve(&ws, &p)).transpose()?;
            let name = name.map(|n| n.to_lowercase());
            let items: Vec<&Element> = ws
                .elements
                .iter()
                .filter(|e| kind.is_none_or(|k| e.kind == k))
                .filter(|e| parent.is_none() || e.parent == parent)
                .filter(|e| name.as_ref().is_none_or(|n| e.name.to_lowercase().contains(n)))
                .collect();
            if json_out {
                print_json(items.iter().map(|e| element_out(&ws, e)).collect::<Vec<_>>())?;
            } else if items.is_empty() {
                println!("No matching elements.");
            } else {
                for e in items {
                    println!("{}  [{}]  {}", path_of(&ws, &e.id), tags(e), e.id);
                }
            }
        }

        Command::Get { element } => {
            let id = resolve(&ws, &element)?;
            let e = ws.element(&id).unwrap();
            let children: Vec<&Element> = ws.children(Some(&id)).collect();
            // Relationships of the element and of everything inside it.
            let inside = |x: &str| x == id || ws.is_ancestor(&id, x);
            let rels: Vec<&Relationship> = ws
                .relationships
                .iter()
                .filter(|r| inside(&r.source) != inside(&r.target))
                .collect();
            if json_out {
                print_json(json!({
                    "element": element_out(&ws, e),
                    "children": children.iter().map(|c| element_out(&ws, c)).collect::<Vec<_>>(),
                    "relationships": rels.iter().map(|r| {
                        let mut v = rel_out(&ws, r);
                        v["direction"] = json!(if inside(&r.source) { "outgoing" } else { "incoming" });
                        v
                    }).collect::<Vec<_>>(),
                }))?;
            } else {
                println!("{}  ({})", e.name, e.kind.label());
                println!("  id:          {}", e.id);
                println!("  path:        {}", path_of(&ws, &id));
                if !e.description.is_empty() {
                    println!("  description: {}", e.description);
                }
                if !e.technology.is_empty() {
                    println!("  technology:  {}", e.technology);
                }
                if e.external {
                    println!("  external:    yes");
                }
                if e.shape == Shape::Database {
                    println!("  shape:       database");
                }
                if let Some(icon) = &e.icon {
                    println!("  icon:        {icon}");
                }
                if !children.is_empty() {
                    let kind = e.kind.child_kind().map(|k| k.plural()).unwrap_or("elements");
                    println!("  contains {} {kind}:", children.len());
                    for c in &children {
                        println!("    {}  [{}]  {}", c.name, tags(c), c.id);
                    }
                }
                if rels.is_empty() {
                    println!("  no relationships");
                } else {
                    println!("  relationships:");
                    for r in rels {
                        let (arrow, other, mine) = if inside(&r.source) {
                            ("->", &r.target, &r.source)
                        } else {
                            ("<-", &r.source, &r.target)
                        };
                        let via = if *mine != id { format!(" (via {})", ws.name_of(mine)) } else { String::new() };
                        let tech = if r.technology.is_empty() { String::new() } else { format!(" [{}]", r.technology) };
                        println!("    {arrow} {}: {}{tech}{via}  {}", path_of(&ws, other), r.description, r.id);
                    }
                }
            }
        }

        Command::View { element } => {
            let focus = element.map(|e| resolve(&ws, &e)).transpose()?;
            if let Some(f) = &focus
                && ws.element(f).and_then(|e| e.kind.child_kind()).is_none()
            {
                bail!("only systems, containers and components have a diagram of their insides");
            }
            let d = ws.diagram(focus.as_deref());
            let level = match focus.as_ref().and_then(|f| ws.element(f)).map(|e| e.kind) {
                None => "Level 1: System Context".to_string(),
                Some(Kind::SoftwareSystem) => format!("Level 2: Containers of {}", ws.name_of(focus.as_ref().unwrap())),
                Some(Kind::Container) => format!("Level 3: Components of {}", ws.name_of(focus.as_ref().unwrap())),
                Some(_) => format!("Level 4: Code of {}", ws.name_of(focus.as_ref().unwrap())),
            };
            if json_out {
                print_json(json!({
                    "level": level,
                    "focus": focus,
                    "nodes": d.nodes.iter().map(|id| {
                        let mut v = serde_json::to_value(element_out(&ws, ws.element(id).unwrap())).unwrap();
                        v["inside"] = json!(focus.is_none() || d.inner.contains(id));
                        v
                    }).collect::<Vec<_>>(),
                    "edges": d.edges.iter().map(|e| json!({
                        "source": e.source,
                        "target": e.target,
                        "description": e.description,
                        "technology": e.technology,
                        "implied": e.implied,
                        "relationships": e.relationship_ids,
                    })).collect::<Vec<_>>(),
                }))?;
            } else {
                println!("{level}");
                let (inner, outer): (Vec<&String>, Vec<&String>) =
                    d.nodes.iter().partition(|id| focus.is_none() || d.inner.contains(*id));
                if focus.is_some() {
                    println!("\nInside {}:", ws.name_of(focus.as_ref().unwrap()));
                } else {
                    println!();
                }
                if inner.is_empty() {
                    println!("  (nothing yet)");
                }
                for id in inner {
                    let e = ws.element(id).unwrap();
                    println!("  {}  [{}]  {}", e.name, tags(e), e.id);
                }
                if !outer.is_empty() {
                    println!("\nAround it:");
                    for id in outer {
                        let e = ws.element(id).unwrap();
                        println!("  {}  [{}]  {}", path_of(&ws, id), tags(e), e.id);
                    }
                }
                println!("\nRelationships:");
                if d.edges.is_empty() {
                    println!("  (none)");
                }
                for e in &d.edges {
                    let tech = if e.technology.is_empty() { String::new() } else { format!(" [{}]", e.technology) };
                    let note = if e.implied {
                        format!("  (lifted from {} relationship(s) inside)", e.relationship_ids.len())
                    } else {
                        format!("  {}", e.relationship_ids.join(", "))
                    };
                    println!("  {} -> {}: {}{tech}{note}", ws.name_of(&e.source), ws.name_of(&e.target), e.description);
                }
            }
        }

        Command::Add { kind, name, parent, description, technology, external, database, icon } => {
            let kind = ops::parse_kind(&kind)?;
            let parent = parent.map(|p| resolve(&ws, &p)).transpose()?;
            if let Some(existing) = ws
                .children(parent.as_deref())
                .find(|e| e.kind == kind && e.name.eq_ignore_ascii_case(name.trim()))
            {
                bail!(
                    "{} already exists ({}). Use `c4 update` to change it.",
                    path_of(&ws, &existing.id),
                    existing.id
                );
            }
            if external && !kind.can_be_external() {
                bail!("only people and software systems can be external");
            }
            let icon = icon.map(|i| check_icon(&index(), &i)).transpose()?;
            let id = ops::add_element(&mut ws, kind, &name, parent.as_deref())?;
            let e = ws.element_mut(&id).unwrap();
            e.description = description;
            e.technology = technology;
            e.external = external;
            e.icon = icon;
            if database {
                e.shape = Shape::Database;
            }
            ops::save(&path, &ws)?;
            if json_out {
                print_json(element_out(&ws, ws.element(&id).unwrap()))?;
            } else {
                println!("{id}");
            }
        }

        Command::Update { element, name, description, technology, external, shape, icon } => {
            let id = resolve(&ws, &element)?;
            let icon = match icon.as_deref() {
                Some("none") | Some("") => Some(None),
                Some(i) => Some(Some(check_icon(&index(), i)?)),
                None => None,
            };
            let kind = ws.element(&id).unwrap().kind;
            if external == Some(true) && !kind.can_be_external() {
                bail!("only people and software systems can be external");
            }
            let e = ws.element_mut(&id).unwrap();
            if let Some(v) = name {
                e.name = v;
            }
            if let Some(v) = description {
                e.description = v;
            }
            if let Some(v) = technology {
                e.technology = v;
            }
            if let Some(v) = external {
                e.external = v;
            }
            if let Some(v) = shape {
                e.shape = match v {
                    ShapeArg::Box => Shape::Box,
                    ShapeArg::Database => Shape::Database,
                };
            }
            if let Some(v) = icon {
                e.icon = v;
            }
            ops::save(&path, &ws)?;
            if json_out {
                print_json(element_out(&ws, ws.element(&id).unwrap()))?;
            } else {
                println!("Updated {}", path_of(&ws, &id));
            }
        }

        Command::Remove { element } => {
            let id = resolve(&ws, &element)?;
            let label = path_of(&ws, &id);
            let (e0, r0) = (ws.elements.len(), ws.relationships.len());
            ws.remove_element(&id);
            ops::save(&path, &ws)?;
            let (de, dr) = (e0 - ws.elements.len(), r0 - ws.relationships.len());
            if json_out {
                print_json(json!({ "removed": id, "elements_removed": de, "relationships_removed": dr }))?;
            } else {
                println!("Removed {label} ({de} element(s), {dr} relationship(s))");
            }
        }

        Command::Connect { source, target, description, technology } => {
            let (s, t) = (resolve(&ws, &source)?, resolve(&ws, &target)?);
            if let Some(r) = ws
                .relationships
                .iter()
                .find(|r| r.source == s && r.target == t && r.description.eq_ignore_ascii_case(&description))
            {
                bail!("that relationship already exists ({}). Use `c4 update-rel` to change it.", r.id);
            }
            let id = ws.add_relationship(&s, &t, &description).ok_or_else(|| {
                anyhow!(
                    "can't connect {} and {}: one is inside the other",
                    path_of(&ws, &s),
                    path_of(&ws, &t)
                )
            })?;
            ws.relationship_mut(&id).unwrap().technology = technology;
            ops::save(&path, &ws)?;
            if json_out {
                print_json(rel_out(&ws, ws.relationship(&id).unwrap()))?;
            } else {
                println!("{id}");
            }
        }

        Command::UpdateRel { relationship, description, technology, reverse } => {
            let id = resolve_relationship(&ws, &relationship)?;
            let r = ws.relationship_mut(&id).unwrap();
            if let Some(v) = description {
                r.description = v;
            }
            if let Some(v) = technology {
                r.technology = v;
            }
            if reverse {
                std::mem::swap(&mut r.source, &mut r.target);
            }
            ops::save(&path, &ws)?;
            if json_out {
                print_json(rel_out(&ws, ws.relationship(&id).unwrap()))?;
            } else {
                let r = ws.relationship(&id).unwrap();
                println!("Updated {} -> {}", ws.name_of(&r.source), ws.name_of(&r.target));
            }
        }

        Command::Disconnect { relationship } => {
            let id = resolve_relationship(&ws, &relationship)?;
            ws.remove_relationship(&id);
            ops::save(&path, &ws)?;
            if json_out {
                print_json(json!({ "removed": id }))?;
            } else {
                println!("Removed relationship {id}");
            }
        }

        Command::Validate { strict } => {
            let idx = index();
            let issues = ops::validate(&ws, |i| idx.get(i).is_some());
            let errors = issues.iter().filter(|i| i.level == Level::Error).count();
            let warnings = issues.len() - errors;
            if json_out {
                print_json(json!({ "errors": errors, "warnings": warnings, "issues": issues }))?;
            } else {
                for i in &issues {
                    let tag = if i.level == Level::Error { "error" } else { "warning" };
                    println!("{tag}: {}", i.message);
                }
                println!("{errors} error(s), {warnings} warning(s)");
            }
            if errors > 0 || (strict && warnings > 0) {
                return Ok(ExitCode::from(1));
            }
        }

        Command::Layout { view } => {
            let views: Vec<Option<String>> = match view.as_deref() {
                None => std::iter::once(None)
                    .chain(
                        ws.elements
                            .iter()
                            .filter(|e| e.kind.child_kind().is_some() && ws.child_count(&e.id) > 0)
                            .map(|e| Some(e.id.clone())),
                    )
                    .collect(),
                Some(v) if v.eq_ignore_ascii_case("landscape") => vec![None],
                Some(v) => vec![Some(resolve(&ws, v)?)],
            };
            let mut boxes = 0;
            for focus in &views {
                let d = ws.diagram(focus.as_deref());
                boxes += d.nodes.len();
                ws.auto_layout(&d);
            }
            ops::save(&path, &ws)?;
            if json_out {
                print_json(json!({ "diagrams": views.len(), "boxes": boxes }))?;
            } else {
                println!("Arranged {boxes} box(es) in {} diagram(s)", views.len());
            }
        }

        Command::Export { format, view, output } => {
            let text = match format {
                Format::Dsl => dsl::to_structurizr_dsl(&ws),
                Format::Json => serde_json::to_string_pretty(&ws)?,
                Format::Mermaid => {
                    let focus = view.map(|v| resolve(&ws, &v)).transpose()?;
                    mermaid::to_mermaid(&ws, focus.as_deref())
                }
            };
            match output {
                Some(out) => {
                    std::fs::write(&out, text).with_context(|| format!("couldn't write {}", out.display()))?;
                    eprintln!("Wrote {}", out.display());
                }
                None => print!("{text}"),
            }
        }
    }
    Ok(ExitCode::SUCCESS)
}

/// Accepts a known icon id; otherwise fails with the closest matches.
fn check_icon(index: &IconIndex, icon: &str) -> Result<String> {
    let icon = icon.trim().to_lowercase();
    if index.get(&icon).is_some() {
        return Ok(icon);
    }
    let query = icon.rsplit('/').next().unwrap_or(&icon).replace('-', " ");
    let pack = icon.split_once('/').map(|(p, _)| p);
    let mut near: Vec<String> = index.search(&query, pack, 6).iter().map(|i| i.id.clone()).collect();
    if near.is_empty() {
        near = index.search(&query, None, 6).iter().map(|i| i.id.clone()).collect();
    }
    if near.is_empty() {
        let name = icon.rsplit('/').next().unwrap_or(&icon);
        near = index.closest(name, pack, 6).iter().map(|i| i.id.clone()).collect();
    }
    if near.is_empty() {
        bail!("no icon \"{icon}\". Run `c4 icons search <word>` to find one.");
    }
    bail!("no icon \"{icon}\". Closest: {}", near.join(", "))
}

fn icons_command(cmd: &IconsCommand, model: Option<&Path>, json_out: bool) -> Result<ExitCode> {
    match cmd {
        IconsCommand::Packs => {
            let index = IconIndex::load(model);
            if json_out {
                print_json(
                    index
                        .packs
                        .iter()
                        .map(|p| json!({ "id": p.id, "title": p.title, "icons": p.icons.len(), "folder": p.dir }))
                        .collect::<Vec<_>>(),
                )?;
            } else {
                for p in &index.packs {
                    let place = p.dir.as_ref().map(|d| d.display().to_string()).unwrap_or_else(|| "built in".into());
                    println!("{}  {} ({} icons)  {place}", p.id, p.title, p.icons.len());
                }
                println!("\nSearched: {}", icons::search_dirs(model).iter().map(|d| d.display().to_string()).collect::<Vec<_>>().join(", "));
            }
        }
        IconsCommand::Search { query, pack, limit } => {
            let index = IconIndex::load(model);
            let hits = index.search(query, pack.as_deref(), *limit);
            if json_out {
                print_json(hits.iter().map(|i| &i.id).collect::<Vec<_>>())?;
            } else if hits.is_empty() {
                println!("No icons match \"{query}\". `c4 icons packs` lists what's installed.");
            } else {
                for i in hits {
                    println!("{}", i.id);
                }
            }
        }
        IconsCommand::Import { pack, folder, title, user } => {
            let dest = if *user || model.is_none() {
                icons::user_dir().ok_or_else(|| anyhow!("couldn't find your user data folder"))?
            } else {
                let dir = model.unwrap().parent().filter(|p| !p.as_os_str().is_empty()).unwrap_or(Path::new("."));
                dir.join(icons::LOCAL_DIR)
            };
            let report = icons::import_pack(folder, &dest, pack, title.as_deref())?;
            if json_out {
                print_json(json!({
                    "pack": report.pack,
                    "folder": report.dir,
                    "imported": report.imported,
                    "skipped_duplicates": report.skipped_duplicates,
                }))?;
            } else {
                println!(
                    "Imported {} icons into the \"{}\" pack at {} ({} duplicate sizes or variants skipped)",
                    report.imported,
                    report.pack,
                    report.dir.display(),
                    report.skipped_duplicates
                );
            }
        }
    }
    Ok(ExitCode::SUCCESS)
}
