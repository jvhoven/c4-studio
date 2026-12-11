//! Command line flags of the app itself, for checking a config without
//! opening a window. Model editing is the `c4` tool's job.

use std::path::PathBuf;

use crate::{
    scripting::{self, Scripting},
    shortcuts::{self, Target},
};

const HELP: &str = "\
Usage: c4studio [MODEL.c4.json]
       c4studio --check-config [INIT.lua]
       c4studio --list-commands

  --check-config   Load init.lua (default: the config path below) and report
                   what it registers, or its error. Exits 1 on an error.
  --list-commands  Built-in command ids for c4.keymap.set, with their names.
  --config-path    Print where C4 Studio looks for init.lua.
";

/// Handles a command line flag and returns the exit code, or `None` when
/// the app should start normally.
pub fn run(args: &[String]) -> Option<i32> {
    let flag = args.first()?.as_str();
    if !flag.starts_with("--") {
        return None;
    }
    attach_console();
    Some(match flag {
        "--check-config" => check_config(args.get(1).map(PathBuf::from).unwrap_or_else(scripting::config_path)),
        "--list-commands" => {
            for (id, label) in shortcuts::builtin_ids() {
                println!("{id:<24} {label}");
            }
            0
        }
        "--config-path" => {
            println!("{}", scripting::config_path().display());
            0
        }
        "--help" | "-h" => {
            print!("{HELP}");
            0
        }
        other => {
            eprintln!("unknown option {other}\n\n{HELP}");
            2
        }
    })
}

fn check_config(path: PathBuf) -> i32 {
    if !path.exists() {
        eprintln!("{} doesn't exist", path.display());
        return 1;
    }
    let loaded = Scripting::load_from(path.clone());
    let custom = &loaded.custom;
    for msg in &loaded.notices {
        println!("notify: {msg}");
    }
    for c in &custom.commands {
        let keys: Vec<String> = custom
            .binds
            .iter()
            .filter(|b| b.target == Target::Script(c.script))
            .map(|b| shortcuts::display(&b.key.binding))
            .collect();
        let place = c.menu.as_deref().map_or("palette only".to_string(), |m| format!("palette + {m} menu"));
        let keys = if keys.is_empty() { String::new() } else { format!(", keys: {}", keys.join(" ")) };
        println!("command  {:<32} ({place}{keys})", c.label);
    }
    for b in &custom.binds {
        let mode = if b.key.context.is_some() { "canvas" } else { "global" };
        match &b.target {
            Target::Builtin(id) => println!("key      {:<14} {mode:<7} -> {id}", b.key.binding),
            Target::Script(id) if !custom.commands.iter().any(|c| c.script == *id) => {
                println!("key      {:<14} {mode:<7} -> function", b.key.binding)
            }
            Target::Script(_) => {}
        }
    }
    for k in &custom.unbinds {
        let mode = if k.context.is_some() { "canvas" } else { "global" };
        println!("unbound  {:<14} {mode}", k.binding);
    }
    for (event, n) in loaded.scripting.hook_counts() {
        if n > 0 {
            println!("hook     {event} ({n})");
        }
    }
    match loaded.error {
        Some(err) => {
            eprintln!("error: {err}");
            1
        }
        None => {
            println!("OK: {}", path.display());
            0
        }
    }
}

/// Windows release builds have no console of their own; borrow the one of
/// the terminal that started us so output shows up there.
fn attach_console() {
    #[cfg(all(windows, not(debug_assertions)))]
    unsafe {
        use windows_sys::Win32::System::Console::{ATTACH_PARENT_PROCESS, AttachConsole};
        AttachConsole(ATTACH_PARENT_PROCESS);
    }
}
