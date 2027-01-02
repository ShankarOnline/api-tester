//! The window's menu bar: File, Edit, View and Help, as a desktop app has.
//!
//! Items that change what the page shows (open a collection, switch
//! screens, save, About) are sent to the page as a `menu` event with the
//! item's id; the page does the work, as if its own button was pressed.
//! Items the window can do itself (zoom, full screen, quit) are done here.
//! The Help menu's pages open in the app's own Help screen, from the
//! handbook compiled into it: no network needed.

use std::sync::Mutex;
use tauri::menu::{Menu, MenuEvent, MenuItem, PredefinedMenuItem, Submenu};
use tauri::{AppHandle, Emitter, Manager, Runtime};
use tauri_plugin_opener::OpenerExt;

const REPO: &str = "https://github.com/ShankarOnline/hermetic";

/// Help pages, by menu id: (label, where it is on GitHub). In the app
/// they open from the built-in handbook (see [`doc`]).
pub const HELP: &[(&str, &str, &str)] = &[
    ("help:readme", "Getting started", "/#readme"),
    (
        "help:user-guide",
        "User guide",
        "/blob/main/docs/user-guide.md",
    ),
    (
        "help:test-files",
        "Writing tests",
        "/blob/main/docs/test-files.md",
    ),
    (
        "help:bruno",
        "Bruno collections",
        "/blob/main/docs/bruno.md",
    ),
    ("help:http", ".http files", "/blob/main/docs/http.md"),
    ("help:scripts", "Scripts", "/blob/main/docs/scripts.md"),
    ("help:auth", "Auth", "/blob/main/docs/auth.md"),
    (
        "help:import",
        "Importing from other tools",
        "/blob/main/docs/import.md",
    ),
    (
        "help:api-docs",
        "API docs from tests",
        "/blob/main/docs/api-docs.md",
    ),
    ("help:uml", "Diagrams of your API", "/blob/main/docs/uml.md"),
    (
        "help:ci",
        "Reports, contracts and CI",
        "/blob/main/docs/ci.md",
    ),
    (
        "help:suites",
        "Suites, recordings and mocks",
        "/blob/main/docs/suites.md",
    ),
    (
        "help:secrets",
        "Keeping secrets out of git",
        "/blob/main/docs/secrets.md",
    ),
    ("help:git", "Git in the app", "/blob/main/docs/git.md"),
    (
        "help:stability",
        "What stays the same",
        "/blob/main/docs/stability.md",
    ),
];

/// The handbook page a Help menu item shows, like "docs/auth.md".
fn doc(id: &str) -> Option<&'static str> {
    let (_, _, path) = HELP.iter().find(|(i, _, _)| *i == id)?;
    Some(path.strip_prefix("/blob/main/").unwrap_or("README.md"))
}

/// The other links: the same menu ids the About box uses.
fn link(id: &str) -> Option<String> {
    if let Some((_, _, path)) = HELP.iter().find(|(i, _, _)| *i == id) {
        return Some(format!("{REPO}{path}"));
    }
    Some(match id {
        "help:site" => "https://toggleminds.com/hermetic".to_string(),
        "help:releases" => format!("{REPO}/releases"),
        "help:issue" => format!("{REPO}/issues/new"),
        "help:repo" => REPO.to_string(),
        "help:license" => format!("{REPO}/blob/main/LICENSE"),
        "help:third-party" => format!("{REPO}/blob/main/THIRD_PARTY.md"),
        _ => return None,
    })
}

/// Whether the editor screen has files with unsaved changes, as the page
/// last said. Only then are quitting and closing the window held for it.
#[derive(Default)]
pub struct Unsaved(std::sync::atomic::AtomicBool);

impl Unsaved {
    pub fn get(&self) -> bool {
        self.0.load(std::sync::atomic::Ordering::SeqCst)
    }
    pub fn set(&self, unsaved: bool) {
        self.0.store(unsaved, std::sync::atomic::Ordering::SeqCst);
    }
}

/// How far the page is zoomed (1.0 is 100%).
#[derive(Default)]
pub struct Zoom(Mutex<Option<f64>>);

pub fn build<R: Runtime>(app: &AppHandle<R>) -> tauri::Result<Menu<R>> {
    let item =
        |id: &str, label: &str, keys: Option<&str>| MenuItem::with_id(app, id, label, true, keys);
    let sep = || PredefinedMenuItem::separator(app);

    let file = Submenu::with_items(
        app,
        "&File",
        true,
        &[
            &item("file:new", "New file", Some("CmdOrCtrl+N"))?,
            &item("file:open", "Open file…", Some("CmdOrCtrl+O"))?,
            &sep()?,
            &item(
                "file:open-collection",
                "Open collection…",
                Some("CmdOrCtrl+Shift+O"),
            )?,
            &item("file:import", "Import Postman or OpenAPI…", None)?,
            &sep()?,
            // No shortcut here: the page already answers Ctrl+S, and a
            // menu shortcut would take the key from it.
            &item("file:save", "Save (Ctrl+S)", None)?,
            &item("file:save-as", "Save as…", Some("CmdOrCtrl+Shift+S"))?,
            &item("file:close", "Close file", Some("CmdOrCtrl+W"))?,
            &sep()?,
            &item("file:quit", "Quit", Some("CmdOrCtrl+Q"))?,
        ],
    )?;
    let edit = Submenu::with_items(
        app,
        "&Edit",
        true,
        &[
            &PredefinedMenuItem::undo(app, None)?,
            &PredefinedMenuItem::redo(app, None)?,
            &sep()?,
            &PredefinedMenuItem::cut(app, None)?,
            &PredefinedMenuItem::copy(app, None)?,
            &PredefinedMenuItem::paste(app, None)?,
            &sep()?,
            &PredefinedMenuItem::select_all(app, None)?,
        ],
    )?;
    let view = Submenu::with_items(
        app,
        "&View",
        true,
        &[
            &item("view:webhooks", "Webhooks", Some("CmdOrCtrl+1"))?,
            &item("view:tests", "Tests", Some("CmdOrCtrl+2"))?,
            &item("view:collections", "Collections", Some("CmdOrCtrl+3"))?,
            &item("view:editor", "Editor", Some("CmdOrCtrl+4"))?,
            &item("view:help", "Help", Some("CmdOrCtrl+5"))?,
            &sep()?,
            &item("view:zoom-in", "Zoom in", Some("CmdOrCtrl+="))?,
            &item("view:zoom-out", "Zoom out", Some("CmdOrCtrl+-"))?,
            &item("view:zoom-reset", "Actual size", Some("CmdOrCtrl+0"))?,
            &sep()?,
            &item("view:fullscreen", "Full screen", Some("F11"))?,
        ],
    )?;
    let mut help_items: Vec<MenuItem<R>> = Vec::new();
    for (id, label, _) in HELP {
        help_items.push(item(
            id,
            label,
            if *id == "help:readme" {
                Some("F1")
            } else {
                None
            },
        )?);
    }
    let help = Submenu::with_id(app, "help", "&Help", true)?;
    for i in &help_items {
        help.append(i)?;
    }
    help.append(&sep()?)?;
    help.append(&item(
        "help:save-handbook",
        "Save the handbook as HTML…",
        None,
    )?)?;
    help.append(&item("help:releases", "What's new", None)?)?;
    help.append(&item("help:site", "Hermetic website", None)?)?;
    help.append(&item("help:issue", "Report a problem…", None)?)?;
    help.append(&sep()?)?;
    help.append(&item("about", "About Hermetic", None)?)?;

    Menu::with_items(app, &[&file, &edit, &view, &help])
}

/// Opens a help link in the browser. Only the links above: the page can't
/// ask for any other.
pub fn open_link<R: Runtime>(app: &AppHandle<R>, id: &str) -> Result<(), String> {
    let url = link(id).ok_or_else(|| format!("no such link: {id}"))?;
    app.opener()
        .open_url(url, None::<&str>)
        .map_err(|e| e.to_string())
}

pub fn on_event<R: Runtime>(app: &AppHandle<R>, event: MenuEvent) {
    let id = event.id().as_ref();
    let window = app.get_webview_window("main");
    match id {
        // With unsaved files the page asks first, then calls `quit`.
        "file:quit" if !app.state::<Unsaved>().get() => app.exit(0),
        "view:fullscreen" => {
            if let Some(w) = window {
                let full = w.is_fullscreen().unwrap_or(false);
                let _ = w.set_fullscreen(!full);
            }
        }
        "view:zoom-in" | "view:zoom-out" | "view:zoom-reset" => {
            let zoom = app.state::<Zoom>();
            let mut level = zoom.0.lock().unwrap();
            let now = level.unwrap_or(1.0);
            let next = match id {
                "view:zoom-in" => (now + 0.1).min(3.0),
                "view:zoom-out" => (now - 0.1).max(0.5),
                _ => 1.0,
            };
            *level = Some(next);
            if let Some(w) = window {
                let _ = w.set_zoom(next);
            }
        }
        // A page of the handbook: the Help screen shows it.
        id if doc(id).is_some() => {
            let page = format!("doc:{}", doc(id).unwrap_or_default());
            let _ = app.emit_to("main", "menu", page);
        }
        id if link(id).is_some() => {
            let _ = open_link(app, id);
        }
        // The rest is the page's to do.
        id => {
            let _ = app.emit_to("main", "menu", id);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn help_links() {
        assert_eq!(
            link("help:auth").unwrap(),
            "https://github.com/ShankarOnline/hermetic/blob/main/docs/auth.md"
        );
        assert!(link("help:site").unwrap().starts_with("https://"));
        // The page can't open anything else.
        assert_eq!(link("https://evil.example"), None);
        assert_eq!(link("file:open"), None);
        // In the app, every Help page comes from the built-in handbook.
        assert_eq!(doc("help:readme"), Some("README.md"));
        assert_eq!(doc("help:auth"), Some("docs/auth.md"));
        assert_eq!(doc("help:user-guide"), Some("docs/user-guide.md"));
        assert_eq!(doc("help:site"), None);
        for (id, label, _) in HELP {
            let page = hermetic::manual::page(doc(id).unwrap());
            assert_eq!(page.map(|p| p.title), Some(*label), "{id}");
        }
    }
}
