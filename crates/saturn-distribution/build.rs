//! Embed only the files declared by the distribution and each selected
//! package. Never walk the user's extensions directory or compile Rune here.
use std::{
    collections::BTreeSet,
    env, fs,
    fmt::Write,
    path::{Component, Path, PathBuf},
};
use toml::Value;

const ROOT: &str = "../../packages/rune";

fn read(path:&Path)->Value{
    println!("cargo:rerun-if-changed={}",path.display());
    let source=fs::read_to_string(path).unwrap_or_else(|e|panic!("{}: {e}",path.display()));
    toml::from_str(&source).unwrap_or_else(|e|panic!("{}: {e}",path.display()))
}

fn check_path(path:&Path){
    // Refuse absolute paths, '..' and links, including parent links.
    let mut at=PathBuf::from(ROOT);
    for part in path.components(){
        let Component::Normal(part)=part else{panic!("Invalid package path {path:?}")};
        at.push(part);
        let meta=at.symlink_metadata().unwrap_or_else(|e|panic!("{}: {e}",at.display()));
        assert!(!meta.is_symlink(),"Unexpected link in {}",at.display());
    }
    assert!(at.is_file(),"Expected a regular file at {}",at.display());
}

fn files(id:&str)->BTreeSet<String>{
    assert!(!id.is_empty() && id.bytes().all(|c|c.is_ascii_alphanumeric() || b"-._".contains(&c)) && !id.contains(".."));
    let path=Path::new(id).join("plugin.toml");
    check_path(&path);
    let meta=read(&Path::new(ROOT).join(path));
    assert_eq!(meta["id"].as_str(),Some(id),"Package ID at {id}");
    let mut names=BTreeSet::from(["plugin.toml".to_owned()]);
    if let Some(entries)=meta.get("entry") {
        for entry in entries.as_table().expect("expected an entry table").values() {
            names.insert(entry.as_str().expect("expected a file name").to_owned());
        }
    }
    if let Some(dbs)=meta.get("databases") {
        for db in dbs.as_array().expect("expected database declarations"){
            for path in db["migrations"].as_array().expect("expected migration paths"){
                names.insert(path.as_str().expect("expected a migration file").to_owned());
            }
        }
    }
    names
}

fn main(){
    let config=read(&Path::new(ROOT).join("distribution.toml"));
    let mut code=String::new();
    for host in ["daemon","desktop"]{
        let feature=host.to_ascii_uppercase();
        if env::var_os(format!("CARGO_FEATURE_{feature}")).is_none(){continue;}
        writeln!(code,"pub fn {host}() -> anyhow::Result<Vec<saturn_rune::package::Snapshot>> {{ Ok(vec![").unwrap();
        let mut ids=BTreeSet::new();
        for entry in config[host].as_array().expect("expected a list of packages"){
            let id=entry.as_str().expect("expected an ID");
            assert!(ids.insert(id),"Duplicate {host} package {id}");
            writeln!(code,"saturn_rune::package::Snapshot::bundled({id:?}, &[").unwrap();
            for name in files(id){
                assert!(name=="plugin.toml" || name.ends_with(".rn") || name.ends_with(".sql"));
                check_path(&Path::new(id).join(&name));
                let path=format!("/{ROOT}/{id}/{name}");
                writeln!(code,"({name:?}, include_str!(concat!(env!(\"CARGO_MANIFEST_DIR\"), {path:?}))),").unwrap();
                println!("cargo:rerun-if-changed={ROOT}/{id}/{name}");
            }
            writeln!(code,"])? ,").unwrap();
        }
        writeln!(code,"]) }}").unwrap();
    }
    fs::write(PathBuf::from(env::var_os("OUT_DIR").unwrap()).join("bundles.rs"),code).unwrap();
}
