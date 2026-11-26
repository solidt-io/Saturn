use std::cell::RefCell;
use std::process::{Command, Stdio};
use std::rc::Rc;

use gtk::prelude::*;

pub const FILE_CHOOSER_SCHEMA: &str = "org.gtk.Settings.FileChooser";

/// GLib aborts the whole process when the file chooser can't find its GSettings schema, so check first.
fn schemas_ok() -> bool {
    gtk::gio::SettingsSchemaSource::default()
        .is_some_and(|s| s.lookup(FILE_CHOOSER_SCHEMA, true).is_some())
}

pub fn pick_folder(
    parent: &gtk::ApplicationWindow,
    done: impl FnOnce(Result<Vec<String>, String>) + 'static,
) {
    if !schemas_ok() {
        return done(Err(format!(
            "The folder dialog needs GTK's GSettings schemas ({FILE_CHOOSER_SCHEMA}); put a directory containing glib-2.0/schemas on XDG_DATA_DIRS"
        )));
    }
    let dialog = gtk::FileChooserNative::new(
        Some("Add folders"),
        Some(parent),
        gtk::FileChooserAction::SelectFolder,
        Some("_Add"),
        Some("_Cancel"),
    );
    dialog.set_select_multiple(true);
    dialog.set_modal(true);
    let keep = Rc::new(RefCell::new(Some(dialog.clone())));
    let done = RefCell::new(Some(done));
    dialog.connect_response(move |d, r| {
        let dirs = if r == gtk::ResponseType::Accept {
            d.filenames()
                .into_iter()
                .map(|p| p.to_string_lossy().into_owned())
                .filter(|p| !p.is_empty())
                .collect()
        } else {
            Vec::new()
        };
        if let Some(f) = done.borrow_mut().take() {
            f(Ok(dirs));
        }
        keep.borrow_mut().take();
    });
    dialog.show();
}

fn clipboard() -> gtk::Clipboard {
    gtk::Clipboard::get(&gtk::gdk::SELECTION_CLIPBOARD)
}

pub fn clipboard_read(done: impl FnOnce(String) + 'static) {
    clipboard().request_text(move |_, t| done(t.unwrap_or_default().to_owned()));
}

pub fn clipboard_write(text: &str) {
    let c = clipboard();
    c.set_text(text);
    c.store();
}

pub fn is_web(url: &str) -> bool {
    url.starts_with("http:") || url.starts_with("https:")
}

/// Hands a web link to the desktop's browser; anything that isn't http(s) is dropped.
pub fn open_external(url: &str) {
    if !is_web(url) {
        return;
    }
    match Command::new("xdg-open")
        .arg(url)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::inherit())
        .spawn()
    {
        Ok(mut child) => {
            std::thread::spawn(move || child.wait());
        }
        Err(e) => eprintln!("saturn-desktop: could not run xdg-open for {url}: {e}"),
    }
}
