//! C4 Studio: a desktop editor for C4 software architecture models, built on
//! GPUI (the UI framework behind the Zed editor).

// Release builds on Windows are GUI apps, so no console window opens with them.
#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

mod cli;
mod editor;
mod palette;
mod scripting;
mod shortcuts;
mod text_input;
mod theme;

use std::{borrow::Cow, path::PathBuf};

use gpui::{App, Bounds, prelude::*, TitlebarOptions, WindowBounds, WindowOptions, px, size};
use gpui_platform::application;

/// Expands `secondary` to Cmd on macOS and Ctrl elsewhere.
pub fn key(binding: &str) -> &'static str {
    let modifier = if cfg!(target_os = "macos") { "cmd" } else { "ctrl" };
    Box::leak(binding.replace("secondary", modifier).into_boxed_str())
}

fn main() {
    env_logger::Builder::from_env(env_logger::Env::default().default_filter_or("warn")).init();
    // Finder can pass a `-psn_…` process serial number; ignore it.
    let args: Vec<String> = std::env::args().skip(1).filter(|a| !a.starts_with("-psn_")).collect();
    if let Some(code) = cli::run(&args) {
        std::process::exit(code);
    }
    let file = args.first().map(PathBuf::from);

    application().run(move |cx: &mut App| {
        let fonts: Vec<Cow<'static, [u8]>> = vec![
            Cow::Borrowed(include_bytes!("../assets/fonts/Inter-Regular.ttf")),
            Cow::Borrowed(include_bytes!("../assets/fonts/Inter-Medium.ttf")),
            Cow::Borrowed(include_bytes!("../assets/fonts/Inter-SemiBold.ttf")),
            Cow::Borrowed(include_bytes!("../assets/fonts/Inter-Bold.ttf")),
        ];
        // Inter is TrueType (glyf) on purpose: macOS's font engine drew nothing
        // for the CFF-flavoured .otf files.
        match cx.text_system().add_fonts(fonts) {
            Ok(()) => {
                if !cx.text_system().all_font_names().iter().any(|n| n == "Inter") {
                    eprintln!("the bundled Inter font was added but no \"Inter\" family is available; text will use a fallback font");
                }
            }
            Err(err) => eprintln!("couldn't load the bundled Inter font: {err}"),
        }

        shortcuts::bind_keys(cx);
        cx.on_action(|_: &editor::Quit, cx| cx.quit());

        let file = file.clone();
        let bounds = Bounds::centered(None, size(px(1480.0), px(920.0)), cx);
        cx.open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                titlebar: Some(TitlebarOptions {
                    title: Some("C4 Studio".into()),
                    ..Default::default()
                }),
                window_min_size: Some(size(px(980.0), px(620.0))),
                focus: true,
                ..Default::default()
            },
            move |window, cx| {
                cx.new(move |cx| {
                    let mut editor = editor::Editor::new(c4_core::model::Workspace::new("Untitled workspace"), None, window, cx);
                    if let Some(path) = file {
                        editor.load_from(path, cx);
                    }
                    editor
                })
            },
        )
        .detach_and_log_err(cx);
        cx.on_window_closed(|cx, _| cx.quit()).detach();
        cx.activate(true);
    });
}
