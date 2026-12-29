//! Public LSP positions use UTF-16. Editor transactions use UTF-8 bytes of
//! one normalized revision. Reject positions inside surrogate pairs, stale
//! versioned edits, overlapping edits and server-initiated file operations.
use super::*;
use anyhow::{Context, Result, bail, ensure};
use saturn_rune::editor::{Change, validate_edits};
use std::collections::BTreeMap;

pub struct Lines<'a> {
    text: &'a str,
    offsets: Vec<usize>,
}

impl<'a> Lines<'a> {
    pub fn new(text: &'a str) -> Self {
        let mut offsets = vec![0];
        offsets.extend(text.match_indices('\n').map(|(i, _)| i + 1));
        Self { text, offsets }
    }

    pub fn position(&self, at: usize) -> Value {
        let at = self.text.floor_char_boundary(at);
        let line = self.offsets.partition_point(|index| *index <= at) - 1;
        let column = self.text[self.offsets[line]..at].encode_utf16().count();
        json!({"line":line,"character":column})
    }

    pub fn byte(&self, position: &Value) -> Result<usize> {
        let line = position["line"].as_u64().context("Missing line")?;
        let column = position["character"].as_u64().context("Missing column")?;
        let line = usize::try_from(line)?;
        if line == self.offsets.len() && column == 0 {
            return Ok(self.text.len());
        }
        let &start = self
            .offsets
            .get(line)
            .context("Line outside the document")?;
        let end = self
            .offsets
            .get(line + 1)
            .map_or(self.text.len(), |i| i - 1);
        let mut at = 0;
        for (i, c) in self.text[start..end].char_indices() {
            if at == column {
                return Ok(start + i);
            }
            at += c.len_utf16() as u64;
            ensure!(at <= column, "Position splits a UTF-16 surrogate pair");
        }
        ensure!(at == column, "Column outside the document");
        Ok(end)
    }

    pub fn span(&self, range: &Value) -> Result<std::ops::Range<usize>> {
        let start = self.byte(&range["start"])?;
        let end = self.byte(&range["end"])?;
        ensure!(start <= end, "Invalid language server range");
        Ok(start..end)
    }

    pub fn translate(&self, edits: &[Value]) -> Result<Vec<Change>> {
        ensure!(
            !edits.is_empty() && edits.len() <= 512,
            "Invalid edit count"
        );
        let mut result = Vec::with_capacity(edits.len());
        for edit in edits {
            let span = self.span(edit.get("range").unwrap_or(&edit["replace"]))?;
            let text = edit["newText"].as_str().context("Missing edit text")?;
            ensure!(!text.contains('\0'), "Edit contains binary data");
            result.push((span.start, span.end, text.replace("\r\n", "\n")));
        }
        result.sort_by_key(|(start, end, _)| (*start, *end));
        validate_edits(self.text, &result)?;
        Ok(result)
    }
}

pub struct RawEdits {
    pub version: Option<u64>,
    pub edits: Vec<Value>,
}

pub type Changes = BTreeMap<String, RawEdits>;

pub fn workspace(launch: &Launch, data: &Value) -> Result<Changes> {
    let mut plans = BTreeMap::new();
    let mut count = 0;
    let mut insert = |uri: &str, version: Option<u64>, edits: &Value| -> Result<()> {
        let path = launch.relative(uri)?;
        let edits = edits.as_array().context("Expected text edits")?;
        count += edits.len();
        ensure!(
            plans.len() < 16 && count <= 512,
            "Change exceeds 16 files or 512 edits"
        );
        ensure!(
            plans
                .insert(
                    path,
                    RawEdits {
                        version,
                        edits: edits.clone()
                    }
                )
                .is_none(),
            "Duplicate file editing request"
        );
        Ok(())
    };
    if let Some(changes) = data["documentChanges"].as_array() {
        for entry in changes {
            ensure!(
                entry["kind"].is_null(),
                "File creation, rename and deletion are unavailable"
            );
            let file = &entry["textDocument"];
            let uri = file["uri"].as_str().context("Missing target file")?;
            let version = if file["version"].is_null() {
                None
            } else {
                Some(
                    file["version"]
                        .as_u64()
                        .context("Invalid document version")?,
                )
            };
            insert(uri, version, &entry["edits"])?;
        }
    } else if let Some(changes) = data["changes"].as_object() {
        for (uri, edits) in changes {
            insert(uri, None, edits)?
        }
    } else {
        bail!("The language server did not propose a text edit");
    }
    ensure!(!plans.is_empty(), "Nothing to change");
    Ok(plans)
}

pub struct FileEdits {
    pub path: String,
    pub version: u64,
    pub document: u64,
    pub changes: Vec<Change>,
}

impl FileEdits {
    pub fn for_buffer(b: &Buffer, changes: Vec<Change>) -> Self {
        Self {
            path: b.path.clone(),
            version: b.doc.version,
            document: b.doc.id,
            changes,
        }
    }

    fn validate(&self, b: &Buffer) -> Result<()> {
        ensure!(
            b.doc.id == self.document && b.doc.version == self.version,
            "{} changed before applying edits",
            self.path
        );
        ensure!(
            b.text.preedit().is_none() && !b.recovery_pending(),
            "{} has pending input",
            self.path
        );
        validate_edits(&b.text.text, &self.changes)
    }
}

pub fn apply(pane: &mut Pane, files: &[FileEdits]) -> Result<()> {
    for b in &mut pane.tabs {
        b.sync();
    }
    let mut seen = std::collections::HashSet::new();
    for file in files {
        ensure!(seen.insert(file.document), "Duplicate editor target");
        let b = pane
            .tabs
            .iter()
            .find(|t| t.doc.id == file.document)
            .context("A target file was closed")?;
        file.validate(b)?;
    }
    // Both passes run on the window thread without yielding. The second
    // pass receives the exact revisions validated in the first one.
    for file in files {
        let b = pane
            .tabs
            .iter_mut()
            .find(|t| t.doc.id == file.document)
            .unwrap();
        b.transaction(file.version, &file.changes)?;
    }
    Ok(())
}

pub fn completion(
    lines: &Lines<'_>,
    item: &Value,
    prefix: std::ops::Range<usize>,
) -> Result<Vec<Change>> {
    ensure!(item["insertTextFormat"] != 2, "Snippets are unavailable");
    let mut edits = item["additionalTextEdits"]
        .as_array()
        .cloned()
        .unwrap_or_default();
    if item["textEdit"].is_object() {
        edits.push(item["textEdit"].clone());
    } else {
        let text = item["insertText"]
            .as_str()
            .or_else(|| item["label"].as_str())
            .context("Empty completion")?;
        edits.push(json!({"range":{"start":lines.position(prefix.start),"end":lines.position(prefix.end)},"newText":text}));
    }
    lines.translate(&edits)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn completion_and_import_apply_together_and_undo_together() -> Result<()> {
        let source = "let x = 🪐sat";
        let lines = Lines::new(source);
        let at = source.find("sat").unwrap();
        let zero = lines.position(0);
        let prefix = at..source.len();
        let completion_item = json!({
            "label":"saturn",
            "additionalTextEdits":[{"range":{"start":zero,"end":zero},"newText":"use universe;\r\n"}]
        });
        let changes = completion(&lines, &completion_item, prefix.clone())?;
        let mut b = Buffer::new("x.rs".into(), source, "rev".into());
        b.transaction(0, &changes)?;
        assert_eq!(b.text.text, "use universe;\nlet x = 🪐saturn");
        b.history_step(false, false);
        assert_eq!(b.text.text, source);
        let snippet = json!({"insertTextFormat":2,"insertText":"\u{24}0"});
        assert!(completion(&lines, &snippet, prefix.clone()).is_err());
        let overlap = json!({
            "label":"one",
            "additionalTextEdits":[{"range":{"start":zero,"end":lines.position(source.len())},"newText":"two"}]
        });
        assert!(completion(&lines, &overlap, prefix).is_err());
        Ok(())
    }

    #[test]
    fn a_workspace_action_only_reaches_existing_checkout_files() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let launch = Launch {
            provider: Provider::for_path("x.c").unwrap(),
            exe: Default::default(),
            root: dir.path().canonicalize()?,
        };
        std::fs::write(dir.path().join("x.c"), "one")?;
        let file = launch.uri("x.c")?;
        let lines = Lines::new("one");
        let text_edit =
            json!({"range":{"start":lines.position(0),"end":lines.position(3)},"newText":"two"});
        let proposal = json!({
            "documentChanges":[{"textDocument":{"uri":file,"version":3},"edits":[text_edit]}]
        });
        let changes = workspace(&launch, &proposal)?;
        assert_eq!(changes["x.c"].version, Some(3));
        assert_eq!(
            lines.translate(&changes["x.c"].edits)?,
            vec![(0, 3, "two".to_string())]
        );
        for kind in ["rename", "delete", "create"] {
            let input = json!({"documentChanges":[{"kind":kind,"uri":file}]});
            assert!(workspace(&launch, &input).is_err());
        }
        let oversized = json!({"changes":{(file.clone()):vec![text_edit;513]}});
        assert!(workspace(&launch, &oversized).is_err());
        assert_eq!(std::fs::read_to_string(dir.path().join("x.c"))?, "one");
        Ok(())
    }

    #[test]
    fn utf16_and_changes_validate_before_mutation() -> Result<()> {
        let source = "a🪐b\næøå\n";
        let lines = Lines::new(source);
        for (byte, _) in source
            .char_indices()
            .chain(std::iter::once((source.len(), '\0')))
        {
            assert_eq!(lines.byte(&lines.position(byte))?, byte);
        }
        assert!(lines.byte(&json!({"line":0,"character":2})).is_err());
        let edits = vec![
            json!({"range":{"start":{"line":0,"character":1},"end":{"line":0,"character":3}},"newText":"ø"}),
        ];
        assert_eq!(lines.translate(&edits)?, vec![(1, 5, "ø".into())]);
        let mut pane = Pane::default();
        for path in ["x", "y"] {
            pane.tabs
                .push(Buffer::new(path.into(), source, "r1".into()))
        }
        let files = pane
            .tabs
            .iter()
            .map(|b| FileEdits::for_buffer(b, lines.translate(&edits).unwrap()))
            .collect::<Vec<_>>();
        pane.tabs[1].text.insert("late ");
        assert!(apply(&mut pane, &files).is_err());
        assert_eq!(pane.tabs[0].text.text, source);
        Ok(())
    }
}
