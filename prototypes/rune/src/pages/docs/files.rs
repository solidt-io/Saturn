//! Explicit local Markdown transfer. A guest package cannot select a path
//! or write a file. Exports never overwrite an existing destination.
use super::*;
use anyhow::Context;
use std::{
    fs::File,
    io::{Read, Write},
    path::Path,
};

fn validate(path: &Path) -> Result<()> {
    ensure!(
        path.is_absolute(),
        "Enter an absolute path on this computer."
    );
    ensure!(
        path.extension().and_then(|e| e.to_str()).is_some_and(
            |ext| ext.eq_ignore_ascii_case("md") || ext.eq_ignore_ascii_case("markdown")
        ),
        "Choose a .md or .markdown file."
    );
    Ok(())
}

fn read(path: &Path) -> Result<Page> {
    validate(path)?;
    let metadata = path.symlink_metadata()?;
    ensure!(metadata.is_file(), "Select a regular Markdown file.");
    ensure!(metadata.len() <= MAX_BODY as u64, "Page exceeds 256 KiB.");
    let mut body = String::new();
    File::open(path)?
        .take(MAX_BODY as u64 + 1)
        .read_to_string(&mut body)?;
    let title = path
        .file_stem()
        .and_then(|s| s.to_str())
        .context("Missing document title")?
        .to_owned();
    let page = Page {
        title,
        body,
        ..Page::default()
    };
    page.validate()?;
    Ok(page)
}
fn write(path: &Path, body: &str) -> Result<()> {
    validate(path)?;
    ensure!(body.len() <= MAX_BODY, "Page exceeds 256 KiB.");
    let mut file =
        tempfile::NamedTempFile::new_in(path.parent().context("Missing parent directory")?)?;
    file.write_all(body.as_bytes())?;
    file.as_file().sync_all()?;
    file.persist_noclobber(path)
        .context("Choose a new file in an existing directory")?;
    Ok(())
}

fn suggested_name(title: &str) -> String {
    let name = title
        .chars()
        .take(80)
        .map(|c| {
            if c.is_alphanumeric() || matches!(c, '-' | '_' | ' ') {
                c
            } else {
                '_'
            }
        })
        .collect::<String>();
    let name = name.trim();
    format!("{}.md", if name.is_empty() { "Page" } else { name })
}

/// Picking a file only fills the field. The user can verify the path first,
/// or enter one directly when a desktop portal is unavailable.
pub(super) fn browse(s: &mut State, tx: &mut Tx) {
    let source = Scope::current(s);
    let d = current(s);
    let import = matches!(d.dialog, Some(Dialog::Import));
    let options = rune_ui::FileDialogOptions {
        title: if import {
            "Import Markdown"
        } else {
            "Export Markdown"
        }
        .into(),
        file_name: (!import).then(|| suggested_name(&d.title.text)),
        ..Default::default()
    }
    .filter("Markdown", &["md", "markdown"])
    .add_to_recent(false);
    let answer = move |s: &mut State, result: rune_ui::FileDialogResult, tx: &mut Tx| {
        if !spaces::docs_enabled(s) || !active(s) || Scope::current(s) != source {
            return;
        }
        let d = current(s);
        if !matches!(
            (&d.dialog, import),
            (Some(Dialog::Import), true) | (Some(Dialog::Export), false)
        ) {
            return;
        }
        match result {
            Ok(Some(path)) => {
                if let Some(value) = path.to_str() {
                    d.path.replace_text(value.to_string());
                    d.error = None;
                } else {
                    d.error = Some("Choose a path with a UTF-8 name.".into());
                }
            }
            Ok(None) => {}
            Err(error) => d.error = Some(format!("Enter the file path manually. {error}")),
        }
        tx.focus("doc-path", false);
    };
    if import {
        tx.open_file(options, answer);
    } else {
        tx.save_file(options, answer);
    }
}

pub(super) fn submit(s: &mut State, tx: &mut Tx) {
    let d = current(s);
    let path = Path::new(d.path.text.trim());
    let result = match d.dialog.as_ref() {
        Some(Dialog::Import) => read(path).map(Some),
        Some(Dialog::Export) => write(path, &d.body.text).map(|()| None),
        _ => return,
    };
    match result {
        Err(error) => d.error = Some(format!("{error:#}")),
        Ok(Some(page)) => follow(s, Target::Create(page), tx),
        Ok(None) => {
            d.dialog = None;
            d.error = None;
            s.notice = Some("Exported the Markdown body.".into());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_a_markdown_body_crosses_the_boundary() -> Result<()> {
        assert_eq!(suggested_name(" ../ø/plan "), "___ø_plan.md");
        assert_eq!(suggested_name("  "), "Page.md");
        let temp = tempfile::tempdir()?;
        let path = temp.path().join("Shared plan.md");
        write(&path, "søndag 🪐")?;
        assert!(write(&path, "overwritten").is_err());
        let page = read(&path)?;
        assert_eq!(page.title, "Shared plan");
        assert_eq!(page.body, "søndag 🪐");
        assert_eq!(
            (page.id, page.version, page.task, page.parent),
            (0, 0, None, None)
        );
        assert!(write(Path::new("relative.md"), "").is_err());
        assert!(write(&temp.path().join("file.db"), "example").is_err());
        std::fs::write(&path, "a".repeat(MAX_BODY + 1))?;
        assert!(read(&path).is_err());
        Ok(())
    }
}
