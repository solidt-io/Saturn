//! One child, one ordered connection. Only this layer handles wire correlation.
//! The child runs the approved program with fixed argv. Project data is never argv.
use super::{Operation, Provider};
use anyhow::{Context, Result, bail, ensure};
use serde_json::{Value, json};
use std::collections::{BTreeMap, HashMap};
use std::process::Stdio;
use std::time::Duration;
use tokio::io::{AsyncBufReadExt,AsyncReadExt, AsyncWriteExt,BufReader};
use tokio::process::{Child, ChildStdin, ChildStdout, Command};
use tokio::time::{Instant,timeout};

const FRAME:usize=16<<20;
const MAX_IN_FLIGHT: usize = 64;
const RPC_TIMEOUT: Duration = Duration::from_secs(30);

pub(super) struct Transport {
    child: Child,
    input: ChildStdin,
    output: BufReader<ChildStdout>,
    frame: Vec<u8>,
    rpc: bool,
    serial:u64,
    calls:HashMap<u64,(String,Instant)>,
    requests:HashMap<String,Value>,
}

impl Transport {
    pub fn spawn(provider:&Provider)->Result<Self> {
        provider.check_program()?;
        let home=std::env::var_os("HOME").context("No home directory for the provider")?;
        let mut env=BTreeMap::new();
        for key in ["HOME","USER","LOGNAME","LANG","LC_ALL","TERM","SHELL","TMPDIR","XDG_CONFIG_HOME","XDG_CACHE_HOME","XDG_DATA_HOME","XDG_RUNTIME_DIR","XDG_STATE_HOME","DBUS_SESSION_BUS_ADDRESS","SSL_CERT_FILE","SSL_CERT_DIR","NIX_SSL_CERT_FILE","TZ"]
            .into_iter().chain(provider.program.env.iter().map(String::as_str)) {
            if let Some(value)=std::env::var_os(key) {
                env.insert(key,value);
            }
        }
        let path=std::env::var_os("PATH").unwrap_or_default();
        let path=std::env::join_paths(std::env::split_paths(&path).filter(|p|p.is_absolute()))?;
        let mut child=Command::new(&provider.program.executable)
            // PATH entries can be symlinks to multicall binaries (coreutils,
            // busybox). Execute the approved target with its declared applet.
            .arg0(&provider.program.name)
            .args(&provider.program.args)
            .env_clear().envs(env).env("PATH",path)
            .current_dir(home)
            .stdin(Stdio::piped()).stdout(Stdio::piped())
            // Provider stderr can contain credentials. Never forward it across the daemon boundary.
            .stderr(Stdio::null()).kill_on_drop(true).spawn()
            .with_context(||format!("Cannot start {}",provider.info.label))?;
        let input=child.stdin.take().context("No provider stdin")?;
        let output=BufReader::new(child.stdout.take().context("No provider stdout")?);
        Ok(Self{child,input,output,frame:Vec::new(),rpc:provider.program.json_rpc,serial:0,calls:HashMap::new(),requests:HashMap::new()})
    }
    pub fn pid(&self)->Option<u32>{ self.child.id() }
    pub fn deadline(&self)->Option<Instant>{
        self.calls.values().map(|(_,deadline)|*deadline).min()
    }
    pub async fn close(&mut self){
        let _=self.input.shutdown().await;
        if timeout(Duration::from_millis(1200),self.child.wait()).await.is_err(){
            let _=self.child.kill().await;
        }
    }

    /// read_until is cancellation safe. Account for the partial line on a select retry.
    pub async fn read(&mut self)->Result<Value>{
        loop {
            let remaining=FRAME+1-self.frame.len();
            let n=(&mut self.output).take(remaining as u64).read_until(b'\n',&mut self.frame).await?;
            ensure!(n>0,"Provider closed its connection");
            ensure!(self.frame.len()<=FRAME && self.frame.last()==Some(&b'\n'),"Invalid or oversized provider frame");
            if self.frame.iter().all(u8::is_ascii_whitespace){self.frame.clear();continue;}
            let mut msg:Value=serde_json::from_slice(&self.frame).context("Invalid provider JSON")?;
            self.frame.clear();
            if !self.rpc {
                return Ok(json!({"kind":"message","message":msg}));
            }
            ensure!(msg["jsonrpc"]=="2.0","Expected a JSON-RPC 2.0 response");
            let id=msg["id"].clone();
            if let Some(method)=msg["method"].as_str().map(str::to_string) {
                let params=msg["params"].take();
                if id.is_null(){
                    return Ok(json!({"kind":"notify","method":method,"params":params}));
                }
                ensure!(id.as_i64().is_some() || id.as_str().is_some_and(|s|s.len()<=256), "Invalid server request ID");
                ensure!(self.requests.len()<MAX_IN_FLIGHT,"Too many pending server requests");
                ensure!(!self.requests.values().any(|v|v==&id),"Duplicate server request ID");
                let handle=uuid::Uuid::new_v4().to_string();
                self.requests.insert(handle.clone(),id);
                return Ok(json!({"kind":"request","id":handle,"method":method,"params":params}));
            }
            let id=id.as_u64().context("Missing response ID")?;
            let (key,_)=self.calls.remove(&id).context("Unmatched provider response")?;
            ensure!(msg.get("result").is_some() ^ msg.get("error").is_some(),"Invalid provider response");
            return Ok(json!({"kind":"reply","key":key,"result":msg["result"],"error":msg["error"]}));
        }
    }
    pub async fn write(&mut self,op:Operation)->Result<()> {
        let msg=match op {
            Operation::Call{key,method,params} if self.rpc=>{
                ensure!(self.calls.len()<MAX_IN_FLIGHT && !key.is_empty() && key.len()<=256,"Too many requests or invalid request key");
                self.serial=self.serial.checked_add(1).context("Request ID exhausted")?;
                self.calls.insert(self.serial,(key,Instant::now()+RPC_TIMEOUT));
                json!({"jsonrpc":"2.0","method":method,"params":params,"id":self.serial})
            }
            Operation::Notify{method,params} if self.rpc=>json!({"jsonrpc":"2.0","method":method,"params":params}),
            Operation::Respond{id,result} if self.rpc=>{
                let id=self.requests.remove(&id).context("Unmatched server request")?;
                json!({"jsonrpc":"2.0","result":result,"id":id})
            }
            Operation::Reject{id} if self.rpc=>{
                let id=self.requests.remove(&id).context("Unmatched server request")?;
                json!({"jsonrpc":"2.0","error":{"code":-32601,"message":"Unsupported provider request"},"id":id})
            }
            Operation::Write{message} if !self.rpc=>message,
            _=>bail!("Operation is unavailable for this provider or connection"),
        };
        let mut line=serde_json::to_vec(&msg)?;
        ensure!(line.len()<FRAME,"Provider message exceeds 16 MiB");
        line.push(b'\n');
        timeout(Duration::from_secs(5), self.input.write_all(&line)).await.context("Provider is not reading messages")??;
        Ok(())
    }
}
