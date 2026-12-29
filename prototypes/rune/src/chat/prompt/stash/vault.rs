//! Each saved draft is an immutable file. Prepare large reads and writes on
//! the worker. Only publish the small index after rechecking the live draft.
//! A second Saturn window cannot silently replace a newer index.
use crate::chat::{attachments::Attachment,pictures::codec};
use anyhow::{Context,Result,bail,ensure};
use rustix::fs::{open,Mode,OFlags};
use saturn_rune::package::{digest,FileLock};
use serde::{Deserialize,Serialize};
use sha2::{Digest,Sha256};
use std::{
    fs::{self,File},
    io::{self,Read,Write},
    path::{Path,PathBuf},
    sync::Arc,
};
use tempfile::{NamedTempFile,TempDir};
use uuid::Uuid;

const MAX_TEXT:usize=512*1024;
const MAX_FILES:u64=1<<30;
const MAX_ENTRIES:usize=100;
const MAX_INDEX:u64=2<<20;

#[derive(Clone,Default)]
pub(super) struct Prompt {
    pub text:String,
    pub items:Vec<Attachment>,
}

impl Prompt{
    pub fn empty(&self)->bool{self.text.trim().is_empty() && self.items.is_empty()}
    pub fn same(&self,other:&Self)->bool{
        self.text==other.text && crate::chat::attachments::same(&self.items,&other.items)
    }
}

#[derive(Clone,Debug,Serialize,Deserialize)]
#[serde(deny_unknown_fields)]
struct Part {
    name:String,
    size:u64,
}

#[derive(Clone,Debug,Serialize,Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Entry {
    pub id:String,
    pub title:String,
    text_len:usize,
    parts:Vec<Part>,
    checksum:String,
}

impl Entry {
    pub fn names(&self)->impl ExactSizeIterator<Item=&str> {
        self.parts.iter().map(|p|p.name.as_str())
    }
    fn valid(&self)->bool{
        self.id.len()==32 && self.id.bytes().all(|c|c.is_ascii_hexdigit()) &&
            self.checksum.len()==64 && self.checksum.bytes().all(|c|c.is_ascii_hexdigit()) &&
            self.title.len()<=1024 && self.text_len<=MAX_TEXT && self.parts.len()<=10 &&
            self.parts.iter().all(|p|!p.name.is_empty() && p.name.len()<=1024 &&
              !p.name.contains(['/', '\\', '\0']) && !matches!(p.name.as_str(),"."|"..") &&
              p.size<=MAX_FILES) && self.parts.iter().map(|p|p.size).sum::<u64>()<=MAX_FILES
    }
    fn check(&self,mut sha:Sha256)->Result<String>{
        // Include boundaries and filenames. A damaged index cannot relabel a
        // document, attach another part or shorten the prompt undetected.
        sha.update(serde_json::to_vec(&(&self.id,&self.title,self.text_len,&self.parts))?);
        Ok(format!("{:x}",sha.finalize()))
    }
}

#[derive(Clone)]
pub(super) struct Vault {
    root:PathBuf,
    demo:Option<Arc<TempDir>>,
}

#[derive(Clone)]
pub(super) struct Snapshot {
    vault:Vault,
    revision:String,
    pub entries:Vec<Entry>,
}

#[derive(Serialize,Deserialize)]
#[serde(deny_unknown_fields)]
struct Index{version:u32,entries:Vec<Entry>}

pub(super) struct Prepared {
    next:Snapshot,
    expected:String,
    index:NamedTempFile,
    addition:Option<(NamedTempFile,PathBuf)>,
    retired:Vec<PathBuf>,
    pub restored:Option<Prompt>,
}

fn private_dir(dir:&Path)->Result<()> {
    let mut builder=fs::DirBuilder::new();
    #[cfg(unix)] { use std::os::unix::fs::DirBuilderExt; builder.mode(0o700); }
    if let Err(e)=builder.create(dir) && e.kind()!=io::ErrorKind::AlreadyExists{return Err(e.into());}
    let meta=dir.symlink_metadata()?;
    ensure!(meta.is_dir(),"Expected a plain prompt directory");
    #[cfg(unix)] {
        use std::os::unix::fs::MetadataExt;
        ensure!(meta.uid()==rustix::process::geteuid().as_raw() && meta.mode() & 0o077==0,
            "The prompt directory must be private to your user");
    }
    Ok(())
}

fn open_regular(path:&Path)->io::Result<File>{
    let file=File::from(open(path,OFlags::RDONLY|OFlags::CLOEXEC|OFlags::NOFOLLOW|OFlags::NONBLOCK,Mode::empty())?);
    if !file.metadata()?.is_file(){return Err(io::Error::other("Expected a regular prompt file"));}
    Ok(file)
}

impl Vault{
    pub fn new(state:&Path,profile:Option<&str>,demo:Option<Arc<TempDir>>)->Self{
        let dir=demo.as_ref().map_or(state,|p|p.path());
        let key=digest(profile.map_or_else(||"personal".to_owned(),|p|format!("profile:{p}")));
        Self{root:dir.join("rune/prompt-stash").join(key),demo}
    }

    fn index(&self)->PathBuf{self.root.join("index.json")}
    fn object(&self,id:&str)->PathBuf{self.root.join(format!("prompt-{id}"))}

    fn read_index(&self)->Result<Vec<u8>>{
        let mut bytes=Vec::new();
        match open_regular(&self.index()){
            Ok(file)=>{file.take(MAX_INDEX+1).read_to_end(&mut bytes)?;ensure!(!bytes.is_empty() && bytes.len() as u64<=MAX_INDEX,"Prompt index is empty or too large");}
            Err(e) if e.kind()==io::ErrorKind::NotFound=>(),
            Err(e)=>return Err(e.into()),
        }
        Ok(bytes)
    }

    pub fn load(self)->Result<Snapshot>{
        let base=self.root.parent().unwrap();
        let rune=base.parent().unwrap();
        fs::create_dir_all(rune)?;
        ensure!(rune.symlink_metadata()?.is_dir(),"Expected a plain Rune state directory");
        private_dir(base)?;
        private_dir(&self.root)?;
        let _lock=FileLock::for_profile(&self.index())?;
        let bytes=self.read_index()?;
        let entries=if bytes.is_empty(){vec![]}else{
            let data:Index=serde_json::from_slice(&bytes).context("Unreadable saved prompt index")?;
            let mut ids=std::collections::BTreeSet::new();
            ensure!(data.version==1 && data.entries.len()<=MAX_ENTRIES &&
                data.entries.iter().all(|e|e.valid() && ids.insert(e.id.clone())),"Invalid saved prompt index");
            data.entries
        };
        Ok(Snapshot{vault:self,revision:digest(bytes),entries})
    }

    fn pack(&self,prompt:&Prompt)->Result<(Entry,NamedTempFile)>{
        ensure!(prompt.items.len()<=10,"Save up to ten attachments per draft");
        ensure!(prompt.text.len()<=MAX_TEXT,"Save up to 512 KiB of prompt text at a time");
        let mut temp=NamedTempFile::new_in(&self.root)?;
        temp.write_all(prompt.text.as_bytes())?;
        let mut sha=Sha256::new();
        sha.update(prompt.text.as_bytes());
        let mut parts=Vec::new();
        let mut left=MAX_FILES;
        for item in &prompt.items{
            let mut name=item.name();
            if item.is_image() && !codec::picture(Path::new(&name)){name.push_str(".png");}
            let size=match item{
                Attachment::Png{bytes,..}=>{
                    ensure!(bytes.len() as u64<=left && bytes.len()<=codec::MAX_SOURCE,"Image is too large to save");
                    temp.write_all(bytes)?;
                    sha.update(bytes);
                    bytes.len() as u64
                }
                _=>{
                    if self.demo.is_some() && matches!(item,Attachment::File(_)){bail!("Open a connected workspace to save local files");}
                    let path=item.path().context("Missing attachment")?;
                    let (mut file,size)=codec::open(path).map_err(|e|anyhow::anyhow!("{name} · {e}"))?;
                    ensure!(size<=left,"Save up to 1 GiB of files at a time");
                    ensure!(!item.is_image() || size<=codec::MAX_SOURCE as u64,"{name} exceeds 32 MiB");
                    let before=file.metadata()?.modified().ok();
                    transfer(&mut file,&mut temp,size,&mut sha).with_context(||format!("Could not save {name}"))?;
                    let after=file.metadata()?;
                    ensure!(after.len()==size && before==after.modified().ok(),"The file {name} changed while saving");
                    size
                }
            };
            left-=size;
            parts.push(Part{name,size});
        }
        let title=prompt.text.trim().chars().take(200).collect::<String>().split_whitespace().collect::<Vec<_>>().join(" ");
        let mut entry=Entry{id:Uuid::new_v4().simple().to_string(),title,text_len:prompt.text.len(),parts,checksum:String::new()};
        entry.checksum=entry.check(sha)?;
        ensure!(entry.valid(),"One of the attachments has an invalid name or size");
        temp.as_file().sync_all()?;
        Ok((entry,temp))
    }

    fn unpack(&self,entry:&Entry)->Result<Prompt>{
        ensure!(entry.valid(),"Invalid saved prompt");
        let mut file=open_regular(&self.object(&entry.id)).context("Saved prompt is unavailable on this device")?;
        let mut text=vec![0;entry.text_len];
        file.read_exact(&mut text)?;
        let mut sha=Sha256::new();
        sha.update(&text);
        let mut items=Vec::new();
        for part in &entry.parts{
            let mut copy=tempfile::Builder::new().prefix(".draft-").tempfile_in(&self.root)?;
            transfer(&mut file,&mut copy,part.size,&mut sha)?;
            items.push(Attachment::Saved{name:part.name.clone(),file:Arc::new(copy.into_temp_path())});
        }
        ensure!(file.read(&mut [0])?==0 && entry.check(sha)?==entry.checksum,"The saved prompt or its attachments have changed");
        Ok(Prompt{text:String::from_utf8(text)?,items})
    }
}

fn transfer(r:&mut impl Read,w:&mut impl Write,mut len:u64,sha:&mut Sha256)->Result<()>{
    let mut block=vec![0;256*1024];
    while len>0{
        let n=len.min(block.len() as u64) as usize;
        r.read_exact(&mut block[..n])?;
        w.write_all(&block[..n])?;
        sha.update(&block[..n]);
        len-=n as u64;
    }
    Ok(())
}

impl Snapshot {
    pub fn prepare(mut self,id:Option<&str>,draft:Option<Prompt>)->Result<Prepared>{
        let vault=&self.vault;
        let mut restored=None;
        let mut retired=Vec::new();
        if let Some(id)=id{
            let index=self.entries.iter().position(|row|row.id==id).context("Saved prompt has already changed")?;
            let entry=self.entries.remove(index);
            if draft.is_some(){restored=Some(vault.unpack(&entry)?);}
            retired.push(vault.object(&entry.id));
        }
        let mut addition=None;
        if let Some(draft)=draft.filter(|p|!p.empty()){
            // A repeated text-only draft moves to the top without taking a
            // second slot. Never deduplicate on just a truncated preview.
            if draft.items.is_empty(){
                let old=self.entries.iter().position(|e|e.parts.is_empty() && e.text_len==draft.text.len()
                    && e.check(Sha256::new_with_prefix(draft.text.as_bytes())).is_ok_and(|hash|hash==e.checksum));
                if let Some(index)=old{let old=self.entries.remove(index);retired.push(vault.object(&old.id));}
            }
            ensure!(self.entries.len()<MAX_ENTRIES,"Delete a saved prompt before adding another");
            let (entry,file)=vault.pack(&draft)?;
            addition=Some((file,vault.object(&entry.id)));
            self.entries.insert(0,entry);
        }else{ensure!(id.is_some(),"Write a prompt or attach a file first");}
        let mut index=NamedTempFile::new_in(&vault.root)?;
        let data=serde_json::to_vec(&Index{version:1,entries:self.entries.clone()})?;
        ensure!(data.len() as u64<=MAX_INDEX,"Too many saved filenames");
        index.write_all(&data)?;
        index.as_file().sync_all()?;
        let expected=std::mem::replace(&mut self.revision,digest(data));
        Ok(Prepared{expected,restored,index,addition,retired,next:self})
    }
}

impl Prepared {
    // All bytes are already written. Closing the sheet or changing the draft
    // drops preparation without touching the old entry, even mid-copy.
    pub fn commit(self)->Result<(Snapshot,Option<Prompt>)>{
        let vault=&self.next.vault;
        let _lock=FileLock::for_profile(&vault.index())?;
        ensure!(digest(vault.read_index()?)==self.expected,"Another window changed the prompt stash. Reload it and try again");
        let new_path=if let Some((file,path))=self.addition{
            file.persist_noclobber(&path)?;
            Some(path)
        }else{None};
        if let Err(e)=self.index.persist(vault.index()){
            if let Some(path)=new_path{let _=fs::remove_file(path);}
            return Err(e.into());
        }
        for path in self.retired{let _=fs::remove_file(path);}
        Ok((self.next,self.restored))
    }
}

#[cfg(test)]
mod tests{
    use super::*;
    fn prompt(value:&str)->Prompt{Prompt{text:value.into(),..Default::default()}}
    fn save(snapshot:Snapshot,prompt:Prompt)->Result<Snapshot>{
        Ok(snapshot.prepare(None,Some(prompt))?.commit()?.0)
    }
    #[test]
    fn exact_text_and_original_files_survive_reopen_and_pending_uploads()->Result<()>{
        let dir=tempfile::tempdir()?;
        let vault=Vault::new(dir.path(),None,None);
        let source=dir.path().join("notes 🪐.txt");
        let body=vec![42u8;800_000];
        fs::write(&source,&body)?;
        let text="\n\tændring 👋\n  ";
        let mut original=prompt(text);
        original.items.push(Attachment::File(source.clone()));
        original.items.push(Attachment::Png{name:"Pasted image.png".into(),bytes:Arc::from(&[4,5,6][..])});
        let first=save(vault.clone().load()?,original)?;
        let id=&first.entries[0].id;
        assert!(Vault::new(dir.path(),Some("personal"),None).load()?.entries.is_empty());
        fs::remove_file(source)?;
        let mut load=vault.clone().load()?.prepare(Some(id),Some(prompt("swap")))?;
        assert!(vault.object(id).exists());
        let img=load.restored.as_mut().unwrap().items.pop().unwrap();
        assert!(img.is_image());
        assert_eq!(fs::read(img.path().unwrap())?,[4,5,6]);
        let (next,old)=load.commit()?;
        assert!(!vault.object(id).exists());
        assert_eq!(next.entries.len(),1);
        assert_eq!(next.entries[0].title,"swap");
        let old=old.unwrap();
        assert_eq!(old.text,text);
        let copy=old.items[0].clone();
        assert_eq!(copy.name(),"notes 🪐.txt");
        let path=copy.path().unwrap().to_path_buf();
        drop(old);
        assert_eq!(fs::read(&path)?,body);
        drop(copy);
        assert!(!path.exists());
        Ok(())
    }

    #[test]
    fn failed_cancelled_corrupt_and_concurrent_swaps_leave_the_visible_entry_intact()->Result<()>{
        let dir=tempfile::tempdir()?;
        let vault=Vault::new(dir.path(),None,None);
        let first=save(vault.clone().load()?,prompt("first"))?;
        let id=&first.entries[0].id;
        let mut bad=prompt("second");
        bad.items.push(Attachment::File(dir.path().join("gone")));
        assert!(first.clone().prepare(Some(id),Some(bad)).is_err());
        let cancel=first.clone().prepare(Some(id),Some(prompt("cancel")))?;
        drop(cancel);
        let stale=first.clone().prepare(Some(id),Some(prompt("lost")))?;
        let later=save(vault.clone().load()?,prompt("later"))?;
        assert!(stale.commit().is_err());
        let mut current=vault.clone().load()?;
        assert_eq!(current.entries.len(),2);
        assert_eq!(current.entries[1].id,*id);
        assert!(current.clone().prepare(Some(&later.entries[0].id),None)?.commit()?.1.is_none());
        let path=vault.object(id);
        fs::write(&path,"other")?;
        current=vault.clone().load()?;
        assert!(current.clone().prepare(Some(id),Some(prompt("kept"))).is_err());
        assert_eq!(vault.clone().load()?.entries[0].id,*id);
        assert!(current.prepare(Some(id),None)?.commit()?.0.entries.is_empty());
        assert!(!path.exists());
        Ok(())
    }

    #[test]
    fn deduplicate_complete_text_and_allow_exchange_when_full()->Result<()>{
        let dir=tempfile::tempdir()?;
        let vault=Vault::new(dir.path(),None,None);
        let a="x".repeat(220);
        let b=format!("{a}b");
        let mut page=save(vault.clone().load()?,prompt(&a))?;
        page=save(page,prompt(&b))?;
        page=save(page,prompt(&a))?;
        assert_eq!(page.entries.len(),2);
        for i in 2..MAX_ENTRIES{page=save(page,prompt(&format!("row {i}")))?;}
        assert!(page.clone().prepare(None,Some(prompt("over limit"))).is_err());
        let id=page.entries[0].id.clone();
        let (new,previous)=page.prepare(Some(&id),Some(prompt("other")))?.commit()?;
        assert_eq!(new.entries.len(),100);
        assert_eq!(previous.unwrap().text,"row 99");
        assert!(new.prepare(None,Some(prompt(&"x".repeat(MAX_TEXT+1)))).is_err());
        Ok(())
    }

    #[cfg(unix)]
    #[test]
    fn private_files_and_no_follow_for_local_records()->Result<()>{
        use std::os::unix::fs::{symlink,MetadataExt};
        let dir=tempfile::tempdir()?;
        let vault=Vault::new(dir.path(),None,None);
        let first=save(vault.clone().load()?,prompt("saved"))?;
        let id=first.entries[0].id.clone();
        for path in [vault.root.clone(),vault.index(),vault.object(&id)]{
            assert_eq!(path.metadata()?.mode() & 0o077,0);
        }
        let other=dir.path().join("other");
        fs::write(&other,"saved")?;
        fs::remove_file(vault.object(&id))?;
        symlink(&other,vault.object(&id))?;
        assert!(first.prepare(Some(&id),Some(Prompt::default())).is_err());
        fs::remove_file(vault.index())?;
        symlink(&other,vault.index())?;
        assert!(vault.load().is_err());
        assert_eq!(fs::read_to_string(other)?,"saved");
        Ok(())
    }
}
