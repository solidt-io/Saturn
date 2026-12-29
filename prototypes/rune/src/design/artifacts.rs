//! A portable local review file. There is no client RPC or agent runtime
//! in the exported page. Import creates a draft against the exact base.
use super::*;
use anyhow::{Context, Result, ensure};
use sha2::{Digest, Sha256};
use std::io::{Read, Write};
use std::path::Path;

const PAGE: &str = include_str!("../../../artifacts/index.html");
const EMPTY: &str = r#"<script id="workspace" type="application/json">null</script>"#;
const MAX_INPUT: u64 = 1_100_000;

pub(super) fn can_export(s: &State) -> bool {
    let d = &s.design;
    !d.busy
        && !d.confirm
        && d.pen.is_empty()
        && d.draft().is_some_and(|draft| draft.conflict.is_none())
}

fn origin(s: &State, base: &Document) -> Result<String> {
    // Identification only. The file is untrusted even when the stamp matches.
    let bytes = serde_json::to_vec(&(s.machine(&s.design.project), &s.design.project, base))?;
    Ok(format!("{:x}", Sha256::digest(bytes)))
}

fn row(key: &str, title: String, document: &Document) -> Result<Value> {
    document.validate().map_err(anyhow::Error::msg)?;
    Ok(json!({"key":key, "title":title, "doc":document}))
}

fn snapshot(s: &State) -> Result<String> {
    ensure!(can_export(s), "Finish the current design operation first.");
    let d = &s.design;
    let draft = d.draft().context("No design to export.")?;
    let mut variants = vec![row(
        "A",
        format!("Published v{}", draft.base.version),
        &draft.base,
    )?];
    if let Some(review) = &d.review {
        let mut title = review.proposal.map_or_else(
            || format!("History v{}", review.edit.version),
            |id| format!("Proposal #{id}"),
        );
        if review.conflict {
            title.push_str(" · conflict");
        }
        variants.push(row("B", title, &review.edit.document())?);
    } else if draft.dirty {
        variants.push(row("B", "Local draft".into(), &draft.edit.document())?);
    }
    let value = json!({
        "format":"saturn.artifacts.v1",
        "origin":origin(s,&draft.base)?,
        "selected":if variants.len()==2 {"B"} else {"A"},
        "variants":variants, "notes":[]
    });
    let encoded = serde_json::to_string(&value)?
        .replace('&', r"\u0026")
        .replace('<', r"\u003c")
        .replace('>', r"\u003e");
    let (a, b) = PAGE
        .split_once(EMPTY)
        .context("Missing Artifacts template slot")?;
    Ok(format!(
        "{a}<script id=\"workspace\" type=\"application/json\">{encoded}</script>{b}"
    ))
}

fn save(path: &Path, html: &str) -> Result<()> {
    ensure!(
        path.is_absolute()
            && path
                .extension()
                .is_some_and(|x| x.eq_ignore_ascii_case("html")),
        "Choose a new file ending in .html."
    );
    let mut tmp = tempfile::NamedTempFile::new_in(path.parent().context("Missing export folder")?)?;
    tmp.write_all(html.as_bytes())?;
    tmp.as_file().sync_all()?;
    tmp.persist_noclobber(path)
        .context("Choose an unused file name in an existing folder")?;
    Ok(())
}

pub(super) fn export(s: &mut State, tx: &mut Tx) {
    let html = match snapshot(s) {
        Ok(value) => value,
        Err(e) => {
            s.design.error = Some(e.to_string());
            return;
        }
    };
    let options = rune_ui::FileDialogOptions {
        title: "Save local review with design sources and notes".into(),
        file_name: Some("Saturn-Artifacts.html".into()),
        ..Default::default()
    }
    .filter("Artifacts", &["html"])
    .add_to_recent(false);
    tx.save_file(
        options,
        move |s: &mut State, path: rune_ui::FileDialogResult, _| match path {
            Ok(Some(mut path)) => {
                if path.extension().is_none() {
                    path.set_extension("html");
                }
                match save(&path, &html) {
                    Ok(()) => {
                        s.notice = Some(format!(
                            "Open {} in a browser to review this design.",
                            path.display()
                        ))
                    }
                    Err(e) => s.error = Some(e.to_string()),
                }
            }
            Err(e) => s.error = Some(e.to_string()),
            Ok(None) => {}
        },
    );
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct Variant {
    format: String,
    origin: String,
    doc: Document,
}

fn read(s: &State, path: &Path) -> Result<Document> {
    ensure!(
        path.is_absolute()
            && path
                .extension()
                .is_some_and(|x| x.eq_ignore_ascii_case("json")),
        "Choose a Saturn variant ending in .json."
    );
    let mut options = std::fs::File::options();
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags(
            (rustix::fs::OFlags::NONBLOCK | rustix::fs::OFlags::NOFOLLOW).bits() as i32,
        );
    }
    let file = options.read(true).open(path)?;
    ensure!(file.metadata()?.is_file(), "Select a regular variant file.");
    let mut bytes = Vec::new();
    file.take(MAX_INPUT + 1).read_to_end(&mut bytes)?;
    ensure!(
        bytes.len() as u64 <= MAX_INPUT,
        "The variant file is too large."
    );
    let item: Variant =
        serde_json::from_slice(&bytes).context("Choose the JSON file from Export variant.")?;
    ensure!(
        item.format == "saturn.variant.v1",
        "Unsupported file format."
    );
    item.doc.validate().map_err(anyhow::Error::msg)?;
    let base = &s.design.draft().context("No design is open.")?.base;
    ensure!(
        item.doc.version == base.version && item.origin == origin(s, base)?,
        "The project or published revision differs. Export the latest design before importing changes."
    );
    Ok(item.doc)
}

fn can_import(s: &State) -> bool {
    s.page == "design" && can_export(s) && !s.design.locked() && !s.design.dirty()
}

pub(super) fn import(s: &mut State, tx: &mut Tx) {
    if !can_import(s) {
        return;
    }
    // Background conditional reads change the request epoch every few seconds.
    // Bind this picker to its project instead. The file pins the exact base.
    let project = s.design.project.clone();
    let machine = s.machine(&project).to_owned();
    let options = rune_ui::FileDialogOptions {
        title: "Open variant as an unpublished draft".into(),
        ..Default::default()
    }
    .filter("Saturn variant", &["json"])
    .add_to_recent(false);
    tx.open_file(
        options,
        move |s: &mut State, result: rune_ui::FileDialogResult, _| {
            if s.design.project != project || s.machine(&project) != machine || !can_import(s) {
                if matches!(result, Ok(Some(_))) {
                    s.error = Some(
                        "The design changed while selecting a variant. Open it again from a clean draft."
                            .into(),
                    );
                }
                return;
            }
            let path = match result {
                Ok(Some(path)) => path,
                Ok(None) => return,
                Err(e) => {
                    s.design.error = Some(e.to_string());
                    return;
                }
            };
            match read(s, &path) {
                Ok(doc) => {
                    // A recovered version targets the current base and can
                    // never dismiss or accept a pending proposal.
                    let draft = s.design.draft_mut().unwrap();
                    draft.dirty = doc != draft.base;
                    draft.edit = Editor::new(doc);
                    draft.proposal = None;
                    s.design.error = None;
                    s.design.selected = None;
                    s.design.mode = Mode::Html;
                    s.design.menu = None;
                    s.notice = Some("Variant opened locally. Review the design before saving.".into());
                }
                Err(e) => s.error = Some(e.to_string()),
            }
        },
    );
}
