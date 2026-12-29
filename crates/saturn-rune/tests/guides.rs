//! Execute the exact entry points offered to someone trying the guides.
use anyhow::{Context as _, Result};
use saturn_rune::{Action, Context, Host, Invocation, package::Snapshot, ui};
use std::fs;

fn block<'a>(doc: &'a str, lang: &str) -> &'a str {
    doc.split_once(&format!("```{lang}\n"))
        .unwrap().1.split_once("\n```").unwrap().0
}

#[test]
fn desktop_guide_and_component_manifest_use_public_apis() -> Result<()> {
    let guide = include_str!("../../../docs/rune-layout.md");
    let layout = ui::compile(block(guide, "rust"))?;
    assert!(layout.components["composer"].content.is_some());
    assert!(layout.components["inspector"].content.is_none());
    for spec in ui::SURFACES {
        assert!(guide.contains(&format!("`{}`",spec.id)),"Undocumented component {}",spec.id);
    }
    let packages = include_str!("../../../docs/rune-packages.md");
    let manifest = block(packages,"toml");
    let example = include_str!("../../../examples/rune/extensions/status-line/ui.rn");
    let load = |manifest:&str| -> Result<ui::Layout> {
        let snapshot = Snapshot::bundled("my.status",&[
            ("plugin.toml",manifest),("ui.rn",example),
        ])?;
        ui::compile_package(&snapshot.release()?)
    };
    assert!(load(manifest)?.components.contains_key("status"));
    let (meta, _) = manifest.split_once("renderers =").context("Missing renderer")?;
    let fallback = format!("{meta}{}\n[entry]\nui=\"ui.rn\"",block(guide,"toml"));
    assert_eq!(load(&fallback)?.fallbacks,["inspector","status"]);
    Ok(())
}

#[tokio::test]
async fn migrated_greeting_and_local_shortcut_guide() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let init = dir.path().join("init.rn");
    fs::write(&init,block(include_str!("../../../docs/rune-migration.md"),"rust"))?;
    let host = Host::start(init.clone(), |_| {})?;
    let invocation = Invocation{session_id:"guide".into(),tests:vec![]};
    let greeting = host.run("user.hello".into(),None,invocation.clone()).await?;
    assert_eq!(greeting,Action::Message("Hello from my Saturn setup".into()));
    fs::write(&init,block(include_str!("../../../docs/rune.md"),"rust"))?;
    let status = host.reload().await?;
    assert_eq!(status.error,None);
    for desktop in [false,true] {
        let context = Context {suites:vec!["unit".into()],desktop,..Context::default()};
        let action = host.invoke("user.check".into(),Some(status.revision),invocation.clone(),context).await?;
        let test = Action::RunTest("unit".to_string());
        assert_eq!(action,if desktop{Action::Sequence(vec![test,Action::ShowResults])}else{test});
    }
    Ok(())
}
