//! Web file transfer is limited to a single file explicitly selected by the
//! user. The hidden input holds a capability, never a path on the server.
use super::*;
use wasm_bindgen::{JsCast, JsValue};
use wasm_bindgen_futures::{JsFuture, spawn_local};
use web_sys::{Blob, BlobPropertyBag, File, HtmlAnchorElement, HtmlInputElement, Url};

fn picker() -> Option<HtmlInputElement> {
    web_sys::window()?
        .document()?
        .get_element_by_id("spaces-import")?
        .dyn_into()
        .ok()
}

fn selected() -> Option<File> {
    picker()?.files()?.get(0)
}

pub(in crate::pages) fn reset() {
    if let Some(element) = picker() {
        element.set_value("");
    }
}

pub(in crate::pages) fn watch_import(s: &mut State, tx: &mut Tx) -> bool {
    if !matches!(
        library(s).and_then(|d| d.dialog.as_ref()),
        Some(Dialog::Import)
    ) {
        if selected().is_some() {
            reset();
        }
        return false;
    }
    tx.wake_at(tx.clock() + 0.25);
    let name = selected().map(|file| file.name()).unwrap_or_default();
    let d = current(s);
    if name != d.path.text {
        d.path.replace_text(name);
        d.error = None;
        return true;
    }
    false
}

fn browse(s: &mut State) {
    if let Some(input) = picker() {
        input.click();
    } else {
        current(s).error = Some("The browser file picker is unavailable.".into());
    }
}

pub(super) fn instructions(t: &Appearance, d: &Library, import: bool) -> El {
    if !import {
        return note(
            t,
            "Download the current Markdown body. Task links and history remain in this workspace.",
        );
    }
    col()
        .w_full()
        .gap(12.)
        .child(note(
            t,
            "Choose a UTF-8 Markdown file up to 256 KiB. Review the draft before saving.",
        ))
        .child(
            line()
                .w_full()
                .child(button(t, "doc-browse", "Browse", false).on_press(browse))
                .child(flex(
                    label(
                        if d.path.text.is_empty() {
                            "No file selected"
                        } else {
                            &d.path.text
                        },
                        t.small_font,
                        500.,
                        t.muted,
                    )
                    .truncate(),
                )),
        )
}

async fn read(file: File) -> Result<Value, String> {
    let name = file.name();
    let title = name
        .rsplit_once('.')
        .filter(|(_, ext)| matches!(ext.to_ascii_lowercase().as_str(), "md" | "markdown"))
        .map(|(stem, _)| stem)
        .ok_or("Choose a .md or .markdown file.")?;
    if file.size() > MAX_BODY as f64 {
        return Err("Page exceeds 256 KiB.".into());
    }
    let bytes = JsFuture::from(file.array_buffer())
        .await
        .map_err(|_| "Could not read the file.")?;
    let body = String::from_utf8(js_sys::Uint8Array::new(&bytes).to_vec())
        .map_err(|_| "Choose a UTF-8 file.")?;
    let page = Page {
        title: title.into(),
        body,
        ..Page::default()
    };
    page.validate().map_err(|e| e.to_string())?;
    Ok(json!(page))
}

fn download(d: &Library) -> Result<(), JsValue> {
    let document = web_sys::window()
        .and_then(|w| w.document())
        .ok_or(JsValue::NULL)?;
    let link: HtmlAnchorElement = document.create_element("a")?.dyn_into()?;
    let name: String = d
        .title
        .text
        .chars()
        .take(80)
        .map(|c| {
            if c.is_alphanumeric() || matches!(c, '-' | '_' | ' ') {
                c
            } else {
                '_'
            }
        })
        .collect();
    let stem = name.trim();
    link.set_download(&format!(
        "{}.md",
        if stem.is_empty() { "Page" } else { stem }
    ));
    let options = BlobPropertyBag::new();
    options.set_type("text/markdown;charset=utf-8");
    let parts = js_sys::Array::of1(&JsValue::from_str(&d.body.text));
    let blob = Blob::new_with_str_sequence_and_options(&parts, &options)?;
    let source = Url::create_object_url_with_blob(&blob)?;
    link.set_href(&source);
    link.click();
    Url::revoke_object_url(&source)
}

pub(super) fn submit(s: &mut State, tx: &mut Tx) {
    let d = current(s);
    match d.dialog.as_ref() {
        Some(Dialog::Import) => {
            let Some(file) = selected() else {
                d.error = Some("Choose a Markdown file first.".into());
                return;
            };
            reset();
            d.pending_write = true;
            d.dialog = None;
            d.error = None;
            crate::requests::schedule(
                s,
                tx,
                move |done| {
                    spawn_local(async move {
                        done(read(file).await);
                    });
                    Ok(())
                },
                |s, result, tx| {
                    let d = current(s);
                    d.pending_write = false;
                    match result
                        .and_then(|page| serde_json::from_value(page).map_err(|e| e.to_string()))
                    {
                        Ok(page) => follow(s, Target::Create(page), tx),
                        Err(message) => {
                            d.dialog = Some(Dialog::Import);
                            d.error = Some(message);
                        }
                    }
                },
            );
        }
        Some(Dialog::Export) if d.body.text.len() > MAX_BODY => {
            d.error = Some("Page exceeds 256 KiB.".into())
        }
        Some(Dialog::Export) => match download(d) {
            Ok(()) => {
                d.dialog = None;
                d.error = None;
                s.notice = Some("Markdown download requested.".into());
            }
            Err(_) => d.error = Some("Could not start the download.".into()),
        },
        _ => {}
    }
}
