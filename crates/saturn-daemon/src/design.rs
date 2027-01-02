//! A project owns one versioned design. Agent updates leave the user's sketch intact.
use crate::core::{Core, R};
use rusqlite::{OptionalExtension, params};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Default, Serialize, Deserialize, Clone)]
#[serde(rename_all = "camelCase")]
struct VisualComponent {
    id: String,
    kind: String,
    text: String,
    x: u16,
    y: u16,
    w: u16,
    h: u16,
}

#[derive(Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Design {
    version: u64,
    html: String,
    css: String,
    purposes: BTreeMap<String, String>,
    strokes: Vec<Vec<[u16; 2]>>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    components: Vec<VisualComponent>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Request {
    project_id: Option<String>,
    session: Option<String>,
    version: Option<u64>,
    revision: Option<u64>,
    proposal: Option<u64>,
    html: Option<String>,
    css: Option<String>,
    purposes: Option<BTreeMap<String, String>>,
    strokes: Option<Vec<Vec<[u16; 2]>>>,
    components: Option<Vec<VisualComponent>>,
}

pub fn handle(c: &Core, params: Value, method: &str) -> R<Value> {
    let a: Request = serde_json::from_value(params)?;
    let id = match (a.session.as_ref(), a.project_id) {
        (Some(s), None) => c.session(s)?.project_id,
        (None, Some(id)) => id,
        _ => anyhow::bail!("Select one project or session"),
    };
    c.project(&id)?;
    if method == "design.history" {
        return Ok(serde_json::to_value(c.store.design_history(&id)?)?);
    }
    if method == "design.proposals" {
        let db = c.store.conn();
        let mut stmt = db.prepare(
            "select id,session,version from design_proposals where project=? order by id desc",
        )?;
        let rows = stmt.query_map([&id], |r| Ok(json!({"id":r.get::<_,u64>(0)?, "session":r.get::<_,String>(1)?, "version":r.get::<_,u64>(2)?})))?;
        return Ok(Value::Array(rows.collect::<Result<_, _>>()?));
    }
    if matches!(method, "design.preview" | "design.dismiss") {
        let proposal = a
            .proposal
            .ok_or_else(|| anyhow::anyhow!("Select a proposal"))?;
        let db = c.store.conn();
        if method == "design.dismiss" {
            return Ok(json!(
                db.execute(
                    "delete from design_proposals where project=? and id=?",
                    params![id, proposal]
                )? == 1
            ));
        }
        let text: String = db
            .query_row(
                "select document from design_proposals where project=? and id=?",
                params![id, proposal],
                |r| r.get(0),
            )
            .optional()?
            .ok_or_else(|| anyhow::anyhow!("Proposal unavailable"))?;
        return Ok(serde_json::from_str(&text)?);
    }
    let proposing = method == "design.propose";
    anyhow::ensure!(
        !proposing || a.strokes.is_none(),
        "Proposals must preserve sketches"
    );
    let save = method == "design.save" || proposing;
    let key = format!("design:{id}");
    let previous = c.store.get(&key);
    let mut doc: Design = previous
        .as_deref()
        .map(serde_json::from_str)
        .transpose()?
        .unwrap_or_default();
    if let Some(revision) = a.revision {
        anyhow::ensure!(
            !save && a.version.is_none() && revision > 0,
            "Invalid revision request"
        );
        return if doc.version == revision {
            Ok(serde_json::to_value(doc)?)
        } else {
            Ok(serde_json::from_str(
                &c.store.design_revision(&id, revision)?,
            )?)
        };
    }
    if !save && a.version == Some(doc.version) {
        return Ok(Value::Null);
    }
    if save {
        anyhow::ensure!(
            a.version == Some(doc.version),
            "Design changed. Read the latest version before saving."
        );
        if let Some(html) = a.html {
            doc.html = html;
        }
        if let Some(css) = a.css {
            doc.css = css;
        }
        if let Some(purposes) = a.purposes {
            doc.purposes = purposes;
        }
        if let Some(strokes) = a.strokes {
            doc.strokes = strokes;
        }
        if let Some(components) = a.components {
            doc.components = components;
        }
        anyhow::ensure!(
            doc.strokes.len() <= 500
                && doc.strokes.iter().map(Vec::len).sum::<usize>() <= 30000
                && doc
                    .strokes
                    .iter()
                    .flatten()
                    .all(|[x, y]| *x <= 1200 && *y <= 800),
            "Invalid sketch or too many points"
        );
        anyhow::ensure!(
            doc.purposes.len() <= 500
                && doc.purposes.iter().all(|(id, text)| !id.trim().is_empty()
                    && id.len() <= 128
                    && text.len() <= 4096),
            "Invalid element purpose"
        );
        anyhow::ensure!(doc.components.len() <= 100, "Too many visual components");
        let mut component_ids = BTreeSet::new();
        for component in &doc.components {
            anyhow::ensure!(
                !component.id.is_empty()
                    && component.id.len() <= 128
                    && component
                        .id
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
                    && component_ids.insert(component.id.clone()),
                "Visual component ids must be unique and url-safe"
            );
            anyhow::ensure!(
                matches!(component.kind.as_str(), "button" | "input" | "text"),
                "Invalid visual component kind"
            );
            anyhow::ensure!(component.text.len() <= 4096, "Visual component text is too long");
            anyhow::ensure!(
                component.w > 0
                    && component.h > 0
                    && u32::from(component.x) + u32::from(component.w) <= 1200
                    && u32::from(component.y) + u32::from(component.h) <= 800,
                "Visual component is outside the 1200 by 800 canvas"
            );
        }
        if proposing {
            let session = a
                .session
                .ok_or_else(|| anyhow::anyhow!("Proposals require a session"))?;
            let text = serde_json::to_string(&doc)?;
            anyhow::ensure!(text.len() <= 999_990, "Design exceeds 1 MB");
            anyhow::ensure!(
                text != previous
                    .as_deref()
                    .unwrap_or(&serde_json::to_string(&Design::default())?),
                "No design changes"
            );
            let mut db = c.store.conn();
            let tx = db.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
            let current: Option<String> = tx
                .query_row("select value from kv where key=?", [key], |r| r.get(0))
                .optional()?;
            anyhow::ensure!(
                previous == current,
                "Design changed. Read the latest version before proposing."
            );
            tx.execute(
                "insert into design_proposals(project,session,version,document) values(?,?,?,?)",
                params![id, session, doc.version, text],
            )?;
            let proposal = tx.last_insert_rowid();
            tx.execute("delete from design_proposals where project=?1 and id not in (select id from design_proposals where project=?1 order by id desc limit 20)",[id])?;
            tx.commit()?;
            return Ok(json!(proposal));
        }
        doc.version += 1;
        let encoded = serde_json::to_string(&doc)?;
        anyhow::ensure!(encoded.len() <= 1_000_000, "Design exceeds 1 MB");
        c.store.save_design(
            &id,
            doc.version - 1,
            previous.as_deref(),
            &encoded,
            a.proposal,
        )?;
    }
    Ok(serde_json::to_value(doc)?)
}
