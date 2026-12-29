//! Settling is the same archive transition as the manual action, with a durable
//! wiki document and a searchable body. Never stop a live session on a failed write.
use anyhow::ensure;
use saturn_base::paths::dirname;
use saturn_base::protocol::{Session, SessionSettled, SettleResult};
use saturn_tools::settle::{self, Draft, SettleFacts};

use super::{Core, R, SESSION_LOCK, Store, exists, now};

impl Core {
    pub async fn settle(&self, sid: String, notes: String, dry_run: bool) -> R<SettleResult> {
        let _archive = self.archive_lifecycle.lock().await;
        let core = self.arc();
        let result = tokio::task::spawn_blocking(move || {
            // Chat switches and sends must see either the original live thread
            // or the complete archive. No pool lock is taken while this is held.
            let _guard = core.chat_lifecycle.blocking_lock();
            core.settle_blocking(&sid, &notes, dry_run)
        })
        .await??;
        if !dry_run {
            self.workers.revoke(&result.session.id).await;
            self.archive_tasks(&result.session.id);
        }
        Ok(result)
    }

    fn settle_blocking(&self, sid: &str, notes: &str, dry_run: bool) -> R<SettleResult> {
        let s = self.session(sid)?;
        ensure!(
            !s.archived || s.settled_at.is_none(),
            "This session is already settled. Restore it first."
        );
        let project = self.project(&s.project_id)?;
        let cfg = self.config();
        let dir = settle::settle_dir(
            &project,
            cfg.wiki.path.as_deref(),
            &self.paths.data.to_string_lossy(),
        );
        let at = now();
        let path = settle::settle_file(&dir, &s, at);
        let summarizer = cfg.settle_run.filter(|r| !r.trim().is_empty());
        if dry_run {
            return Ok(SettleResult {
                session: s,
                path,
                summarizer,
            });
        }
        let mut summary = notes.trim().to_owned();
        if summarizer.is_some() {
            if !summary.is_empty() {
                summary.push_str("\n\n");
            }
            summary.push_str(settle::PENDING);
        } else if summary.is_empty() {
            summary = "_No summary. Write notes when you settle, or set `[settle] run` in config.toml to have an agent write one._".into();
        }
        // Imported, forked and provider conversations can have a saved history
        // without any native CLI reference.
        let mut transcript = self.chat.text(&s);
        if transcript.is_empty() {
            transcript = settle::strip_ansi(&self.pty.scrollback(sid));
        }
        let facts = SettleFacts {
            session: s.clone(),
            project,
            settled_at: at,
            runs: self.store.runs(sid),
            git: settle::git_facts(&s.cwd, s.created_at),
            transcript,
            summary,
        };
        let draft = Draft::create(&path, &facts)?;
        let session = match self.save_settlement(sid, at, &path, draft.markdown()) {
            Ok(session) => session,
            Err(error) => {
                draft.discard()?;
                return Err(error);
            }
        };
        self.emit("session.changed", &session);
        self.pty.kill(sid);
        self.chat.forget(sid);
        let _ = saturn_tools::snapshots::clear(&self.paths.state, sid);

        let mut event = SessionSettled {
            id: sid.to_owned(),
            path: path.clone(),
            summarized: false,
            error: None,
        };
        if let Some(run) = summarizer.clone() {
            let me = self.arc();
            let cwd = if exists(&s.cwd) {
                s.cwd
            } else {
                dirname(&path)
            };
            let prompt = settle::summary_prompt(&facts);
            tokio::spawn(async move {
                let output = settle::run_summarizer(
                    &run,
                    &prompt,
                    &cfg.shell,
                    &cwd,
                    settle::SUMMARIZER_TIMEOUT,
                )
                .await;
                let summary = output.unwrap_or_else(|e| {
                    event.error = Some(e.to_string());
                    format!("_Summarizer failed: {e}_")
                });
                tokio::task::spawn_blocking(move || {
                    let result = draft
                        .finish(&summary)
                        .and_then(|md| me.index_settlement(&event, at, &md));
                    if me.is_closed() {
                        return;
                    }
                    if let Err(e) = result {
                        event.error = Some(e.to_string());
                    }
                    event.summarized = event.error.is_none();
                    me.emit("session.settled", &event);
                });
            });
        } else {
            self.emit("session.settled", &event);
        }
        Ok(SettleResult {
            session,
            path,
            summarizer,
        })
    }

    fn save_settlement(&self, sid: &str, at: i64, path: &str, md: &str) -> R<Session> {
        let _guard = SESSION_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        ensure!(!self.is_closed(), "Saturn is shutting down");
        let mut current = self.session(sid)?;
        ensure!(
            !current.archived || current.settled_at.is_none(),
            "This session is already settled. Restore it first."
        );
        current.archived = true;
        current.settled_at = Some(at);
        current.summary_path = Some(path.to_owned());
        let mut db = self.store.conn();
        let tx = db.transaction()?;
        Store::write_session(&tx, &current)?;
        Store::write_index(&tx, &current, &settle::search_body(md))?;
        tx.execute("delete from kv where key = ?", [format!("context:{sid}")])?;
        tx.commit()?;
        Ok(current)
    }

    fn index_settlement(&self, event: &SessionSettled, at: i64, md: &str) -> R<()> {
        let _guard = SESSION_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        if self.is_closed() {
            return Ok(());
        }
        // A previous command may finish after a reopened thread was settled
        // again. Its own wiki file can finish, but the latest search body wins.
        if let Some(current) = self.store.session(&event.id)
            && current.settled_at == Some(at)
            && current.summary_path.as_deref() == Some(&event.path)
        {
            let mut db = self.store.conn();
            let tx = db.transaction()?;
            Store::write_index(&tx, &current, &settle::search_body(md))?;
            tx.commit()?;
        }
        Ok(())
    }
}
