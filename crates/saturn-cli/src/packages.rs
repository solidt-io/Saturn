//! Daemon packages and storage. Mutation always refers to a reviewed snapshot.
use crate::client::SaturnClient;
use anyhow::{Context, Result, bail, ensure};
use serde_json::{Value, json};
use std::io::Write;

const HELP:&str="usage: saturn package new <id> [panel|storage|planner|component|workflow|mcp|provider]
       saturn package list|inspect <id>
       saturn package install|upgrade <id> [--editable] [--workspace ID] [--reconnect ID] [--approve HASH]
       saturn package enable|disable|pin|unpin|rollback|uninstall <id> [--approve HASH]
       saturn package profile standard|minimal [--approve HASH]
       saturn package run <id> <command> [--workspace ID] [--session ID] [--args JSON] [--revision N]
       saturn package storage list|backup <store>
       saturn package storage restore <store> <backup> <revision>
       saturn package storage export <store> <format> <version>
       saturn package storage transfer <source> <target> <format> <version> [--approve HASH]
       saturn package storage delete <store> [--backup ID] [--approve HASH]";

fn request(args: &[String]) -> Result<(&'static str, Value)> {
    match args {
        [op] if op == "list" => Ok(("packages.list", json!({}))),
        [op, id] if op == "inspect" => Ok(("packages.inspect", json!({"id":id}))),
        [name, op] if name == "storage" && op == "list" => Ok(("storage.list", json!({}))),
        [name, op, id] if name == "storage" && op == "backup" => {
            Ok(("storage.backup", json!({"id":id})))
        }
        [name, op, id, backup, rev] if name == "storage" && op == "restore" => Ok((
            "storage.restore",
            json!({"id":id,"backupId":backup,"revision":rev.parse::<u64>()?}),
        )),
        [name, op, id, format, version] if name == "storage" && op == "export" => Ok((
            "storage.export",
            json!({"id":id,"format":format,"version":version.parse::<u32>()?}),
        )),
        [name, op, source, id, format, version, rest @ ..]
            if name == "storage" && op == "transfer" =>
        {
            let mut value = json!({"id":id,"sourceId":source,"format":format,"version":version.parse::<u32>()?});
            flags(&mut value, rest, &["--approve"])?;
            Ok(("storage.previewImport", value))
        }
        [name, op, id, rest @ ..] if name == "storage" && op == "delete" => {
            let mut value = json!({"id":id});
            flags(&mut value, rest, &["--backup", "--approve"])?;
            Ok(("storage.previewDelete", value))
        }
        [op, id, command, rest @ ..] if op == "run" => {
            let mut value = json!({"id":id,"command":command});
            flags(
                &mut value,
                rest,
                &["--session", "--workspace", "--args", "--revision"],
            )?;
            Ok(("packages.run", value))
        }
        [op, id, rest @ ..]
            if matches!(
                op.as_str(),
                "install"
                    | "enable"
                    | "disable"
                    | "upgrade"
                    | "rollback"
                    | "pin"
                    | "unpin"
                    | "uninstall"
                    | "profile"
            ) =>
        {
            let mut value = if op == "profile" {
                json!({"profile":id,"op":op})
            } else {
                json!({"id":id,"op":op})
            };
            flags(
                &mut value,
                rest,
                &["--workspace", "--editable", "--reconnect", "--approve"],
            )?;
            Ok((
                if value["approval"].is_string() {
                    "packages.apply"
                } else {
                    "packages.preview"
                },
                value,
            ))
        }
        _ => bail!(HELP),
    }
}

fn flags(value: &mut Value, rest: &[String], allowed: &[&str]) -> Result<()> {
    let mut args = rest.iter();
    while let Some(flag) = args.next() {
        ensure!(allowed.contains(&flag.as_str()), HELP);
        let key = match flag.as_str() {
            "--session" => "sessionId",
            "--approve" => "approval",
            "--backup" => "backupId",
            other => other.trim_start_matches("--"),
        };
        ensure!(value.get(key).is_none(), HELP);
        if key == "editable" {
            value[key] = json!(true);
            continue;
        }
        let text = args
            .next()
            .filter(|v| !v.is_empty() && !v.starts_with("--"))
            .context(HELP)?;
        value[key] = match key {
            "args" => serde_json::from_str(text)?,
            "revision" => json!(text.parse::<u64>()?),
            _ => json!(text),
        };
    }
    Ok(())
}

pub(crate) async fn command(
    args: &[String],
    client: &SaturnClient,
    out: &mut (dyn Write + Send),
) -> Result<i32> {
    let (method, mut params) = request(args)?;
    let result = if matches!(method, "storage.previewDelete" | "storage.previewImport") {
        let approval = params.as_object_mut().unwrap().remove("approval");
        let preview = client.call(method, params.clone()).await?;
        let checksum = format!(
            "{:x}",
            <sha2::Sha256 as sha2::Digest>::digest(serde_json::to_vec(&preview)?)
        );
        if let Some(approval) = approval {
            ensure!(
                approval == checksum,
                "Storage changed. Review the current deletion preview."
            );
            if method == "storage.previewDelete" {
                client
                    .call("storage.delete", json!({"confirmation":preview}))
                    .await?
            } else {
                params["confirmation"] = preview;
                client.call("storage.import", params).await?
            }
        } else {
            json!({"preview":preview,"approval":checksum})
        }
    } else {
        client.call(method, params).await?
    };
    writeln!(out, "{}", serde_json::to_string_pretty(&result)?)?;
    Ok(0)
}

#[cfg(test)]
mod tests {
    use super::*;
    fn parse(args: &str) -> Result<(&'static str, Value)> {
        request(
            &args
                .split_whitespace()
                .map(str::to_string)
                .collect::<Vec<_>>(),
        )
    }
    #[test]
    fn previews_changes_before_consent() -> Result<()> {
        assert_eq!(
            parse("install cycle-planner --workspace demo --editable")?,
            (
                "packages.preview",
                json!({"op":"install","id":"cycle-planner","workspace":"demo","editable":true})
            )
        );
        assert_eq!(parse("profile minimal --approve abcd")?.0, "packages.apply");
        assert_eq!(
            parse("storage delete xyz --backup data --approve hash")?.0,
            "storage.previewDelete"
        );
        assert_eq!(parse("run user add --args {\"x\":2}")?.1["args"]["x"], 2);
        for bad in [
            "install user --approve",
            "install user --code p",
            "run user change --args malformed",
            "disable user --approve --editable",
            "install foo --editable --editable",
        ] {
            assert!(parse(bad).is_err());
        }
        Ok(())
    }
}

pub async fn provider(args:&[String],client:&SaturnClient,out:&mut(dyn Write+Send))->Result<i32>{
    const USAGE:&str="usage: saturn provider list [--refresh] | check <id> [--cases FILE]";
    let (method,params)=match args {
        [op,rest @ ..] if op=="list" => {
            ensure!(rest.is_empty() || rest==["--refresh"],USAGE);
            ("agents.list",json!({"refresh":!rest.is_empty()}))
        }
        [op,id,rest @ ..] if op=="check" => {
            let mut request=json!({"id":id});
            match rest{
                []=>(),
                [flag,file] if flag=="--cases"=>{
                    use std::io::Read;
                    let file=std::fs::File::open(file)?;
                    ensure!(file.metadata()?.is_file(),"Expected a JSON file");
                    let mut data=Vec::new();
                    file.take(65537).read_to_end(&mut data)?;
                    ensure!(data.len()<=65536,"Provider cases exceed 64 KiB");
                    let cases:Value=serde_json::from_slice(&data)?;
                    ensure!(cases.as_array().is_some_and(|rows|!rows.is_empty()),"Expected a non-empty array of provider cases");
                    request["cases"]=cases;
                }
                _=>bail!(USAGE),
            }
            ("packages.checkProvider",request)
        }
        _=>bail!(USAGE)
    };
    let result=client.call(method,params).await?;
    writeln!(out,"{}",serde_json::to_string_pretty(&result)?)?;
    Ok(0)
}
