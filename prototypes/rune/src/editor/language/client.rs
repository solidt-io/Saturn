//! Local LSP stdio transport. The user approves a known executable and a
//! checkout from a native dialog. A response can propose edits, never launch
//! a command, apply server requests or open arbitrary files.
use anyhow::{Context, Result, bail, ensure};
use rune_ui::Waker;
use serde_json::{Value, json};
use std::{
    env,
    path::{Path, PathBuf},
    process::Stdio,
    time::Duration,
};
use tokio::{
    io::{AsyncBufRead, AsyncBufReadExt, AsyncReadExt, AsyncWrite, AsyncWriteExt, BufReader},
    process::Command,
    sync::mpsc::{self, Receiver, Sender},
    time::{Instant, timeout},
};
use url::Url;

const MAX_MESSAGE: usize = 8 * 1024 * 1024;
const MAX_HEADER: usize = 8192;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Provider {
    pub program: &'static str,
    pub args: &'static [&'static str],
    pub language: &'static str,
}

impl Provider {
    pub fn for_path(path: &str) -> Option<Self> {
        let (program, args, language): (&str, &[&str], &str) = match path.rsplit_once('.')?.1 {
            "rs" => ("rust-analyzer", &[], "rust"),
            "c" | "h" => (
                "clangd",
                &["--background-index=false", "--enable-config=false"],
                "c",
            ),
            "cpp" | "cc" | "cxx" | "hpp" => (
                "clangd",
                &["--background-index=false", "--enable-config=false"],
                "cpp",
            ),
            "go" => ("gopls", &[], "go"),
            "py" | "pyi" => ("pylsp", &[], "python"),
            "nix" => ("nil", &[], "nix"),
            "ts" | "mts" | "cts" => ("typescript-language-server", &["--stdio"], "typescript"),
            "tsx" => (
                "typescript-language-server",
                &["--stdio"],
                "typescriptreact",
            ),
            "js" | "cjs" | "mjs" => ("typescript-language-server", &["--stdio"], "javascript"),
            "jsx" => (
                "typescript-language-server",
                &["--stdio"],
                "javascriptreact",
            ),
            "sql" => ("sqls", &[], "sql"),
            "lua" => ("lua-language-server", &[], "lua"),
            "zig" => ("zls", &[], "zig"),
            _ => return None,
        };
        Some(Self {
            program,
            args,
            language,
        })
    }
}

#[derive(Clone)]
pub struct Launch {
    pub provider: Provider,
    pub exe: PathBuf,
    pub root: PathBuf,
}

impl Launch {
    pub fn resolve(provider: Provider, root: &Path) -> Result<Self> {
        let root = root.canonicalize()?;
        ensure!(root.is_dir(), "Choose a local working directory");
        let path = env::var_os("PATH").context("Missing PATH")?;
        let exe = env::split_paths(&path)
            .filter(|dir| dir.is_absolute())
            .map(|dir| dir.join(format!("{}{}", provider.program, env::consts::EXE_SUFFIX)))
            .find(|path| path.is_file() && path.canonicalize().is_ok_and(|p| !p.starts_with(&root)))
            .with_context(|| format!("{} is unavailable on the local PATH", provider.program))?;
        Ok(Self {
            provider,
            exe,
            root,
        })
    }

    pub fn uri(&self, relative: &str) -> Result<String> {
        let absolute = self.root.join(relative).canonicalize()?;
        ensure!(
            absolute.starts_with(&self.root) && absolute.is_file(),
            "File is outside the approved session"
        );
        file_uri(&absolute)
    }

    pub fn relative(&self, uri: &str) -> Result<String> {
        let url = Url::parse(uri)?;
        ensure!(
            url.scheme() == "file" && url.query().is_none() && url.fragment().is_none(),
            "Expected a plain file URI"
        );
        let path = url
            .to_file_path()
            .ok()
            .context("Unsupported URI")?
            .canonicalize()?;
        ensure!(path.is_file(), "Expected an existing file");
        let file = path
            .strip_prefix(&self.root)
            .context("Reference is outside the session")?;
        Ok(file
            .to_str()
            .context("Non-UTF-8 path")?
            .replace(std::path::MAIN_SEPARATOR, "/"))
    }
}

fn file_uri(path: &Path) -> Result<String> {
    Ok(Url::from_file_path(path)
        .ok()
        .context("Invalid local path")?
        .into())
}

pub enum Update {
    Initialized(Value),
    Reply(u64, Result<Value, String>),
    Diagnostics(Value),
    Stopped(String),
}

pub struct Client {
    pub launch: Launch,
    tx: Sender<Value>,
    rx: Receiver<Update>,
}

impl Client {
    pub fn start(launch: Launch, wake: Waker) -> Result<Self> {
        let (tx, requests) = mpsc::channel(10);
        let (responses, rx) = mpsc::channel(20);
        let settings = launch.clone();
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()?;
        std::thread::Builder::new()
            .name("saturn-lsp".into())
            .spawn(move || {
                runtime.block_on(async move {
                    if let Err(error) = serve(settings, requests, &responses, &wake).await {
                        let _ = responses
                            .send(Update::Stopped(
                                format!("{error:#}").chars().take(512).collect(),
                            ))
                            .await;
                        wake();
                    }
                });
            })?;
        Ok(Self { launch, tx, rx })
    }

    pub fn poll(&mut self) -> Option<Update> {
        self.rx.try_recv().ok()
    }

    pub fn send(&self, message: Value) -> Result<()> {
        self.tx
            .try_send(message)
            .map_err(|_| anyhow::anyhow!("Language server busy or closed"))
    }

    pub fn cancel(&self, id: u64) {
        let _ = self.send(notice("$/cancelRequest", json!({"id":id})));
    }
}

pub fn notice(method: &str, params: Value) -> Value {
    json!({"jsonrpc":"2.0","method":method,"params":params})
}

pub fn request(id: u64, method: &str, params: Value) -> Value {
    json!({"jsonrpc":"2.0","id":id,"method":method,"params":params})
}

async fn read_frame<R: AsyncBufRead + Unpin>(reader: &mut R) -> Result<Value> {
    let mut total = 0;
    let mut length = None;
    loop {
        let mut line = vec![];
        let size = reader
            .take((MAX_HEADER + 1 - total) as u64)
            .read_until(b'\n', &mut line)
            .await?;
        ensure!(size > 0, "Language server closed stdout");
        total += size;
        ensure!(total <= MAX_HEADER, "Oversized LSP header");
        let line = std::str::from_utf8(&line)?.trim();
        if line.is_empty() {
            break;
        }
        let (name, value) = line.split_once(':').context("Invalid LSP header")?;
        if name.eq_ignore_ascii_case("Content-Length") {
            ensure!(length.is_none(), "Duplicate LSP content length");
            length = Some(value.trim().parse::<usize>()?);
        }
    }
    let size = length.context("Missing LSP content length")?;
    ensure!((1..=MAX_MESSAGE).contains(&size), "Oversized LSP message");
    let mut bytes = vec![0; size];
    reader.read_exact(&mut bytes).await?;
    let body: Value = serde_json::from_slice(&bytes)?;
    ensure!(body.is_object(), "Expected an LSP object");
    Ok(body)
}

async fn send_frame<W: AsyncWrite + Unpin>(writer: &mut W, message: &Value) -> Result<()> {
    let body = serde_json::to_vec(message)?;
    ensure!(body.len() <= MAX_MESSAGE, "Oversized LSP request");
    timeout(Duration::from_secs(3), async {
        writer
            .write_all(format!("Content-Length: {}\r\n\r\n", body.len()).as_bytes())
            .await?;
        writer.write_all(&body).await?;
        writer.flush().await
    })
    .await
    .context("Language server stopped reading")??;
    Ok(())
}

fn server_response(message: &Value, folder: &Value) -> Value {
    let id = &message["id"];
    let result = match message["method"].as_str().unwrap_or_default() {
        "workspace/configuration" => {
            let count = message["params"]["items"]
                .as_array()
                .map_or(0, Vec::len)
                .min(256);
            Value::Array(vec![Value::Null; count])
        }
        "workspace/workspaceFolders" => json!([folder]),
        "window/workDoneProgress/create"
        | "client/registerCapability"
        | "client/unregisterCapability"
        | "window/showMessageRequest"
        | "workspace/diagnostic/refresh" => Value::Null,
        "workspace/applyEdit" => {
            json!({"applied":false,"failureReason":"Only user-selected edits can be applied"})
        }
        _ => {
            return json!({"jsonrpc":"2.0","id":id,"error":{"code":-32601,"message":"Unsupported language server request"}});
        }
    };
    json!({"jsonrpc":"2.0","id":id,"result":result})
}

async fn serve(
    launch: Launch,
    mut requests: Receiver<Value>,
    responses: &Sender<Update>,
    wake: &Waker,
) -> Result<()> {
    let mut child = Command::new(&launch.exe)
        .args(launch.provider.args)
        .current_dir(&launch.root)
        .env_remove("SATURN_TOKEN")
        .env_remove("SATURN_URL")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true)
        .spawn()
        .with_context(|| format!("Unable to start {}", launch.provider.program))?;
    let mut stdin = child.stdin.take().context("Missing server stdin")?;
    let stdout = child.stdout.take().context("Missing server stdout")?;
    let (incoming, mut frames) = mpsc::channel(2);
    // Receive complete frames. Selecting a different branch between a header
    // and its body must not discard partial reads.
    tokio::spawn(async move {
        let mut reader = BufReader::new(stdout);
        loop {
            let frame = read_frame(&mut reader).await;
            let failed = frame.is_err();
            if incoming.send(frame).await.is_err() || failed {
                break;
            }
        }
    });
    let uri = file_uri(&launch.root)?;
    let folder =
        json!({"name":launch.root.file_name().unwrap_or_default().to_string_lossy(),"uri":uri});
    let initialize = json!({
        "processId":std::process::id(),
        "clientInfo":{"name":"Saturn","version":env!("CARGO_PKG_VERSION")},
        "rootUri":uri,
        "workspaceFolders":[folder],
        "capabilities":{
            "general":{"positionEncodings":["utf-16"]},
            "workspace":{"workspaceFolders":true,"configuration":true,"workspaceEdit":{"documentChanges":true}},
            "textDocument":{
                "synchronization":{"didSave":true},
                "publishDiagnostics":{"versionSupport":true},
                "completion":{"completionItem":{"snippetSupport":false,"insertReplaceSupport":true}},
                "codeAction":{"codeActionLiteralSupport":{"codeActionKind":{"valueSet":["quickfix","refactor","source"]}}},
                "rename":{"prepareSupport":false}
            }
        }
    });
    send_frame(&mut stdin, &request(0, "initialize", initialize)).await?;
    let mut initialized = false;
    let deadline = Instant::now() + Duration::from_secs(15);
    loop {
        let message = tokio::select! {
            result=frames.recv()=>result.context("Language server stopped")??,
            outbound=requests.recv()=>{
                let Some(outbound)=outbound else {break};
                send_frame(&mut stdin,&outbound).await?;
                continue;
            }
            _=tokio::time::sleep_until(deadline),if !initialized=>bail!("Language server initialization timed out"),
        };
        let update = if let Some(method) = message["method"].as_str() {
            if !message["id"].is_null() {
                send_frame(&mut stdin, &server_response(&message, &folder)).await?;
                continue;
            }
            if method != "textDocument/publishDiagnostics" {
                continue;
            }
            Update::Diagnostics(message["params"].clone())
        } else {
            let Some(id) = message["id"].as_u64() else {
                continue;
            };
            let result = if message["error"].is_object() {
                Err(message["error"]["message"]
                    .as_str()
                    .unwrap_or("Language request failed")
                    .chars()
                    .take(512)
                    .collect())
            } else {
                Ok(message["result"].clone())
            };
            if id == 0 && !initialized {
                let capabilities = result.map_err(anyhow::Error::msg)?["capabilities"].clone();
                ensure!(
                    capabilities["positionEncoding"]
                        .as_str()
                        .unwrap_or("utf-16")
                        == "utf-16",
                    "Language server requires a different position encoding"
                );
                send_frame(&mut stdin, &notice("initialized", json!({}))).await?;
                initialized = true;
                Update::Initialized(capabilities)
            } else {
                Update::Reply(id, result)
            }
        };
        if responses.send(update).await.is_err() {
            break;
        }
        wake();
    }
    if initialized {
        let _ = send_frame(&mut stdin, &request(u64::MAX, "shutdown", Value::Null)).await;
        let _ = timeout(Duration::from_millis(350), async {
            while let Some(Ok(frame)) = frames.recv().await {
                if frame["id"] == u64::MAX {
                    break;
                }
            }
        })
        .await;
        let _ = send_frame(&mut stdin, &notice("exit", Value::Null)).await;
    }
    if timeout(Duration::from_millis(500), child.wait())
        .await
        .is_err()
    {
        let _ = child.kill().await;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[tokio::test]
    async fn malformed_messages_are_bounded_and_input_frames_are_preserved() -> Result<()> {
        for message in [
            "Content-Length: 16000000\r\n\r\n",
            "Content-Length: 1\r\nContent-Length: 2\r\n\r\n{}",
            "X: 1\r\n\r\n{}",
        ] {
            assert!(read_frame(&mut message.as_bytes()).await.is_err());
        }
        let mut stream = vec![];
        for value in [json!({"x":"ø🪐"}), json!({"x":42})] {
            send_frame(&mut stream, &value).await?
        }
        let mut input = stream.as_slice();
        assert_eq!(read_frame(&mut input).await?["x"], "ø🪐");
        assert_eq!(read_frame(&mut input).await?["x"], 42);
        assert!(
            server_response(
                &json!({"id":3,"method":"workspace/applyEdit"}),
                &Value::Null
            )["result"]["applied"]
                == false
        );
        Ok(())
    }

    #[test]
    fn only_files_inside_approved_checkout_are_reachable() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let root = dir.path().join("checkout");
        std::fs::create_dir(&root)?;
        std::fs::write(root.join("x.c"), "")?;
        std::fs::write(dir.path().join("private.c"), "")?;
        let launch = Launch {
            provider: Provider::for_path("x.c").unwrap(),
            exe: PathBuf::new(),
            root,
        };
        let uri = launch.uri("x.c")?;
        assert_eq!(launch.relative(&uri)?, "x.c");
        assert!(launch.uri("../private.c").is_err());
        assert!(
            launch
                .relative(&file_uri(&dir.path().join("private.c"))?)
                .is_err()
        );
        assert!(launch.relative("https://example.com/hidden").is_err());
        Ok(())
    }
}
