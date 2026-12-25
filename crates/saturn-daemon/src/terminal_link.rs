//! A remote PTY subscription belongs to just one authenticated desktop socket.
//! Closing that socket releases its upstream subscription, not the shell.
use crate::{core::Core, emit::Client};
use anyhow::{Context, Result, ensure};
use saturn_cli::client::SaturnClient;
use serde::Deserialize;
use serde_json::{Value, json};
use std::{collections::HashMap, sync::Arc, time::Duration};

struct Link {
    upstream: SaturnClient,
    key: String,
}
impl Drop for Link {
    fn drop(&mut self) {
        self.upstream.close();
    }
}
#[derive(Default)]
pub struct Terminals(HashMap<(String, String), Link>);
#[derive(Deserialize)]
struct Request {
    name: String,
    method: String,
    params: Value,
}

impl Terminals {
    pub async fn call(
        &mut self,
        core: &Arc<Core>,
        owner: &Arc<Client>,
        params: Value,
    ) -> Result<Value> {
        let Request {
            name,
            method,
            params,
        } = serde_json::from_value(params)?;
        ensure!(
            matches!(
                method.as_str(),
                "pty.attach" | "pty.input" | "pty.resize" | "pty.detach"
            ),
            "Invalid terminal method"
        );
        let id = params["id"]
            .as_str()
            .context("Missing terminal id")?
            .to_owned();
        let k = (name.clone(), id.clone());
        if method == "pty.detach" {
            self.0.remove(&k);
            return Ok(Value::Null);
        }
        let key = core.relay.key(&name)?;
        if method == "pty.attach" {
            self.0.remove(&k);
            ensure!(self.0.len() < 64, "Too many open terminals");
            let link = Link {
                upstream: core.relay.terminal_client(&name, &key)?,
                key: key.clone(),
            };
            let weak = Arc::downgrade(core);
            let tx = owner.tx.clone();
            let expected = key.clone();
            let source = name.clone();
            let _unsubscribe=link.upstream.on("pty.data",move |data|{
                if data["id"]==id && weak.upgrade().is_some_and(|c|c.relay.key(&source).ok().as_ref()==Some(&expected)) {
                    let _=tx.send(json!({"event":"hub.pty.data","data":{"name":source,"id":id,"data":data["data"]}}).to_string());
                }
            });
            tokio::time::timeout(Duration::from_secs(8), link.upstream.connect()).await??;
            ensure!(core.relay.key(&name)? == key, "Environment changed");
            let result = link.upstream.call("pty.attach", params).await?;
            self.0.insert(k, link);
            return Ok(result);
        }
        let link = self.0.get(&k).context("Attach the terminal first")?;
        ensure!(link.key == key, "Environment changed");
        link.upstream.call(&method, params).await
    }
}
