use std::path::Path;
use std::sync::{LazyLock, Mutex};

use regex::Regex;
use rusqlite::{Connection, OptionalExtension, Row, params};
use saturn_base::protocol::{
    Access, ChatDriver, Effort, MARK_CLOSE, MARK_OPEN, Project, Sample, Session, SessionHit,
    SessionKind, SessionStatus, SessionView, Spend, TestRun, TestStatus, TokenUse,
};

/// How long machine samples are kept.
pub const SAMPLE_DAYS: i64 = 30;

const SCHEMA: &str = "
create table if not exists chat_handoffs (session_id text primary key, history text not null);
create table if not exists projects (
  id text primary key,
  name text not null,
  repos text not null,
  wiki text,
  created_at integer not null,
  hidden text not null default '[]'
);
create table if not exists sessions (
  id text primary key,
  project_id text not null,
  repo text not null,
  branch text,
  cwd text not null,
  kind text not null,
  agent text,
  model text,
  command text not null,
  title text not null,
  title_locked integer not null default 0,
  status text not null,
  exit_code integer,
  archived integer not null default 0,
  created_at integer not null,
  last_activity integer not null
);
create table if not exists test_runs (
  id text primary key,
  session_id text not null,
  name text not null,
  command text not null,
  cwd text not null,
  status text not null,
  started_at integer not null,
  ended_at integer,
  passed integer not null default 0,
  failed integer not null default 0,
  skipped integer not null default 0,
  failures text not null default '[]',
  output text not null default ''
);
create index if not exists test_runs_session on test_runs(session_id, started_at);
create table if not exists worker_queue (
  job text primary key,
  parent text not null,
  created integer not null,
  revision text not null,
  prompt text not null,
  machine text,
  state text not null,
  session text,
  scope text not null,
  base_commit text
);
create index if not exists worker_parent on worker_queue(parent,created);
create table if not exists design_proposals (
  id integer primary key autoincrement,
  project text not null,
  session text not null,
  version integer not null,
  document text not null
);
create index if not exists proposals_by_project on design_proposals(project,id);
create table if not exists design_history (
  project text not null,
  revision integer not null,
  document text not null,
  primary key(project, revision)
);
create table if not exists kv (key text primary key, value text not null);
create table if not exists spend (
  at integer not null,
  session_id text not null,
  agent text not null,
  model text not null,
  input integer not null,
  output integer not null,
  cache_read integer not null,
  cache_write integer not null,
  cost real
);
create index if not exists spend_at on spend(at);
create table if not exists samples (
  at integer primary key,
  cpu real not null,
  mem_used integer not null,
  mem_total integer not null,
  gpu real,
  gpu_mem integer,
  gpu_mem_total integer,
  power real,
  gpu_power real
);
create virtual table if not exists session_fts using fts5(id unindexed, title, prompt, body, tokenize = 'unicode61 remove_diacritics 2');
";

const COLUMNS: &[(&str, &str)] = &[
    ("prompt", "text"),
    ("settled_at", "integer"),
    ("summary_path", "text"),
    ("view", "text not null default 'terminal'"),
    ("driver", "text"),
    ("ref", "text"),
    ("access", "text not null default 'ask'"),
    ("parent_id", "text"),
    ("model_label", "text"),
    ("refs", "text not null default '{}'"),
    ("effort", "text"),
];

static WORD: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"[\p{L}\p{N}_]+").unwrap());

pub fn fts_query(text: &str) -> Option<String> {
    let words: Vec<String> = WORD
        .find_iter(text)
        .map(|m| format!("\"{}\"*", m.as_str()))
        .collect();
    (!words.is_empty()).then(|| words.join(" "))
}

fn to_project(r: &Row) -> rusqlite::Result<Project> {
    let repos: String = r.get("repos")?;
    Ok(Project {
        id: r.get("id")?,
        name: r.get("name")?,
        repos: serde_json::from_str(&repos).unwrap_or_default(),
        wiki: r.get("wiki")?,
        created_at: r.get("created_at")?,
        hidden: serde_json::from_str(&r.get::<_, String>("hidden")?).unwrap_or_default(),
    })
}

fn to_session(r: &Row) -> rusqlite::Result<Session> {
    let command: String = r.get("command")?;
    let view: Option<String> = r.get("view")?;
    let driver: Option<String> = r.get("driver")?;
    let access: Option<String> = r.get("access")?;
    let refs: String = r.get("refs")?;
    Ok(Session {
        id: r.get("id")?,
        project_id: r.get("project_id")?,
        repo: r.get("repo")?,
        branch: r.get("branch")?,
        cwd: r.get("cwd")?,
        kind: SessionKind::parse(&r.get::<_, String>("kind")?),
        agent: r.get("agent")?,
        model: r.get("model")?,
        effort: r
            .get::<_, Option<String>>("effort")?
            .as_deref()
            .and_then(Effort::parse),
        model_label: r.get("model_label")?,
        command: serde_json::from_str(&command).unwrap_or_default(),
        title: r.get("title")?,
        title_locked: r.get::<_, i64>("title_locked")? == 1,
        status: SessionStatus::parse(&r.get::<_, String>("status")?),
        exit_code: r.get("exit_code")?,
        archived: r.get::<_, i64>("archived")? == 1,
        created_at: r.get("created_at")?,
        last_activity: r.get("last_activity")?,
        prompt: r.get("prompt")?,
        settled_at: r.get("settled_at")?,
        summary_path: r.get("summary_path")?,
        view: if view.as_deref() == Some("chat") {
            SessionView::Chat
        } else {
            SessionView::Terminal
        },
        driver: driver.as_deref().and_then(ChatDriver::parse),
        ref_: r.get("ref")?,
        refs: serde_json::from_str(&refs).unwrap_or_default(),
        access: Access::parse(access.as_deref().unwrap_or("ask")),
        parent_id: r.get("parent_id")?,
    })
}

fn to_run(r: &Row) -> rusqlite::Result<TestRun> {
    let failures: String = r.get("failures")?;
    Ok(TestRun {
        id: r.get("id")?,
        session_id: r.get("session_id")?,
        name: r.get("name")?,
        command: r.get("command")?,
        cwd: r.get("cwd")?,
        status: TestStatus::parse(&r.get::<_, String>("status")?),
        started_at: r.get("started_at")?,
        ended_at: r.get("ended_at")?,
        passed: r.get("passed")?,
        failed: r.get("failed")?,
        skipped: r.get("skipped")?,
        failures: serde_json::from_str(&failures).unwrap_or_default(),
        output: r.get("output")?,
    })
}

pub struct Store {
    db: Mutex<Connection>,
}

impl Store {
    pub fn open(file: &Path) -> anyhow::Result<Self> {
        let db = Connection::open(file)?;
        db.execute_batch("pragma journal_mode = wal; pragma busy_timeout = 2000;")?;
        db.execute_batch(SCHEMA)?;
        let have: Vec<String> = db
            .prepare("pragma table_info(sessions)")?
            .query_map([], |r| r.get::<_, String>("name"))?
            .collect::<Result<_, _>>()?;
        for (col, ty) in COLUMNS {
            if !have.iter().any(|h| h == col) {
                db.execute_batch(&format!("alter table sessions add column {col} {ty}"))?;
            }
        }
        if db
            .prepare("select base_commit from worker_queue limit 0")
            .is_err()
        {
            db.execute_batch("alter table worker_queue add column base_commit text")?;
        }
        let project_cols: Vec<String> = db
            .prepare("pragma table_info(projects)")?
            .query_map([], |r| r.get::<_, String>("name"))?
            .collect::<Result<_, _>>()?;
        if !project_cols.iter().any(|c| c == "hidden") {
            db.execute_batch("alter table projects add column hidden text not null default '[]'")?;
        }
        db.execute_batch(
            "insert into session_fts (id, title, prompt, body) select id, title, coalesce(prompt, ''), '' from sessions where id not in (select id from session_fts)",
        )?;
        Ok(Self { db: Mutex::new(db) })
    }

    pub(crate) fn conn(&self) -> std::sync::MutexGuard<'_, Connection> {
        self.db.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub fn projects(&self) -> Vec<Project> {
        let db = self.conn();
        let mut st = db
            .prepare_cached("select * from projects order by created_at")
            .expect("projects query");
        st.query_map([], to_project)
            .map(|r| r.filter_map(Result::ok).collect())
            .unwrap_or_default()
    }

    pub fn project(&self, id: &str) -> Option<Project> {
        self.conn()
            .query_row("select * from projects where id = ?", [id], to_project)
            .optional()
            .ok()
            .flatten()
    }

    pub fn save_project(&self, p: &Project) {
        if let Err(e) = Self::write_project(&self.conn(), p) {
            eprintln!("saturnd: saving project {}: {e}", p.id);
        }
    }

    pub(crate) fn write_project(db: &Connection, p: &Project) -> rusqlite::Result<()> {
        let repos = serde_json::to_string(&p.repos).unwrap_or_else(|_| "[]".into());
        let hidden = serde_json::to_string(&p.hidden).unwrap_or_else(|_| "[]".into());
        db.execute(
            "insert into projects (id, name, repos, wiki, created_at, hidden) values (?, ?, ?, ?, ?, ?)
             on conflict(id) do update set name = excluded.name, repos = excluded.repos, wiki = excluded.wiki, hidden = excluded.hidden",
            params![p.id, p.name, repos, p.wiki, p.created_at, hidden],
        )?;
        Ok(())
    }

    pub fn remove_project(&self, id: &str) {
        let _ = self
            .conn()
            .execute("delete from projects where id = ?", [id]);
    }

    fn session_list(&self, sql: &str, args: &[&dyn rusqlite::ToSql]) -> Vec<Session> {
        let db = self.conn();
        let Ok(mut st) = db.prepare_cached(sql) else {
            return vec![];
        };
        st.query_map(args, to_session)
            .map(|r| r.filter_map(Result::ok).collect())
            .unwrap_or_default()
    }

    pub fn sessions(&self, archived: bool) -> Vec<Session> {
        self.session_list(
            "select * from sessions where archived = ? order by created_at",
            &[&(archived as i64)],
        )
    }

    pub fn all_sessions(&self) -> Vec<Session> {
        self.session_list("select * from sessions order by created_at", &[])
    }

    pub fn session(&self, id: &str) -> Option<Session> {
        self.conn()
            .query_row("select * from sessions where id = ?", [id], to_session)
            .optional()
            .ok()
            .flatten()
    }

    pub fn handoff(&self, sid: &str) -> Option<saturn_chat::log::Handoff> {
        let json: String = self
            .conn()
            .query_row(
                "select history from chat_handoffs where session_id = ?",
                [sid],
                |r| r.get(0),
            )
            .ok()?;
        serde_json::from_str(&json).ok()
    }

    pub fn save_handoff(
        &self,
        sid: &str,
        history: &saturn_chat::log::Handoff,
    ) -> anyhow::Result<()> {
        self.conn().execute(
            "insert or replace into chat_handoffs values (?, ?)",
            params![sid, serde_json::to_string(history)?],
        )?;
        Ok(())
    }

    pub fn save_session(&self, x: &Session) {
        if let Err(e) = Self::write_session(&self.conn(), x) {
            eprintln!("saturnd: saving session {}: {e}", x.id);
        }
    }

    pub(crate) fn write_session(db: &Connection, x: &Session) -> rusqlite::Result<()> {
        let command = serde_json::to_string(&x.command).unwrap_or_else(|_| "[]".into());
        db.execute(
            "insert into sessions (id, project_id, repo, branch, cwd, kind, agent, model, command, title, title_locked,
               status, exit_code, archived, created_at, last_activity, prompt, settled_at, summary_path, view, driver, ref, access, parent_id, model_label, refs, effort)
             values (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)
             on conflict(id) do update set title = excluded.title, title_locked = excluded.title_locked,
               status = excluded.status, exit_code = excluded.exit_code, archived = excluded.archived,
               last_activity = excluded.last_activity, command = excluded.command,
               settled_at = excluded.settled_at, summary_path = excluded.summary_path,
               view = excluded.view, driver = excluded.driver, ref = excluded.ref, access = excluded.access,
               kind = excluded.kind, agent = excluded.agent, model_label = excluded.model_label, model = excluded.model,
               refs = excluded.refs, effort = excluded.effort",
            params![
                x.id,
                x.project_id,
                x.repo,
                x.branch,
                x.cwd,
                x.kind.as_str(),
                x.agent,
                x.model,
                command,
                x.title,
                x.title_locked as i64,
                x.status.as_str(),
                x.exit_code,
                x.archived as i64,
                x.created_at,
                x.last_activity,
                x.prompt,
                x.settled_at,
                x.summary_path,
                x.view.as_str(),
                x.driver.map(|d| d.as_str()),
                x.ref_,
                x.access.as_str(),
                x.parent_id,
                x.model_label,
                serde_json::to_string(&x.refs).unwrap_or_else(|_| "{}".into()),
                x.effort.map(Effort::as_str),
            ],
        )?;
        Ok(())
    }

    pub fn index(&self, x: &Session, body: Option<&str>) {
        let db = self.conn();
        let previous: Option<String> = if body.is_none() {
            db.query_row("select body from session_fts where id = ?", [&x.id], |r| r.get(0))
                .optional()
                .ok()
                .flatten()
        } else {
            None
        };
        if let Err(e) = Self::write_index(&db, x, body.or(previous.as_deref()).unwrap_or_default()) {
            eprintln!("saturnd: indexing session {}: {e}", x.id);
        }
    }

    pub(crate) fn write_index(db: &Connection, x: &Session, body: &str) -> rusqlite::Result<()> {
        db.execute("delete from session_fts where id = ?", [&x.id])?;
        db.execute(
            "insert into session_fts (id, title, prompt, body) values (?, ?, ?, ?)",
            params![x.id, x.title, x.prompt.as_deref().unwrap_or_default(), body],
        )?;
        Ok(())
    }

    pub fn search(
        &self,
        query: &str,
        project_id: Option<&str>,
        limit: i64,
        settled_only: bool,
    ) -> Vec<SessionHit> {
        let db = self.conn();
        let filter = if project_id.is_some() {
            "and s.project_id = ?"
        } else {
            ""
        };
        let settled = if settled_only {
            "and s.settled_at is not null"
        } else {
            ""
        };
        let Some(q) = fts_query(query) else {
            let sql = format!(
                "select s.* from sessions s where 1 = 1 {filter} {settled} order by s.last_activity desc limit ?"
            );
            let Ok(mut st) = db.prepare(&sql) else {
                return vec![];
            };
            let rows = match project_id {
                Some(p) => st
                    .query_map(params![p, limit], to_session)
                    .map(|r| r.filter_map(Result::ok).collect::<Vec<_>>()),
                None => st
                    .query_map(params![limit], to_session)
                    .map(|r| r.filter_map(Result::ok).collect::<Vec<_>>()),
            };
            return rows
                .unwrap_or_default()
                .into_iter()
                .map(|session| SessionHit {
                    session,
                    snippet: None,
                })
                .collect();
        };
        let sql = format!(
            "select s.*, snippet(session_fts, -1, '{MARK_OPEN}', '{MARK_CLOSE}', '…', 12) as snip
             from session_fts f join sessions s on s.id = f.id
             where session_fts match ? {filter} {settled}
             order by bm25(session_fts, 0, 10, 4, 1), s.last_activity desc limit ?"
        );
        let Ok(mut st) = db.prepare(&sql) else {
            return vec![];
        };
        let hit = |r: &Row| {
            Ok(SessionHit {
                session: to_session(r)?,
                snippet: r.get("snip")?,
            })
        };
        let rows = match project_id {
            Some(p) => st
                .query_map(params![q, p, limit], hit)
                .map(|r| r.filter_map(Result::ok).collect::<Vec<_>>()),
            None => st
                .query_map(params![q, limit], hit)
                .map(|r| r.filter_map(Result::ok).collect::<Vec<_>>()),
        };
        rows.unwrap_or_default()
    }

    // Script callbacks never receive commands, output, or working directories.
    pub(crate) fn rune_tests(&self, session_id: &str) -> rusqlite::Result<Vec<saturn_rune::Test>> {
        let db = self.conn();
        let mut st = db.prepare_cached(
            "select id, name, status from test_runs where session_id = ?
             order by started_at desc, rowid desc limit 50",
        )?;
        st.query_map([session_id], |row| {
            Ok(saturn_rune::Test {
                id: row.get(0)?,
                session_id: session_id.into(),
                name: row.get(1)?,
                status: row.get(2)?,
            })
        })?
        .collect()
    }

    pub fn runs(&self, session_id: &str) -> Vec<TestRun> {
        let db = self.conn();
        let Ok(mut st) = db.prepare_cached(
            "select * from test_runs where session_id = ? order by started_at desc limit 50",
        ) else {
            return vec![];
        };
        st.query_map([session_id], to_run)
            .map(|r| r.filter_map(Result::ok).collect())
            .unwrap_or_default()
    }

    pub fn save_run(&self, r: &TestRun) {
        let failures = serde_json::to_string(&r.failures).unwrap_or_else(|_| "[]".into());
        let _ = self.conn().execute(
            "insert into test_runs (id, session_id, name, command, cwd, status, started_at, ended_at, passed, failed, skipped, failures, output)
             values (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)
             on conflict(id) do update set status = excluded.status, ended_at = excluded.ended_at, passed = excluded.passed,
               failed = excluded.failed, skipped = excluded.skipped, failures = excluded.failures, output = excluded.output",
            params![r.id, r.session_id, r.name, r.command, r.cwd, r.status.as_str(), r.started_at, r.ended_at, r.passed, r.failed, r.skipped, failures, r.output],
        );
    }

    pub fn get(&self, key: &str) -> Option<String> {
        self.conn()
            .query_row("select value from kv where key = ?", [key], |r| r.get(0))
            .optional()
            .ok()
            .flatten()
    }

    pub fn entries(&self, prefix: &str) -> Vec<(String, String)> {
        let db = self.conn();
        let Ok(mut st) = db.prepare_cached("select key, value from kv where substr(key, 1, ?) = ?")
        else {
            return vec![];
        };
        st.query_map(params![prefix.chars().count() as i64, prefix], |r| {
            Ok((r.get(0)?, r.get(1)?))
        })
        .map(|r| r.filter_map(Result::ok).collect())
        .unwrap_or_default()
    }

    pub fn del(&self, key: &str) {
        let _ = self.conn().execute("delete from kv where key = ?", [key]);
    }

    pub fn design_history(&self, project: &str) -> anyhow::Result<Vec<u64>> {
        let db = self.conn();
        let mut stmt = db.prepare(
            "select revision from design_history where project=? order by revision desc",
        )?;
        Ok(stmt
            .query_map([project], |r| r.get(0))?
            .collect::<Result<_, _>>()?)
    }

    pub fn design_revision(&self, project: &str, revision: u64) -> anyhow::Result<String> {
        self.conn()
            .query_row(
                "select document from design_history where project=? and revision=?",
                params![project, revision],
                |r| r.get(0),
            )
            .optional()?
            .ok_or_else(|| anyhow::anyhow!("Design revision unavailable"))
    }

    pub fn save_design(
        &self,
        project: &str,
        revision: u64,
        before: Option<&str>,
        value: &str,
        proposal: Option<u64>,
    ) -> anyhow::Result<()> {
        let key = format!("design:{project}");
        let mut conn = self.conn();
        let db = conn.transaction()?;
        let changed = match before {
            Some(old) => db.execute(
                "update kv set value=?3 where key=?1 and value=?2",
                params![key, old, value],
            )?,
            None => db.execute(
                "insert or ignore into kv(key,value) values(?1,?2)",
                params![key, value],
            )?,
        };
        anyhow::ensure!(
            changed == 1,
            "Design changed. Read the latest version before saving."
        );
        if let Some(proposal) = proposal {
            db.execute(
                "delete from design_proposals where project=? and id=?",
                params![project, proposal],
            )?;
        }
        if let Some(old) = before {
            db.execute(
                "insert into design_history(project,revision,document) values(?,?,?)",
                params![project, revision, old],
            )?;
            db.execute(
                "delete from design_history where project=? and revision<=?",
                params![project, revision.saturating_sub(50)],
            )?;
        }
        db.commit()?;
        Ok(())
    }

    pub fn set(&self, key: &str, value: &str) {
        let _ = self.conn().execute("insert into kv (key, value) values (?, ?) on conflict(key) do update set value = excluded.value", [key, value]);
    }

    pub fn add_spend(&self, at: i64, session_id: &str, agent: &str, model: &str, u: &TokenUse) {
        let _ = self.conn().execute(
            "insert into spend (at, session_id, agent, model, input, output, cache_read, cache_write, cost) values (?, ?, ?, ?, ?, ?, ?, ?, ?)",
            params![at, session_id, agent, model, u.input as i64, u.output as i64, u.cache_read as i64, u.cache_write as i64, u.cost],
        );
    }

    /// Token use since `since`, summed per agent, model and hour. Cost stays None when no turn in the hour was priced.
    pub fn spend(&self, since: i64, by_session: bool) -> Vec<Spend> {
        let db = self.conn();
        let Ok(mut st) = db.prepare_cached(
            "select agent, model, (at / 3600000) * 3600000 as hour, count(*), sum(input), sum(output), sum(cache_read), sum(cache_write), sum(cost), count(*) - count(cost), case when ?2 then session_id end as sid
             from spend where at >= ?1 group by agent, model, hour, sid order by hour",
        ) else {
            return vec![];
        };
        st.query_map(params![since, by_session], |r| {
            Ok(Spend {
                session_id: r.get(10)?,
                unpriced: r.get(9)?,
                agent: r.get(0)?,
                model: r.get(1)?,
                hour: r.get(2)?,
                turns: r.get(3)?,
                input: r.get::<_, i64>(4)? as u64,
                output: r.get::<_, i64>(5)? as u64,
                cache_read: r.get::<_, i64>(6)? as u64,
                cache_write: r.get::<_, i64>(7)? as u64,
                cost: r.get(8)?,
            })
        })
        .map(|r| r.filter_map(Result::ok).collect())
        .unwrap_or_default()
    }

    pub fn add_sample(&self, s: &Sample) {
        let db = self.conn();
        let _ = db.execute(
            "insert or replace into samples (at, cpu, mem_used, mem_total, gpu, gpu_mem, gpu_mem_total, power, gpu_power) values (?, ?, ?, ?, ?, ?, ?, ?, ?)",
            params![s.at, s.cpu, s.mem_used as i64, s.mem_total as i64, s.gpu, s.gpu_mem.map(|n| n as i64), s.gpu_mem_total.map(|n| n as i64), s.power, s.gpu_power],
        );
        let _ = db.execute(
            "delete from samples where at < ?",
            [s.at - SAMPLE_DAYS * 86_400_000],
        );
    }

    /// Samples since `since`, averaged over buckets of `bucket` ms.
    pub fn samples(&self, since: i64, bucket: i64) -> Vec<Sample> {
        let db = self.conn();
        let Ok(mut st) = db.prepare_cached(
            "select (at / ?1) * ?1 as t, avg(cpu), avg(mem_used), max(mem_total), avg(gpu), avg(gpu_mem), max(gpu_mem_total), avg(power), avg(gpu_power)
             from samples where at >= ?2 group by t order by t",
        ) else {
            return vec![];
        };
        let n = |v: Option<f64>| v.map(|x| x as u64);
        st.query_map(params![bucket.max(1), since], |r| {
            Ok(Sample {
                at: r.get(0)?,
                cpu: r.get(1)?,
                mem_used: r.get::<_, f64>(2)? as u64,
                mem_total: r.get::<_, i64>(3)? as u64,
                gpu: r.get(4)?,
                gpu_mem: n(r.get(5)?),
                gpu_mem_total: r.get::<_, Option<i64>>(6)?.map(|x| x as u64),
                power: r.get(7)?,
                gpu_power: r.get(8)?,
            })
        })
        .map(|r| r.filter_map(Result::ok).collect())
        .unwrap_or_default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn design_history_is_atomic_bounded_and_project_local() {
        let dir = tempfile::tempdir().unwrap();
        let db = Store::open(&dir.path().join("s.db")).unwrap();
        db.save_design("a", 0, None, "1", None).unwrap();
        db.save_design("b", 0, None, "other", None).unwrap();
        for n in 1..=51 {
            db.save_design("a", n, Some(&n.to_string()), &(n + 1).to_string(), None)
                .unwrap();
        }
        assert!(db.save_design("a", 51, Some("51"), "stale", None).is_err());
        assert_eq!(
            db.design_history("a").unwrap(),
            (2..=51).rev().collect::<Vec<_>>()
        );
        assert!(db.design_revision("a", 1).is_err());
        assert_eq!(db.design_revision("a", 2).unwrap(), "2");
        assert!(db.design_revision("b", 2).is_err());
        assert!(db.design_history("b").unwrap().is_empty());
        // A failed archive insert must roll back the change to the live design.
        assert!(
            db.save_design("a", 51, Some("52"), "conflict", None)
                .is_err()
        );
        assert_eq!(db.get("design:a").as_deref(), Some("52"));
    }

    fn session(id: &str, title: &str, prompt: Option<&str>, project: &str, last: i64) -> Session {
        Session {
            id: id.into(),
            project_id: project.into(),
            repo: "app".into(),
            branch: Some("feat/rate-limit".into()),
            cwd: "/x/app".into(),
            kind: SessionKind::Agent,
            agent: Some("claude".into()),
            model: Some("opus".into()),
            model_label: None,
            effort: None,
            command: vec!["sh".into()],
            title: title.into(),
            title_locked: false,
            status: SessionStatus::Idle,
            exit_code: None,
            archived: false,
            created_at: 0,
            last_activity: last,
            prompt: prompt.map(str::to_string),
            settled_at: None,
            summary_path: None,
            view: SessionView::Terminal,
            driver: Some(ChatDriver::Claude),
            ref_: None,
            refs: Default::default(),
            access: Access::Ask,
            parent_id: None,
        }
    }

    #[test]
    fn builds_safe_prefix_queries() {
        assert_eq!(
            fts_query(r#"rate "limit" OR x*"#).as_deref(),
            Some(r#""rate"* "limit"* "OR"* "x"*"#)
        );
        assert_eq!(fts_query("  -- "), None);
        assert_eq!(fts_query("løgin").as_deref(), Some(r#""løgin"*"#));
    }

    #[test]
    fn finds_sessions_by_title_prompt_and_settled_summary() {
        let dir = tempfile::tempdir().unwrap();
        let db = Store::open(&dir.path().join("s.db")).unwrap();
        let a = session(
            "s1",
            "Add rate limiting to the API",
            Some("Add a token bucket rate limiter to /api"),
            "p1",
            10,
        );
        let b = session("s2", "Fix flaky login test", None, "p2", 5);
        for s in [&a, &b] {
            db.save_session(s);
            db.index(s, None);
        }
        let ids = |q: &str, p: Option<&str>| {
            db.search(q, p, 10, false)
                .into_iter()
                .map(|h| h.session.id)
                .collect::<Vec<_>>()
        };
        assert_eq!(ids("rate lim", None), ["s1"]);
        let snip = db.search("token bucket", None, 10, false)[0]
            .snippet
            .clone()
            .unwrap();
        assert!(
            snip.contains(&format!("{MARK_OPEN}token{MARK_CLOSE}")),
            "{snip}"
        );
        db.index(
            &b,
            Some("## Summary\nThe redis connection pool was exhausted"),
        );
        assert_eq!(ids("redis", None), ["s2"]);
        assert!(ids("redis", Some("p1")).is_empty());
        db.index(
            &Session {
                title: "Renamed".into(),
                ..b.clone()
            },
            None,
        );
        assert_eq!(ids("renamed", None), ["s2"]);
        assert_eq!(ids("redis", None), ["s2"]);
        assert_eq!(ids("", None), ["s1", "s2"]);
        db.save_session(&Session {
            settled_at: Some(11),
            ..b
        });
        assert_eq!(db.search("", None, 1, true)[0].session.id, "s2");
        assert_eq!(db.search("redis", Some("p2"), 1, true)[0].session.id, "s2");
        assert!(db.search("rate", None, 1, true).is_empty());
    }

    #[test]
    fn spend_and_samples_are_summed_per_bucket() {
        let dir = tempfile::tempdir().unwrap();
        let db = Store::open(&dir.path().join("s.db")).unwrap();
        let hour = 3_600_000;
        let u = |input, cost| TokenUse {
            input,
            output: 10,
            cost,
            ..Default::default()
        };
        db.add_spend(5 * hour + 1, "s1", "claude", "opus", &u(100, Some(0.5)));
        db.add_spend(5 * hour + 2, "s1", "claude", "opus", &u(50, Some(0.25)));
        db.add_spend(5 * hour + 3, "s2", "codex", "gpt", &u(7, None));
        db.add_spend(6 * hour, "s1", "claude", "opus", &u(1, Some(0.01)));
        let s = db.spend(5 * hour, false);
        assert_eq!(s.len(), 3);
        let c = s
            .iter()
            .find(|x| x.agent == "claude" && x.hour == 5 * hour)
            .unwrap();
        assert_eq!(
            (c.turns, c.input, c.output, c.cost),
            (2, 150, 20, Some(0.75))
        );
        let x = s.iter().find(|x| x.agent == "codex").unwrap();
        assert_eq!(x.cost, None);
        assert!(x.session_id.is_none());
        assert_eq!(
            db.spend(6 * hour, true)[0].session_id.as_deref(),
            Some("s1")
        );
        assert_eq!(db.spend(6 * hour, false).len(), 1);

        let at = 100 * 86_400_000;
        let sample = |at, cpu, gpu| Sample {
            at,
            cpu,
            mem_used: 10,
            mem_total: 20,
            gpu,
            gpu_mem: None,
            gpu_mem_total: None,
            power: Some(100.0),
            gpu_power: None,
        };
        db.add_sample(&sample(at, 10.0, Some(50.0)));
        db.add_sample(&sample(at + 60_000, 30.0, None));
        db.add_sample(&sample(at + 600_000, 5.0, None));
        let h = db.samples(at, 300_000);
        assert_eq!(h.len(), 2);
        assert_eq!(
            (h[0].cpu, h[0].gpu, h[0].power),
            (20.0, Some(50.0), Some(100.0))
        );
        db.add_sample(&sample(at + SAMPLE_DAYS * 86_400_000 + 1, 1.0, None));
        assert_eq!(db.samples(0, 60_000).len(), 3);
    }
}
