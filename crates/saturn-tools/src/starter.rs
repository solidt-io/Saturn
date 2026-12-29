//! Offline scaffolding. It creates source files only. The package is still a
//! candidate until each applicable runtime reviews and installs its snapshot.
use anyhow::{Context,Result,bail,ensure};
use rustix::{fd::OwnedFd,fs::{Mode,OFlags,mkdirat,open,openat},io::Errno};
use std::{fs::File,io::Write,path::{Path,PathBuf}};

pub const KINDS:&[(&str,&str)]=&[
    ("panel","Panel"),("storage","SQL planner"),("planner","Replace Tasks"),("component","Status bar"),
    ("workflow","Workflow"),("mcp","MCP hook"),("provider","Agent provider"),
];

macro_rules! template {
    ($name:literal,$($path:literal),+) => {
        ($name, &[$(($path,include_str!(concat!("../../../examples/rune/extensions/",$name,"/",$path)))),+][..])
    };
}

pub fn files(id:&str,kind:&str)->Result<Vec<(&'static str,String)>>{
    ensure!(!id.is_empty() && id.len()<=80 && !id.contains("..")
        && id.as_bytes()[0].is_ascii_alphanumeric()
        && id.bytes().all(|c|c.is_ascii_lowercase() || c.is_ascii_digit() || b"-_.".contains(&c)),
        "Use a lowercase package ID, for example my-panel");
    // Install the manifest last. Directory discovery must never read a
    // partially written entry point or migration as an installable release.
    let (base,source)=match kind{
        "panel"=>template!("starter","ui.rn","plugin.toml"),
        "component"=>template!("status-line","ui.rn","plugin.toml"),
        "storage"=>template!("cycle-planner","migrations/001.sql","actions.rn","ui.rn","plugin.toml"),
        "planner"=>template!("shortlist","migrations/001.sql","actions.rn","ui.rn","plugin.toml"),
        "workflow"=>template!("team-lint","workflows.rn","plugin.toml"),
        "mcp"=>template!("team-summary","mcp.rn","plugin.toml"),
        "provider"=>template!("line-chat","provider.rn","plugin.toml"),
        _=>bail!("Choose panel, component, storage, planner, workflow, mcp or provider"),
    };
    Ok(source.iter().map(|(path,file)|{
        let mut code=(*file).to_owned();
        if *path=="plugin.toml"{
            code=code.replace(&format!("id = \"{base}\""),&format!("id = \"{id}\""));
            if base=="starter" || base=="cycle-planner"{
                let view=if base=="starter"{base}else{"cycles"};
                code=code.replace(&format!("views = [\"{view}\"]"),&format!("views = [\"{id}\"]"));
            }
            if let Some(name)=code.lines().find(|line|line.starts_with("name = ")){
                code=code.replacen(name,&format!("name = \"{id}\""),1);
            }
        }else if *path=="ui.rn"{
            code=code.replace("ui::panel(\"starter\", \"Starter\"",&format!("ui::panel(\"{id}\", \"{id}\""))
                .replace("ui::panel(\"cycles\", \"Cycle Planner\"",&format!("ui::panel(\"{id}\", \"{id}\""))
                .replace("ui::panel(\"tasks\", \"Shortlist\"",&format!("ui::panel(\"tasks\", \"{id}\""));
        }
        (*path,code)
    }).collect())
}

pub fn create(config:&Path,id:&str,kind:&str)->Result<PathBuf>{
    write_new(config,"extensions",id,files(id,kind)?)
}

/// A starter owns an exclusively created directory. Publish the manifest
/// after all of its entry points, using the same handles throughout.
pub(crate) fn write_new(config:&Path,folder:&str,id:&str,source:Vec<(&str,String)>)->Result<PathBuf>{
    ensure!(!id.is_empty() && id!="." && id!=".." && !id.contains('/'), "Invalid plugin directory");
    let flags=OFlags::CLOEXEC|OFlags::DIRECTORY|OFlags::NOFOLLOW|OFlags::RDONLY;
    let child=|parent:&OwnedFd,name:&str,exist_ok:bool|->Result<OwnedFd>{
        match mkdirat(parent,name,Mode::from_raw_mode(0o700)){
            Err(Errno::EXIST) if exist_ok=>{},
            Err(Errno::EXIST)=>bail!("{name} already exists. Choose a new package ID."),
            result=>result?,
        }
        Ok(openat(parent,name,flags,Mode::empty())?)
    };
    std::fs::create_dir_all(config)?;
    let parent=open(config,flags,Mode::empty())?;
    let root=child(&parent,folder,true)?;
    let dir=child(&root,id,false)?;
    for (path,code) in source {
        let sub;
        let (target,name)=if let Some((folder,name))=path.split_once('/'){
            sub=child(&dir,folder,true)?;
            (&sub,name)
        }else{(&dir,path)};
        let mut file=File::from(openat(target,name,OFlags::CREATE|OFlags::EXCL|OFlags::CLOEXEC|OFlags::WRONLY|OFlags::NOFOLLOW,Mode::from_raw_mode(0o600))
            .with_context(||format!("Creating {id}/{path}"))?);
        file.write_all(code.as_bytes())?;
        file.sync_all()?;
    }
    File::from(dir).sync_all()?;
    File::from(root).sync_all()?;
    Ok(config.join(folder).join(id))
}

#[cfg(test)]
mod tests{
    use super::*;
    #[test]
    fn only_creates_new_packages_and_rejects_bad_names()->Result<()>{
        let temp=tempfile::tempdir()?;
        for (index,(kind,_)) in KINDS.iter().enumerate(){
            let id=format!("personal.plugin-{index}");
            let dir=create(temp.path(),&id,kind)?;
            let original=std::fs::read_to_string(dir.join("plugin.toml"))?;
            assert!(original.contains(&format!("id = \"{id}\"")));
            assert!(create(temp.path(),&id,kind).is_err());
            assert_eq!(std::fs::read_to_string(dir.join("plugin.toml"))?,original);
        }
        for name in ["","..","a/other","evil\"","a..b","/other"]{assert!(create(temp.path(),name,"panel").is_err());}
        assert!(create(temp.path(),"valid","not-a-kind").is_err());
        Ok(())
    }

    #[cfg(unix)]
    #[test]
    fn a_symlink_is_not_a_source_directory()->Result<()>{
        let temp=tempfile::tempdir()?;
        let outside=tempfile::tempdir()?;
        std::os::unix::fs::symlink(outside.path(),temp.path().join("extensions"))?;
        assert!(create(temp.path(),"outside","panel").is_err());
        assert_eq!(outside.path().read_dir()?.count(),0);
        Ok(())
    }
}
