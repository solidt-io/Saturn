//! Match a prompt to the exact suffix of saved turns. Clients use this to
//! describe a proposed rewind. A daemon always resolves it again at execution.
use crate::protocol::ChatItem;
use serde_json::Value;
use std::collections::BTreeSet;

#[derive(Debug, PartialEq, Eq, Clone)]
pub struct Range {
    pub messages: Vec<String>,
    pub paths: Vec<String>,
}

pub fn restorable(file: &Value) -> bool {
    file["path"].as_str().is_some_and(|path| !path.is_empty())
        && file["deleted"] == false
        && (file["before"].is_string() || (file["created"] == true && file.get("before").is_some_and(Value::is_null)))
        && file["after"].is_string()
}

/// Records are in chronological order. A turn may have intermediate
/// assistant messages, but only its final answer has a saved file delta.
pub fn before<'a>(
    items: &[ChatItem],
    records: impl DoubleEndedIterator<Item = &'a Value>,
    prompt: &str,
) -> Option<Range> {
    let mut records=records.rev().peekable();
    if records.peek()?["id"].as_str()? != items.last()?.id() {return None;}
    let mut paths=BTreeSet::new();
    let mut messages=Vec::new();
    let mut edits=0;
    let mut matched=false;
    for item in items.iter().rev(){
        match item {
            ChatItem::Assistant{id,..} if !matched=>{
                let record=records.next()?;
                if record["id"]!=*id{return None;}
                let changes=&record["changes"];
                let files=changes["files"].as_array()?;
                if changes["skipped"]!=0 || changes["total"].as_u64()?!=files.len() as u64 {return None;}
                edits+=files.len();
                if edits>200 || messages.len()>=200 {return None;}
                for file in files{
                    if !restorable(file){return None;}
                    paths.insert(file["path"].as_str()?.to_owned());
                }
                matched=true;
                messages.push(id.clone());
            }
            ChatItem::User{id,..}=>{
                if !matched{return None;}
                if id==prompt {
                    if paths.is_empty(){return None;}
                    messages.reverse();
                    return Some(Range{messages,paths:paths.into_iter().collect()});
                }
                matched=false;
            }
            _=>{}
        }
    }
    None
}

#[cfg(test)]
mod tests{
    use super::*;
    use serde_json::json;
    #[test]
    fn exact_suffix_and_complete_revisions_are_required(){
        let ask=|id:&str|ChatItem::User{id:id.to_owned(),text:"".into(),images:None};
        let answer=|id:&str|ChatItem::Assistant{id:id.to_owned(),text:"".into()};
        let mut items=vec![ask("one"),answer("progress"),answer("a"),ask("two"),answer("b")];
        let file=json!({"path":"doc","deleted":false,"created":true,"before":null,"after":"rev"});
        let mut turns=vec![json!({"id":"a","changes":{"files":[file],"total":1,"skipped":0}}),
            json!({"id":"b","changes":{"files":[],"total":0,"skipped":0}})];
        let range=before(&items,turns.iter(),"one").unwrap();
        assert_eq!(range.messages,["a","b"]);
        assert_eq!(range.paths,["doc"]);
        assert!(before(&items,turns.iter(),"two").is_none());
        assert!(before(&items,turns[..1].iter(),"one").is_none());
        for (key,value) in [("skipped",json!(1)),("total",json!(2)),("files",json!(null))]{
            let mut invalid=turns.clone();
            invalid[0]["changes"][key]=value;
            assert!(before(&items,invalid.iter(),"one").is_none());
        }
        let original=turns[0]["changes"]["files"][0].clone();
        for (key,value) in [("deleted",json!(true)),("after",json!(null)),("created",json!(false))]{
            turns[0]["changes"]["files"][0]=original.clone();
            turns[0]["changes"]["files"][0][key]=value;
            assert!(before(&items,turns.iter(),"one").is_none());
        }
        turns[0]["changes"]["files"][0]=original;
        items.push(ask("new"));
        assert!(before(&items,turns.iter(),"one").is_none());
    }
}
