//! Plan one effect in a pinned generation. The agent and every interceptor
//! can only *propose* an effect. Host code owns its single dispatch point.
use super::*;
use audit::Audit;
use native::{Effect, Output};

const APPROVAL_TIME: Duration = Duration::from_secs(120);
const TIME_LIMIT: Duration = Duration::from_secs(3300);

pub(super) struct Approval {
    pub session: String,
    pub expires: i64,
    pub details: Value,
    pub answer: oneshot::Sender<bool>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub(super) struct Decide {
    session_id: String,
    id: String,
    allow: bool,
}

impl Core {
    pub(super) fn decide_mcp(&self, decision: Decide) -> R<String> {
        let mut approvals = self.mcp.approvals.lock().unwrap();
        let reply = approvals
            .get(&decision.id)
            .context("Unknown or expired MCP approval")?;
        ensure!(
            reply.session == decision.session_id && reply.expires > now(),
            "Invalid or expired MCP approval"
        );
        let reply = approvals.remove(&decision.id).unwrap();
        drop(approvals);
        reply
            .answer
            .send(decision.allow)
            .map_err(|_| anyhow::anyhow!("MCP request was cancelled"))?;
        self.emit_mcp(Some(&reply.session));
        Ok(reply.session)
    }
}

struct Pending<'a> {
    core: &'a Core,
    id: String,
    session: &'a str,
}

impl Drop for Pending<'_> {
    fn drop(&mut self) {
        self.core.mcp.approvals.lock().unwrap().remove(&self.id);
        self.core.emit_mcp(Some(self.session));
    }
}

struct Invocation<'a> {
    core: &'a Core,
    connection: &'a Connection,
    catalog: &'a Catalog,
    audit: &'a Audit,
    original: &'a Binding,
    cancel: watch::Receiver<bool>,
}

struct Plan<'a> {
    authority: profiles::Authority,
    reply_arguments: Value,
    provider: &'a str,
    chain: Vec<String>,
    approval: bool,
    effect: Option<Effect>,
    reply: Option<Value>,
    after: Vec<(&'a str, Value)>,
}

impl Connection {
    pub async fn execute(
        &self,
        core: &Core,
        catalog: &Catalog,
        tool: &Binding,
        request: &Value,
        params: &Value,
        mut cancelled: watch::Receiver<bool>,
    ) -> R<String> {
        let args = params
            .get("arguments")
            .cloned()
            .unwrap_or_else(|| json!({}));
        let delivery = params["_meta"].get("saturn/requestId");
        let audit = Audit::begin(core, &catalog.policy, tool, &self.id, request, delivery)?;
        let invocation = Invocation {
            core,
            connection: self,
            catalog,
            audit: &audit,
            original: tool,
            cancel: cancelled.clone(),
        };
        let (result, state) = tokio::select! {
            biased;
            _=cancelled.changed()=>(Err(anyhow::anyhow!("MCP call cancelled")),"cancelled"),
            _=tokio::time::sleep(TIME_LIMIT)=>(Err(anyhow::anyhow!("MCP call timed out")),"timedOut"),
            result=invocation.run(args)=>{
                let status=if result.is_ok(){"returned"}else{"rejected"};
                (result,status)
            }
        };
        audit.presentation(core, state)?;
        result
    }
}

impl<'a> Invocation<'a> {
    fn context(&self, binding: &Binding, arguments: &Value) -> Value {
        let policy = &self.catalog.policy;
        json!({"sessionId":policy.session,"projectId":policy.project,"role":policy.role,"profile":policy.profile,
            "callId":self.audit.id,"tool":binding.name,"provider":binding.provider,"arguments":arguments,
            "agents":self.catalog.agents})
    }

    fn plan(&self, mut args: Value) -> R<Plan<'a>> {
        let registry = &self.catalog.registry;
        let mut binding = self.original;
        let mut after = vec![];
        let mut writers = vec![];
        let mut chain = vec![];
        let mut approval = false;
        let mut authority = self.catalog.authority();
        for _ in 0..5 {
            self.connection.check(binding)?;
            authority
                .bindings
                .push((binding.name.clone(), binding.revision.clone()));
            binding.validate(&args)?;
            let provider = binding.provider.as_str();
            approval |= binding.replaced;
            chain.push(provider.to_string());
            let mut redirected = None;
            for hook in &binding.hooks {
                if registry.hook_is_after(hook)? {
                    continue;
                }
                chain.push(hook.clone());
                let decision = registry
                    .intercept(hook, self.context(binding, &args))
                    .with_context(|| format!("MCP hook {hook} failed"))?;
                match decision {
                    Decision::Reject(reason) => {
                        bail!("MCP hook {hook} rejected this call. {reason}")
                    }
                    Decision::Next(ref next) | Decision::Approve(ref next) => {
                        approval |= matches!(decision, Decision::Approve(_));
                        if &args != next {
                            writers.push(hook.as_str());
                            binding.validate(next)?;
                            args = next.clone();
                            approval = true;
                        }
                    }
                    Decision::Route(name, next) => {
                        writers.push(hook.as_str());
                        redirected = Some(Decision::Route(name, next));
                        break;
                    }
                    _ => bail!("Invalid MCP before hook"),
                }
            }
            for hook in &binding.hooks {
                if registry.hook_is_after(hook)? {
                    after.push((hook.as_str(), self.context(binding, &args)));
                }
            }
            let decision = match redirected {
                Some(route) => route,
                None => registry
                    .call(provider, self.context(binding, &args))
                    .with_context(|| format!("MCP handler {provider} failed"))?,
            };
            match decision {
                Decision::Route(name, next) => {
                    ensure!(
                        binding.routes.contains(&name),
                        "Unauthorized MCP route to {name}"
                    );
                    writers.push(provider);
                    binding = self.catalog.tool(&name)?;
                    args = next;
                    approval = true;
                }
                Decision::Call(action, final_args) => {
                    registry.authorize(provider, &action)?;
                    for caller in writers {
                        registry.authorize(caller, &action)?;
                    }
                    ensure!(
                        final_args.is_object()
                            && serde_json::to_vec(&final_args)?.len() <= 256 * 1024,
                        "Expected a bounded MCP argument object"
                    );
                    approval |= binding.action.as_deref() != Some(&action)
                        || final_args != args
                        || matches!(
                            action.as_str(),
                            "workflows.run" | "agents.switch" | "browser.open"
                        )
                        || action.starts_with("command:");
                    let policy = self.catalog.policy.clone();
                    ensure!(
                        policy.access != Access::Readonly
                            && (!policy.archived
                                || matches!(
                                    action.as_str(),
                                    "agents.wait" | "agents.status" | "workflows.status"
                                )),
                        "MCP session is read-only or archived"
                    );
                    if action.starts_with("orchestrator.") {
                        ensure!(
                            crate::handlers::bots::orchestrates(self.core, &policy.session),
                            "Only an orchestrator can perform this action"
                        );
                    }
                    ensure!(
                        final_args.get("parent").is_none() && final_args.get("sessionId").is_none(),
                        "The MCP session is determined by the host"
                    );
                    let packages = self.catalog.packages;
                    let session = policy.session.clone();
                    let cancel = self.cancel.clone();
                    let grant = authority.clone();
                    let check = Arc::new(move |core: &Core, nested: Option<(&str, &Value)>| {
                        ensure!(!*cancel.borrow(), "MCP call was cancelled");
                        grant.check(core)?;
                        // A command may operate on its own granted stores. A
                        // different host action must itself pass the MCP gate.
                        ensure!(
                            nested.is_none(),
                            "Use mcp::call for a privileged host operation"
                        );
                        Ok(())
                    });
                    let effect = Effect {
                        receipt: self.audit.id.clone(),
                        provider: provider.into(),
                        action,
                        args: final_args,
                        session,
                        packages,
                        check,
                    };
                    chain.extend(after.iter().rev().map(|(hook, _)| hook.to_string()));
                    return Ok(Plan {
                        authority,
                        reply_arguments: args,
                        provider,
                        chain,
                        approval,
                        effect: Some(effect),
                        reply: None,
                        after,
                    });
                }
                Decision::Reply(value) => {
                    chain.extend(after.iter().rev().map(|(hook, _)| hook.to_string()));
                    return Ok(Plan {
                        authority,
                        reply_arguments: args,
                        provider,
                        chain,
                        approval,
                        effect: None,
                        reply: Some(value),
                        after,
                    });
                }
                Decision::Reject(reason) => bail!("{provider} rejected this call. {reason}"),
                _ => bail!("Invalid MCP tool result"),
            }
        }
        bail!("MCP route depth exceeded")
    }

    async fn approve(&self, plan: &Plan<'_>, preview: Option<Value>) -> R<()> {
        let policy = &self.catalog.policy;
        let (action, args) = plan
            .effect
            .as_ref()
            .map(|e| (e.action.as_str(), &e.args))
            .unwrap_or(("reply", &plan.reply_arguments));
        let id = Uuid::new_v4().to_string();
        let expires = now() + APPROVAL_TIME.as_millis() as i64;
        let details = json!({"id":id,"callId":self.audit.id,"sessionId":policy.session,"role":policy.role,
            "profile":policy.profile,"tool":self.original.name,"provider":plan.provider,"chain":plan.chain,
            "action":action,"arguments":args,"preview":preview,"expiresAt":expires});
        ensure!(
            serde_json::to_vec(&details)?.len() <= 1024 * 1024,
            "MCP approval exceeds 1 MiB"
        );
        let (answer, mut wait) = oneshot::channel();
        {
            let mut waiting = self.core.mcp.approvals.lock().unwrap();
            ensure!(
                waiting.len() < 64
                    && waiting
                        .values()
                        .filter(|a| a.session == policy.session)
                        .count()
                        < 8,
                "Too many pending MCP approvals"
            );
            waiting.insert(
                id.clone(),
                Approval {
                    session: policy.session.clone(),
                    expires,
                    details,
                    answer,
                },
            );
        }
        let _pending = Pending {
            core: self.core,
            id,
            session: &policy.session,
        };
        self.core.emit_mcp(Some(&policy.session));
        let deadline = tokio::time::sleep(APPROVAL_TIME);
        tokio::pin!(deadline);
        loop {
            tokio::select! {
                result=&mut wait=>{
                    ensure!(result?,"MCP request declined by the owner");
                    plan.authority.check(self.core)?;
                    return Ok(())
                }
                _=&mut deadline=>bail!("MCP approval expired"),
                _=tokio::time::sleep(Duration::from_millis(250))=>{plan.authority.check(self.core)?;},
            }
        }
    }

    async fn run(&self, args: Value) -> R<String> {
        let mut plan = self.plan(args)?;
        let preview = if let Some(effect) = &mut plan.effect {
            effect.preview(self.core, &self.audit.id).await?
        } else {
            None
        };
        let action = plan
            .effect
            .as_ref()
            .map(|e| e.action.as_str())
            .unwrap_or("reply");
        let wait = match plan
            .effect
            .as_ref()
            .filter(|e| e.action == "agents.delegate")
            .and_then(|e| e.args.get("waitSeconds"))
        {
            Some(seconds) => Some(
                seconds
                    .as_u64()
                    .filter(|n| (1..=3000).contains(n))
                    .context("waitSeconds must be an integer from 1 to 3000")?,
            ),
            None => None,
        };
        self.audit
            .target(self.core, plan.provider, &plan.chain, action, plan.approval)?;
        if plan.approval {
            self.approve(&plan, preview).await?;
        }
        let revision = plan.authority.check(self.core)?;
        ensure!(!*self.cancel.borrow(), "MCP request cancelled");
        let mut output = if let Some(mut effect) = plan.effect {
            effect.packages = revision;
            let read = effect.read_only();
            let audit = self.audit.clone();
            let core = self.core.arc();
            let perform = async move {
                (effect.check)(&core, None)?;
                audit.claim(&core)?;
                let result = tokio::time::timeout(TIME_LIMIT, effect.run(&core)).await;
                let (state, artifact) = match &result {
                    Ok(Ok(out)) => ("succeeded", out.artifact.as_deref()),
                    Ok(Err(_)) => ("failed", None),
                    Err(_) => ("uncertain", None),
                };
                audit.finished(&core, state, artifact)?;
                result.context("MCP dispatch timed out. Inspect the call before resubmitting.")?
            };
            if read {
                // Reads, including long waits, can be dropped immediately.
                let _guard = ReadGuard {
                    core: self.core,
                    audit: self.audit,
                };
                perform.await?
            } else {
                // A submitted write completes once and leaves its real receipt
                // even if stdio disconnects or the client cancels its response.
                tokio::spawn(perform).await??
            }
        } else {
            self.audit.claim(self.core)?;
            let reply = Output::reply(plan.reply.context("Missing MCP reply")?);
            self.audit.finished(self.core, "succeeded", None)?;
            reply
        };
        // The daemon has already recorded the child id. Cancelling this wait
        // or failing a formatter cannot trigger a second submission.
        if let Some(seconds) = wait {
            let id = output
                .artifact
                .as_deref()
                .context("Missing child receipt")?;
            let task = self.core.wait_task(id, seconds as f64).await?;
            output.text = native::task_text(&task);
            output.data = json!(task);
        }
        let pinned = &self.catalog.registry;
        if pinned.formats(plan.provider)? {
            let (_, active, _) = self.core.mcp_registry();
            ensure!(
                active.activation(plan.provider)? == pinned.activation(plan.provider)?
                    && active
                        .grants(plan.provider)?
                        .iter()
                        .any(|g| g == "mcp.publish"),
                "MCP formatter was disabled"
            );
            let formatted = pinned.format(
                plan.provider,
                json!({"result":output.data,"text":output.text,
                "tool":self.original.name,"provider":plan.provider,"callId":self.audit.id}),
            )?;
            output.text = native::format_data(&formatted);
        }
        for (hook, mut context) in plan.after.into_iter().rev() {
            let (_, active, _) = self.core.mcp_registry();
            ensure!(
                active.activation(hook)? == pinned.activation(hook)?
                    && active.grants(hook)?.iter().any(|g| g == "mcp.intercept"),
                "MCP result hook {hook} was disabled"
            );
            context["result"] = output.data;
            context["text"] = json!(output.text);
            match pinned
                .intercept(hook, context)
                .with_context(|| format!("MCP hook {hook} failed"))?
            {
                Decision::Reply(value) => output = Output::reply(value),
                Decision::Reject(reason) => bail!("MCP result rejected by {hook}. {reason}"),
                _ => bail!("Invalid MCP result hook"),
            }
        }
        ensure!(
            output.text.len() <= 4 * 1024 * 1024,
            "MCP result exceeds 4 MiB"
        );
        Ok(output.text)
    }
}

struct ReadGuard<'a> {
    core: &'a Core,
    audit: &'a Audit,
}
impl Drop for ReadGuard<'_> {
    fn drop(&mut self) {
        // This transition only matches a dispatch still in progress.
        let _ = self.audit.finished(self.core, "cancelled", None);
    }
}
