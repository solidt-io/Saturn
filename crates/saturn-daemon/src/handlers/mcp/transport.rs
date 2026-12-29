use super::*;
use sha2::{Digest, Sha256};

#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub(super) struct Request {
    pub connection_id: String,
    #[serde(default)]
    pub request_id: Value,
    #[serde(default)]
    method: String,
    #[serde(default)]
    params: Value,
}

#[derive(Default)]
struct Activity {
    closed: bool,
    seen: HashSet<String>,
    running: HashMap<String, watch::Sender<bool>>,
}

fn id(value: &Value) -> R<String> {
    ensure!(
        value.is_u64() || value.is_i64() || value.as_str().is_some_and(|s| s.len() <= 256),
        "Expected a string or integer MCP request id"
    );
    Ok(value.to_string())
}

struct Guard<'a> {
    connection: &'a Connection,
    key: String,
}

impl Drop for Guard<'_> {
    fn drop(&mut self) {
        self.connection
            .activity
            .lock()
            .unwrap()
            .running
            .remove(&self.key);
    }
}

type DigestBytes = [u8; 32];
fn digest(value: &impl serde::Serialize) -> DigestBytes {
    Sha256::digest(serde_json::to_vec(value).expect("serializable MCP metadata")).into()
}

fn keys(s: &Selection) -> [DigestBytes; 3] {
    [digest(&s.tools), digest(&s.resources), digest(&s.prompts)]
}

struct Cache {
    instructions: DigestBytes,
    supported: [bool; 3],
    announced: [DigestBytes; 3],
    discovered: [DigestBytes; 3],
    bindings: HashMap<String, String>,
}

fn bindings(s: &Selection) -> HashMap<String, String> {
    s.tools
        .iter()
        .map(|t| (t.name.clone(), t.revision.clone()))
        .collect()
}

pub(super) struct Connection {
    pub id: String,
    pub session: String,
    cache: Mutex<Cache>,
    activity: Mutex<Activity>,
}

fn error(code: i32, message: impl ToString) -> Value {
    json!({"error":{"code":code,"message":message.to_string()}})
}

impl Core {
    pub(super) async fn open_mcp(&self, socket: u64, session: SessionId) -> R<Value> {
        ensure!(
            socket != 0 && !self.mcp.bound(socket),
            "This socket already has an MCP session"
        );
        let catalog = Catalog::load(self, &session.session_id)?;
        ensure!(
            catalog.policy.access != Access::Readonly && !catalog.policy.archived,
            "An MCP adapter requires an active writable session"
        );
        let selection = catalog.selection;
        let id = Uuid::new_v4().to_string();
        let initial = keys(&selection);
        let supported = [
            true,
            !selection.resources.is_empty(),
            !selection.prompts.is_empty(),
        ];
        let mut capabilities = json!({"tools":{"listChanged":true}});
        if supported[1] {
            capabilities["resources"] = json!({"listChanged":true});
        }
        if supported[2] {
            capabilities["prompts"] = json!({"listChanged":true});
        }
        let connection = Arc::new(Connection {
            id: id.clone(),
            session: session.session_id,
            cache: Mutex::new(Cache {
                instructions: digest(&selection.instructions),
                supported,
                announced: initial,
                discovered: initial,
                bindings: bindings(&selection),
            }),
            activity: Mutex::default(),
        });
        let mut active = self.mcp.connections.lock().unwrap();
        ensure!(
            active.len() < 1024 && !active.contains_key(&socket),
            "MCP adapter unavailable"
        );
        active.insert(socket, Some(connection));
        Ok(
            json!({"connectionId":id,"capabilities":capabilities,"instructions":selection.instructions}),
        )
    }
}

impl Connection {
    pub fn close(&self) {
        let mut activity = self.activity.lock().unwrap();
        activity.closed = true;
        for cancel in activity.running.values() {
            let _ = cancel.send(true);
        }
    }

    pub fn cancel(&self, request: &Value) -> R<Value> {
        let id = id(request)?;
        let mut activity = self.activity.lock().unwrap();
        if let Some(cancel) = activity.running.get(&id) {
            let _ = cancel.send(true);
        } else if activity.seen.len() < 65536 {
            // RPC tasks can start in a different order than WebSocket frames.
            activity.seen.insert(id);
        }
        Ok(json!({}))
    }

    fn register(&self, request: &Value) -> R<(Guard<'_>, watch::Receiver<bool>)> {
        let key = id(request)?;
        let mut activity = self.activity.lock().unwrap();
        ensure!(
            !activity.closed && activity.running.len() < 32 && activity.seen.len() < 65536,
            "MCP adapter closed or request limit reached"
        );
        ensure!(
            activity.seen.insert(key.clone()),
            "MCP request already received or cancelled"
        );
        let (sender, receiver) = watch::channel(false);
        activity.running.insert(key.clone(), sender);
        Ok((
            Guard {
                connection: self,
                key,
            },
            receiver,
        ))
    }

    pub fn reconnect(&self, selection: &Selection) -> bool {
        let cache = self.cache.lock().unwrap();
        cache.instructions != digest(&selection.instructions)
            || cache.discovered != keys(selection)
            || !cache.supported[1] && !selection.resources.is_empty()
            || !cache.supported[2] && !selection.prompts.is_empty()
    }

    pub fn check(&self, binding: &Binding) -> R<()> {
        let cache = self.cache.lock().unwrap();
        ensure!(
            cache.bindings.get(&binding.name) == Some(&binding.revision),
            "MCP tool {} changed. Refresh tools/list before calling it.",
            binding.name
        );
        Ok(())
    }

    pub async fn changes(&self, core: &Core) -> R<Value> {
        let selection = Catalog::load(core, &self.session)?.selection;
        let fresh = keys(&selection);
        let mut notifications = vec![];
        {
            let mut cache = self.cache.lock().unwrap();
            for (index, name) in ["tools", "resources", "prompts"].into_iter().enumerate() {
                if cache.supported[index] && fresh[index] != cache.announced[index] {
                    notifications.push(format!("notifications/{name}/list_changed"));
                }
            }
            cache.announced = fresh;
        }
        Ok(json!({"notifications":notifications,"reconnect":self.reconnect(&selection)}))
    }

    fn discovered(&self, core: &Core, selection: &Selection, index: usize) {
        let mut cache = self.cache.lock().unwrap();
        let hash = keys(selection)[index];
        let changed = cache.discovered[index] != hash;
        cache.discovered[index] = hash;
        cache.announced[index] = hash;
        if index == 0 {
            cache.bindings = bindings(selection);
        }
        drop(cache);
        if changed {
            core.emit_mcp(Some(&self.session));
        }
    }

    pub async fn request(&self, core: &Core, request: Request) -> R<Value> {
        let (_guard, cancel) = self.register(&request.request_id)?;
        let catalog = Catalog::load(core, &self.session)?;
        let selection = &catalog.selection;
        let params = &request.params;
        let name = params["name"].as_str().unwrap_or_default();
        let result = match request.method.as_str() {
            "tools/list" => {
                let tools=selection.tools.iter().map(|t|json!({"name":t.name,"description":t.description,"inputSchema":t.input_schema})).collect::<Vec<_>>();
                self.discovered(core, selection, 0);
                json!({"tools":tools})
            }
            "resources/list" => {
                let resources = selection
                    .resources
                    .iter()
                    .map(|r| json!({"name":r.name,"uri":r.uri,"mimeType":r.mime_type}))
                    .collect::<Vec<_>>();
                self.discovered(core, selection, 1);
                json!({"resources":resources})
            }
            "resources/templates/list" => json!({"resourceTemplates":[]}),
            "resources/read" => {
                ensure!(
                    self.cache.lock().unwrap().discovered[1] == digest(&selection.resources),
                    "Refresh resources/list"
                );
                let Some(r) = selection.resources.iter().find(|r| params["uri"] == r.uri) else {
                    return Ok(error(-32002, "Resource not found"));
                };
                json!({"contents":[{"uri":r.uri,"mimeType":r.mime_type,"text":r.text}]})
            }
            "prompts/list" => {
                let prompts = selection
                    .prompts
                    .iter()
                    .map(|p| {
                        let args = p
                            .arguments
                            .iter()
                            .map(|name| json!({"name":name,"required":true}))
                            .collect::<Vec<_>>();
                        json!({"name":p.name,"description":p.description,"arguments":args})
                    })
                    .collect::<Vec<_>>();
                self.discovered(core, selection, 2);
                json!({"prompts":prompts})
            }
            "prompts/get" => {
                ensure!(
                    self.cache.lock().unwrap().discovered[2] == digest(&selection.prompts),
                    "Refresh prompts/list"
                );
                let Some(prompt) = selection.prompts.iter().find(|p| p.name == name) else {
                    return Ok(error(-32602, "Unknown prompt"));
                };
                let text = match prompt.render(params.get("arguments").unwrap_or(&json!({}))) {
                    Ok(text) => text,
                    Err(e) => return Ok(error(-32602, e)),
                };
                json!({"description":prompt.description,"messages":[{"role":"user","content":{"type":"text","text":text}}]})
            }
            "tools/call" => {
                let tool = match catalog.tool(name).and_then(|b| self.check(b).map(|_| b)) {
                    Ok(tool) => tool,
                    Err(e) => return Ok(error(-32602, e)),
                };
                let result = self
                    .execute(core, &catalog, tool, &request.request_id, params, cancel)
                    .await;
                let (text, failed) = match result {
                    Ok(text) => (text, false),
                    Err(e) => (format!("{e:#}").chars().take(4096).collect(), true),
                };
                let mut out = json!({"content":[{"type":"text","text":text}]});
                if failed {
                    out["isError"] = json!(true);
                }
                out
            }
            _ => return Ok(error(-32601, "Unsupported MCP method")),
        };
        Ok(json!({"result":result}))
    }
}
