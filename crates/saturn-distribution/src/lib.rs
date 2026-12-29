//! Shipped package sources. This crate has no activation, privilege or
//! provider logic. Both hosts consume the same ordinary package snapshots.
include!(concat!(env!("OUT_DIR"), "/bundles.rs"));

#[cfg(test)]
mod tests {
    #[cfg(any(feature="desktop",feature="daemon"))]
    fn verify(snapshots:Vec<saturn_rune::package::Snapshot>,desktop:bool)->anyhow::Result<()>{
        use saturn_rune::package::{Directory,resolve};
        use std::path::Path;
        let root=Path::new(env!("CARGO_MANIFEST_DIR")).join("../../packages/rune");
        let mut releases=Vec::new();
        for snapshot in snapshots {
            let release=snapshot.release()?;
            let dir=Directory::open(&root,&release.manifest.id)?;
            assert_eq!(dir.snapshot()?,snapshot);
            if desktop{
                let m=&release.manifest;
                assert!(m.entry.ui.is_some() || m.entry.editor.is_some());
                if m.entry.ui.is_some(){saturn_rune::ui::compile_package(&release)?;}
            }
            releases.push(release);
        }
        let resolution=resolve(releases.iter().map(|r|&r.manifest))?;
        assert_eq!(resolution.active.len(),releases.len());
        Ok(())
    }

    #[cfg(feature="daemon")]
    #[test]
    fn daemon_sources_match_an_independent_installation()->anyhow::Result<()>{
        verify(super::daemon()?,false)
    }

    #[cfg(feature="desktop")]
    #[test]
    fn desktop_sources_match_an_independent_installation()->anyhow::Result<()>{
        verify(super::desktop()?,true)
    }
}
