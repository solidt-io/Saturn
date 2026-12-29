//! Worker-side inbox, independent of the UI and package loader. The caller
//! receives the same session if the response was dropped after its creation.
use super::super::{ComposeStart, Core, R, compose_start, ok, p};
use anyhow::ensure;
use rusqlite::{OptionalExtension, params};
use saturn_base::protocol::{Access, SessionView};
use serde::Deserialize;
use serde_json::Value;

#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct Lookup {
    dispatch_id: String,
}

fn receipt(core: &Core, dispatch: &str) -> R<Option<(String, String)>> {
    Ok(core
        .store
        .conn()
        .query_row(
            "select fingerprint,session from worker_receipts where dispatch=?1",
            [dispatch],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()?)
}

fn confirmed(core: &Core, sid: &str) -> R<Value> {
    let session = core.session(sid).map_err(|_| anyhow::anyhow!(
        "Dispatch was claimed but no session can be confirmed. Inspect this machine before new work"))?;
    ok(session)
}

pub(super) fn remote(core: &Core, method: &str, params: Value) -> R<Value> {
    if method == "workers.lookup" {
        let Lookup { dispatch_id } = p(params)?;
        let (_, sid) = receipt(core, &uuid::Uuid::parse_str(&dispatch_id)?.to_string())?
            .ok_or_else(|| anyhow::anyhow!("No dispatch receipt on this worker"))?;
        let session = confirmed(core, &sid)?;
        return Ok(
            serde_json::json!({"id":session["id"], "projectId":session["projectId"],
            "agent":session["agent"], "model":session["model"]}),
        );
    }
    let raw = params["dispatchId"]
        .as_str()
        .ok_or_else(|| anyhow::anyhow!("Missing dispatch ID"))?;
    let dispatch = uuid::Uuid::parse_str(raw)?.to_string();
    let input: ComposeStart = p(params)?;
    ensure!(
        input.worktree
            && input.access == Some(Access::Ask)
            && input.view == Some(SessionView::Chat)
            && input.repo.is_none()
            && input.branch.is_none()
            && input.effort.is_none()
            && input.upload.is_none()
            && input.images.is_empty()
            && input.attachments.is_empty()
            && input.files.is_empty()
            && !input.prompt.trim().is_empty()
            && input.prompt.len() <= 65536,
        "Expected an approved worker chat in a fresh worktree"
    );
    ensure!(
        input
            .base
            .as_deref()
            .is_none_or(|b| matches!(b.len(), 40 | 64) && b.bytes().all(|c| c.is_ascii_hexdigit())),
        "Invalid Git commit"
    );
    let fingerprint = super::model::digest(&(
        &input.project_id,
        &input.agent,
        &input.model,
        &input.prompt,
        &input.base,
    ))?;
    let sid = crate::util::id();
    let changed = core.store.conn().execute(
        "insert or ignore into worker_receipts(dispatch,fingerprint,session) values(?1,?2,?3)",
        params![dispatch, fingerprint, sid],
    )?;
    if changed == 0 {
        let (original, session) =
            receipt(core, &dispatch)?.ok_or_else(|| anyhow::anyhow!("Missing worker receipt"))?;
        ensure!(
            original == fingerprint,
            "Dispatch already belongs to different arguments"
        );
        return confirmed(core, &session);
    }
    // A crash from here on is ambiguous. Never resubmit the operation.
    compose_start(core, &input, &sid, &[], false)
}
