//! Use only the portable client, even when called by the daemon tests.
use anyhow::{Context, Result, bail};
use saturn_client::{Decision, Machine, Workspace};
use std::io::{self, Write};

pub async fn run(
    client: &Workspace,
    machine: &Machine,
    args: &[&str],
    out: &mut impl Write,
) -> Result<()> {
    match args {
        [] | ["list"] => {
            let state = client.state(machine).context("missing machine")?;
            for session in state.sessions.values() {
                writeln!(out, "{}", serde_json::to_string(session)?)?;
            }
        }
        ["send", id, text] => client.send(&machine.session(*id), text).await?,
        ["history" | "watch", id] => {
            let target = machine.session(*id);
            let mut changes = client.subscribe();
            let mut chat = client.open_chat(&target).await?;
            writeln!(out, "{}", serde_json::to_string(&chat)?)?;
            if args[0] == "watch" {
                loop {
                    changes.changed().await?;
                    if let Some(next) = client.chat(&target) {
                        if chat != next {
                            writeln!(out, "{}", serde_json::to_string(&next)?)?;
                            chat = next;
                        }
                    } else if client
                        .state(machine)
                        .is_none_or(|s| !s.sessions.contains_key(*id))
                    {
                        break;
                    }
                }
            }
            client.close_chat(&target);
        }
        ["review", id] => {
            let target = machine.session(*id);
            client.open_chat(&target).await?;
            let pending = client
                .pending(&target)
                .into_iter()
                .find(|p| p.approval().questions.is_empty())
                .context("no pending tool approval")?;
            // Escape terminal control characters and hold the exact handle
            // while the network reader continues reconciling live events.
            writeln!(out, "{}", serde_json::to_string(pending.approval())?)?;
            writeln!(
                out,
                "Type allow or deny, or press Enter to leave it pending."
            )?;
            out.flush()?;
            let text = tokio::task::spawn_blocking(|| {
                let mut text = String::new();
                io::stdin().read_line(&mut text)?;
                Ok::<_, io::Error>(text)
            })
            .await??;
            let decision = match text.trim() {
                "allow" => Decision::Allow,
                "deny" => Decision::Deny,
                _ => return Ok(()),
            };
            client.approve(&pending, decision).await?;
        }
        ["terminal", id] => {
            let target = machine.session(*id);
            let terminal = client.attach(&target, 80, 24).await?;
            client.detach(&target).await?;
            writeln!(out, "{}", serde_json::to_string(&terminal)?)?;
        }
        _ => bail!("expected list, history ID, watch ID, send ID TEXT, review ID or terminal ID"),
    }
    Ok(())
}
