use super::{Core, R, RuneRun, Value, json, ok, p};
use saturn_rune::{Action, Context, Invocation, SessionSummary, Status};
use saturn_repo::repo_config::load_repo_config;

impl Core {
    pub(super) async fn handle_rune(&self, method: &str, params: Value) -> R<Value> {
        if method != "rune.run" {
            anyhow::ensure!(
                params.is_null() || params == json!({}),
                "Unexpected Rune arguments"
            );
        }
        if method=="rune.help" {
            return Ok(json!({
                "api":1, "commands":saturn_rune::commands::ACTIONS, "options":saturn_rune::options::schema(),
                "events":[{"name":"test.finished","fields":["id","session_id","name","status"],"effects":["message"]}],
                "permissions":saturn_rune::package::PERMISSIONS,
                "components":saturn_rune::ui::SURFACES,
                "example":include_str!("../../../../examples/rune/init.rn")
            }));
        }
        let Some(host) = &self.rune else {
            return match method {
                "rune.status" => ok(Status::default()),
                "rune.commands" => Ok(json!([])),
                _ => anyhow::bail!("Rune is disabled on this daemon"),
            };
        };
        match method {
            "rune.status" => ok(host.status().await?),
            "rune.check" => ok(host.check().await?),
            "rune.commands" => ok(host.status().await?.commands),
            "rune.reload" => ok(host.reload().await?),
            "rune.run" => {
                let RuneRun {
                    id,
                    session_id,
                    revision,
                    desktop,
                } = p(params)?;
                let session = self.session(&session_id)?;
                anyhow::ensure!(!session.archived, "Session is archived");
                let ctx = Invocation {
                    tests: self.store.rune_tests(&session_id)?,
                    session_id: session_id.clone(),
                };
                let details = Context {
                    session: SessionSummary {
                        id: session_id.clone(), title:session.title.clone(), branch:session.branch.clone(),
                        agent:session.agent.clone(),model:session.model.clone(),
                    },
                    suites: load_repo_config(&session.cwd).tests.into_iter().map(|t|t.name).collect(),
                    desktop,
                };
                // Validate the entire sequence before starting a test. Effects
                // are returned on the invoking socket, never broadcast to peers.
                let action=host.invoke(id,revision,ctx,details).await?;
                let actions=match action {Action::Sequence(steps)=>steps, step=>vec![step]};
                let current=self.session(&session_id)?;
                anyhow::ensure!(!current.archived && current.cwd==session.cwd && current.project_id==session.project_id,
                    "Session changed");
                let mut reply=json!({});
                let mut messages=Vec::new();
                for step in actions {
                    match step {
                        Action::Message(text)=>messages.push(text),
                        Action::RunTest(name)=>{
                            let run=self.run_tests(&session_id,&name)?;
                            reply["runId"]=json!(run.id);
                            reply["name"]=json!(run.name);
                        }
                        Action::ShowResults=>reply["open"]=json!("test.results"),
                        Action::Sequence(_)=>anyhow::bail!("Nested action sequence"),
                    }
                }
                if !messages.is_empty(){reply["message"]=json!(messages.join(" · "));}
                Ok(reply)
            }
            _ => anyhow::bail!("Unknown Rune method"),
        }
    }
}
