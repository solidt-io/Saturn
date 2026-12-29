//! Synchronous translators for chat providers. State is private to one connection.
//! The VM never sees a process handle, environment, session token or an RPC client.
use anyhow::{Context as _, Result, bail, ensure};
use rune::{
    Context, Diagnostics, Module, Source, Sources, Value, Vm,
    runtime::{Object, SyncFunction, budget},
    termcolor::Buffer,
};
use serde::{Deserialize, Serialize};
use serde_json::Value as Json;
use std::{collections::BTreeSet, sync::Arc};
use crate::actions::bounded_json;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Spec {
    pub protocol: u32,
    pub program: String,
    #[serde(default)]
    pub args: Vec<String>,
    #[serde(default)]
    pub env: Vec<String>,
    #[serde(default)]
    pub capabilities: Vec<String>,
    #[serde(default)]
    pub framing: Framing,
    #[serde(default, skip_serializing_if="Option::is_none")]
    pub reuse_delay_ms: Option<u32>,
}

#[derive(Default, Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Framing {
    #[default]
    Jsonrpc,
    Jsonl,
}

impl Spec {
    pub fn has(&self, capability: &str) -> bool {
        self.capabilities.iter().any(|c| c==capability)
    }

    pub(crate) fn validate(&self) -> Result<()> {
        ensure!(self.protocol == 1, "Unsupported provider protocol");
        if let Some(ms)=self.reuse_delay_ms{
            ensure!((1..=60_000).contains(&ms) && self.has("resume") && self.has("preflight"),
                "A connection reuse delay requires resume and preflight, up to 60 seconds");
        }
        let p=&self.program;
        ensure!(p.len()<=128 && p.as_bytes().first().is_some_and(u8::is_ascii_alphanumeric) &&
            p.bytes().all(|c| c.is_ascii_alphanumeric() || b"-_.+".contains(&c)), "Expected a provider executable name on PATH");
        ensure!(self.args.len()<=32 && self.args.iter().all(|s| s.len()<=512 && !s.chars().any(char::is_control)), "Invalid fixed provider arguments");
        ensure!(self.env.len()<=32 && self.env.iter().all(|k| {
            k.len()<=96 && k.as_bytes().first().is_some_and(u8::is_ascii_uppercase)
                && k.bytes().all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || c == b'_')
                && !["SATURN", "LD_", "DYLD_", "PYTHON", "NODE_OPTIONS","BASH_ENV","ENV","PATH"].iter().any(|prefix|k.starts_with(prefix))
        }), "Invalid provider environment name");
        let mut unique=BTreeSet::new();
        for cap in &self.capabilities {
            ensure!(matches!(cap.as_str(),"models"|"preflight"|"effort"|"images"|"interrupt"|"steer"|"resume"|"approvals"|"questions"|"usage"|"mcp"|"compact"|"auto"|"full") && unique.insert(cap),"Unknown or duplicate provider capability {cap}");
        }
        Ok(())
    }
}

const FRAME:usize = 16<<20;
const STATE:usize = 256<<10;

pub struct Adapter {
    step: SyncFunction,
}

fn field(value: Value, key: &str, fallback: Value) -> Value {
    value.borrow_ref::<Object>().ok().and_then(|o|o.get(key).cloned()).filter(|v|v.into_unit().is_err()).unwrap_or(fallback)
}

fn describe(value: Value) -> Result<String, String> {
    bounded_json(&value, 128<<10).map(|s| String::from_utf8_lossy(&s).into_owned()).map_err(|e|e.to_string())
}

impl Adapter {
    pub fn compile(file:&str, code:&str) -> Result<Self> {
        ensure!(code.len() <= crate::package::MAX_FILE, "Provider file exceeds 64 KiB");
        let mut context=Context::with_config(false)?;
        let mut m=Module::with_crate("provider")?;
        m.function("get",field).build()?;
        m.function("present", |v:Value|v.into_unit().is_err()).build()?;
        m.function("describe",describe).build()?;
        context.install(m)?;
        let mut sources=Sources::new();
        sources.insert(Source::new(file,code)?)?;
        let mut diagnostics=Diagnostics::new();
        let unit=rune::prepare(&mut sources)
            .with_context(&context)
            .with_source_loader(&mut rune::compile::NoopSourceLoader::default())
            .with_diagnostics(&mut diagnostics)
            .build();
        if diagnostics.has_error() {
            let mut out=Buffer::no_color();
            diagnostics.emit(&mut out,&sources)?;
            bail!("{}",String::from_utf8_lossy(out.as_slice()).trim().chars().take(4096).collect::<String>());
        }
        let vm=Vm::new(Arc::new(context.runtime()?),Arc::new(unit?));
        let step=vm.lookup_function(["step"]).context("Define pub fn step(state, event)")?.into_sync()?;
        let adapter=Self {step};
        let (_, actions) = adapter.step(serde_json::json!({}),serde_json::json!({"kind":"check"}))?;
        ensure!(actions.is_empty(),"A provider's check must not request operations");
        Ok(adapter)
    }

    /// One transition is a pure data operation. A failed transition yields no writes.
    pub fn step(&self,state:Json,event:Json)->Result<(Json,Vec<Json>)>{
        let state=bounded_json(&state,STATE)?;
        let event=bounded_json(&event,FRAME)?;
        let call=||->Result<_> {
            let state:Value=serde_json::from_slice(&state)?;
            let event:Value=serde_json::from_slice(&event)?;
            let out=self.step.call::<Value>((state,event)).into_result()
                .context("Provider callback failed")?;
            let result: (Json,Vec<Json>)=serde_json::from_slice(&bounded_json(&out,FRAME)?)
                .context("Return [state, operations] from step")?;
            ensure!(result.0.is_object() && result.1.len()<=1024,"Expected object state and at most 1024 operations");
            bounded_json(&result.0,STATE)?;
            Ok(result)
        };
        budget::with(1_000_000,rune::alloc::limit::with(64<<20,call)).call()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    #[test]
    fn bounded_synchronous_translation() {
        let adapter=Adapter::compile("provider.rn",r#"
        pub fn step(s,e) {
            if e.kind == "check" {return [s,[]];}
            if e.kind == "spin" { loop {} }
            if e.kind == "cycle" { s.insert("loop",s);return [s,[]]; }
            let n=provider::get(s,"n",0)+1;
            [#{ n: n },[#{kind:"delta",text:provider::get(e,"text","fallback"),id:e.id}]]
        }"#).unwrap();
        let (s,rows)=adapter.step(json!({}),json!({"id":"a","kind":"send","text":"ø"})).unwrap();
        assert_eq!(rows[0]["text"],"ø");
        assert_eq!(s["n"],1);
        let (s,rows)=adapter.step(s,json!({"id":"a","kind":"send"})).unwrap();
        assert_eq!(rows[0]["text"],"fallback");
        assert_eq!(s["n"],2);
        for kind in ["spin","cycle"] {
            assert!(adapter.step(json!({}),json!({"kind":kind})).is_err());
        }
        assert!(Adapter::compile("bad.rn","pub fn step(s,e) { [s,[#{kind:\"send\"}]] }").is_err());
    }
}
