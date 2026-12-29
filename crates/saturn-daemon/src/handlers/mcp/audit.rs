//! Only canonical host status goes into the ledger. Post-processing has a
//! separate field. Never persist tool arguments, user text or formatted data.
use super::*;
use rusqlite::{OptionalExtension, params};
use sha2::{Digest, Sha256};

pub(super) fn open(core: &Core) -> R<()> {
    let db = core.store.conn();
    db.execute_batch("
        create table if not exists mcp_audit(
            call_id text primary key, session text not null, role text not null, profile text not null,
            delivery text not null, tool text not null, provider text not null, chain text not null,
            action text, status text not null, presentation text, artifact text, updated integer not null,
            unique(session, delivery)
        );
        create index if not exists mcp_history on mcp_audit(session,updated desc);
        update mcp_audit set status='cancelled' where status in ('validating','awaitingApproval');
        update mcp_audit set status='uncertain' where status='dispatching';
        update mcp_audit set artifact=call_id where status='uncertain' and artifact is null
            and ((action='agents.delegate' and exists(
                select 1 from sessions where id=mcp_audit.call_id and parent_id=mcp_audit.session))
              or (action in ('workers.start','workers.enqueue') and exists(
                select 1 from worker_queue where job=mcp_audit.call_id and parent=mcp_audit.session)));
    ")?;
    // A previous delivery may have committed between a host action and its
    // acknowledgement. Link its receipt without ever launching it again.
    if db.table_exists(None, "workflow_runs")? {
        db.execute_batch("update mcp_audit set artifact=(
          select run_id from workflow_runs where parent=mcp_audit.session and request_id=mcp_audit.call_id)
          where action='workflows.run' and status='uncertain' and artifact is null;")?;
    }
    Ok(())
}

pub(super) fn history(core: &Core, sid: &str) -> R<Vec<Value>> {
    let db = core.store.conn();
    let mut statement=db.prepare(
        "select call_id,role,profile,tool,provider,chain,action,status,presentation,artifact,updated
        from mcp_audit where session=?1 order by updated desc, rowid desc limit 100")?;
    let rows=statement.query_map([sid],|r|{
        let chain:String=r.get(5)?;
        Ok(json!({"callId":r.get::<_,String>(0)?,"role":r.get::<_,String>(1)?,"profile":r.get::<_,String>(2)?,
        "tool":r.get::<_,String>(3)?,"provider":r.get::<_,String>(4)?,"chain":serde_json::from_str::<Value>(&chain).unwrap_or_default(),
        "action":r.get::<_,Option<String>>(6)?,"status":r.get::<_,String>(7)?,"presentation":r.get::<_,Option<String>>(8)?,
        "artifact":r.get::<_,Option<String>>(9)?,"at":r.get::<_,i64>(10)?}))
    })?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

#[derive(Clone)]
pub(super) struct Audit {
    pub id: String,
    session: String,
}

impl Audit {
    pub fn begin(
        core: &Core,
        policy: &Policy,
        binding: &Binding,
        connection: &str,
        request: &Value,
        key: Option<&Value>,
    ) -> R<Self> {
        let id = Uuid::new_v4().to_string();
        let request = if let Some(token) = key {
            let token = token
                .as_str()
                .filter(|s| !s.is_empty() && s.len() <= 128)
                .context("Invalid saturn/requestId")?;
            json!(["delivery", token])
        } else {
            json!(["socket", connection, request])
        };
        let delivery = format!("{:x}", Sha256::digest(serde_json::to_vec(&request)?));
        let db = core.store.conn();
        let count = db.execute(
            "insert or ignore into mcp_audit(call_id,session,role,profile,delivery,tool,provider,
            chain,status,updated) values(?1,?2,?3,?4,?5,?6,?7,'[]','validating',?8)",
            params![
                id,
                policy.session,
                policy.role,
                policy.profile,
                delivery,
                binding.name,
                binding.provider,
                now()
            ],
        )?;
        if count == 0 {
            let previous:Option<(String,String,Option<String>)>=db.query_row(
                "select call_id,status,artifact from mcp_audit where session=?1 and delivery=?2",
                params![policy.session,delivery],|r|Ok((r.get(0)?,r.get(1)?,r.get(2)?))).optional()?;
            if let Some((id, status, artifact)) = previous {
                let help = artifact
                    .map(|id| format!(" See artifact {id}."))
                    .unwrap_or_default();
                bail!(
                    "MCP call {id} was already received ({status}).{help} Inspect it before resubmitting."
                )
            }
            bail!("Could not allocate an MCP call");
        }
        Ok(Self {
            id,
            session: policy.session.clone(),
        })
    }

    pub fn target(
        &self,
        core: &Core,
        provider: &str,
        chain: &[String],
        action: &str,
        approval: bool,
    ) -> R<()> {
        let state = if approval {
            "awaitingApproval"
        } else {
            "validating"
        };
        ensure!(
            core.store.conn().execute(
                "update mcp_audit set provider=?2,chain=?3,action=?4,status=?5,updated=?6
            where call_id=?1 and status='validating'",
                params![
                    self.id,
                    provider,
                    serde_json::to_string(chain)?,
                    action,
                    state,
                    now()
                ]
            )? == 1,
            "MCP call already submitted"
        );
        Ok(())
    }

    pub fn claim(&self, core: &Core) -> R<()> {
        ensure!(
            core.store.conn().execute(
                "update mcp_audit set status='dispatching', updated=?2
            where call_id=?1 and status in ('validating','awaitingApproval')",
                params![self.id, now()]
            )? == 1,
            "MCP call was already submitted or cancelled"
        );
        Ok(())
    }

    pub fn finished(&self, core: &Core, status: &str, artifact: Option<&str>) -> R<()> {
        let db = core.store.conn();
        let claimed = if artifact.is_none() && matches!(status, "failed" | "uncertain") {
            db.query_row(
                "select exists(select 1 from worker_queue where job=?1 and parent=?2)
                or exists(select 1 from sessions where id=?1 and parent_id=?2)",
                params![self.id, self.session],
                |r| r.get::<_, bool>(0),
            )?
        } else {
            false
        };
        let (status, artifact) = if claimed {
            ("uncertain", Some(self.id.as_str()))
        } else {
            (status, artifact)
        };
        let changed = db.execute(
            "update mcp_audit set status=?2,artifact=?3,updated=?4 where call_id=?1
            and status='dispatching'",
            params![self.id, status, artifact, now()],
        )?;
        drop(db);
        if changed > 0 {
            core.emit_mcp(Some(&self.session));
        }
        Ok(())
    }

    pub fn presentation(&self, core: &Core, state: &str) -> R<()> {
        core.store.conn().execute(
            "update mcp_audit set presentation=?2, updated=?3,
            status=case when status in ('validating','awaitingApproval') then ?2 else status end
            where call_id=?1",
            params![self.id, state, now()],
        )?;
        core.emit_mcp(Some(&self.session));
        Ok(())
    }
}
