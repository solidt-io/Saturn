//! Compatibility bridge for the last WebKitGTK release. Only the existing
//! layout dictionary is copied, never WebKit databases, cookies or scripts.
use anyhow::{Result, ensure};
use serde_json::Value;
use std::{fs,io::Write,path::Path};

pub(super) const INIT:&str=r#"
(() => {
  let exported = null;
  const snapshot = () => {
    try {
      const current = localStorage.getItem('saturn.workspace.v1');
      if (!current || current === exported || current.length > 8388608) return;
      window.ipc.postMessage(JSON.stringify({id:0,method:'workspace.exportV1',params:JSON.parse(current)}));
      exported = current;
    } catch { /* The original localStorage is preserved for recovery. */ }
  };
  window.addEventListener('DOMContentLoaded',snapshot,{once:true});
  window.addEventListener('pagehide',snapshot);
  window.addEventListener('blur',snapshot);
})();
"#;

pub(super) fn write(state:&Path,data:Value)->Result<()> {
    let Some(rows)=data.as_object()else{anyhow::bail!("Invalid window list")};
    ensure!(rows.len()<=8192 && rows.values().all(Value::is_object),"Invalid workspace snapshot");
    let bytes=serde_json::to_vec(&data)?;
    ensure!(bytes.len()<=8*1024*1024,"Workspace snapshot exceeds 8 MiB");
    let dir=state.join("rune");
    fs::create_dir_all(&dir)?;
    ensure!(dir.symlink_metadata()?.is_dir(),"Expected a Rune state directory");
    let mut tmp=tempfile::NamedTempFile::new_in(&dir)?;
    tmp.write_all(&bytes)?;
    tmp.as_file().sync_all()?;
    tmp.persist(dir.join("workspace-v1.json"))?;
    fs::File::open(dir)?.sync_all()?;
    Ok(())
}

#[cfg(test)]
mod tests{
    use super::*;
    use serde_json::json;
    #[test]
    fn only_a_valid_old_snapshot_can_replace_the_staging_file()->Result<()>{
        let home=tempfile::tempdir()?;
        let original=json!({"one":{"panes":["main","editor"],"mode":"tabs","active":"editor"}});
        write(home.path(),original.clone())?;
        assert!(write(home.path(),json!(["bad"])).is_err());
        assert_eq!(serde_json::from_slice::<Value>(&fs::read(home.path().join("rune/workspace-v1.json"))?)?,original);
        Ok(())
    }
}
