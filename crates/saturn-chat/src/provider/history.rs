//! Store the masked Saturn timeline, never raw provider messages, process state,
//! queued inputs or approval replies. Reading this history starts no programs.
use crate::log::ChatLog;
use anyhow::{Result,ensure};
use saturn_base::protocol::{ChatItem,Session,Tone,ToolStatus};
use serde::{Deserialize,Serialize};
use std::io::Write;
use std::path::{Path,PathBuf};

#[derive(Serialize,Deserialize)]
pub(super) struct Transcript{
    agent:String,
    handoff:Option<String>,
    interrupted:bool,
    items:Vec<ChatItem>,
}

fn location(root:&Path,id:&str)->Result<PathBuf>{
    ensure!(!id.is_empty() && id.len()<=160 && id.bytes().all(|b|b.is_ascii_alphanumeric() || b"_-.".contains(&b)),"Invalid chat ID");
    Ok(root.join("providers").join(format!("{id}.json")))
}

pub(super) fn snapshot(log:&ChatLog,agent:&str,interrupted:bool)->Transcript{
    Transcript{agent:agent.to_string(),handoff:log.provider_marker().map(str::to_string),interrupted,items:log.provider_items().to_vec()}
}

pub(super) fn store(root:&Path,id:&str,record:Transcript)->Result<()> {
    let path=location(root,id)?;
    let dir=path.parent().unwrap();
    std::fs::create_dir_all(dir)?;
    ensure!(dir.symlink_metadata()?.is_dir(),"Invalid transcript directory");
    let mut tmp=tempfile::NamedTempFile::new_in(dir)?;
    serde_json::to_writer(&mut tmp,&record)?;
    tmp.flush()?;
    tmp.persist(path)?;
    Ok(())
}

pub(crate) fn load(root:&Path,s:&Session,log:&mut ChatLog) {
    let read=||->Result<Option<Transcript>> {
        let path=location(root,&s.id)?;
        let file=match std::fs::File::open(path){
            Ok(file)=>file,
            Err(e) if e.kind()==std::io::ErrorKind::NotFound=>return Ok(None),
            Err(e)=>return Err(e.into())
        };
        let row:Transcript=serde_json::from_reader(std::io::BufReader::new(file))?;
        Ok((Some(row.agent.as_str())==s.agent.as_deref() && row.handoff.as_deref()==log.provider_marker()).then_some(row))
    };
    match read(){
        Ok(Some(mut row))=>{
            for item in &mut row.items{
                if let ChatItem::Tool{status,..}=item && *status==ToolStatus::Running{
                    *status=ToolStatus::Error;
                }
            }
            log.restore_provider(row.items);
            if row.interrupted{log.notice("The last connection ended during a turn. Check the result before sending anything again.",Tone::Error);}
        }
        Ok(None)=>log.restore_provider(Vec::new()),
        Err(e)=>{
            log.restore_provider(Vec::new());
            log.notice(&format!("Could not restore the provider transcript: {e}"),Tone::Error);
        }
    }
}
