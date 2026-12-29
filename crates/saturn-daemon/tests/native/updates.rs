//! Publish through the real owner-side tool. All writes land inside a new
//! daemon's private home. The APK fixture is inert and never installed.
use super::*;
use base64::{Engine, engine::general_purpose::STANDARD};
use sha2::{Digest, Sha256};
const CHUNK: usize = 512 * 1024;

async fn publish(d: &Daemon, source: &Path, fail: Option<&str>) -> Result<()> {
    let script = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../scripts/publish-android.py");
    let result = timeout(
        LIMIT,
        private(d.home.path(), "python3")
            .arg("-B")
            .arg(script)
            .arg(source)
            .output(),
    )
    .await
    .context("timeout running the owner-side release tool")??;
    let stderr = String::from_utf8_lossy(&result.stderr);
    match fail {
        Some(text) => assert!(
            !result.status.success() && stderr.contains(text),
            "{stderr}"
        ),
        None => assert!(result.status.success(), "{stderr}"),
    }
    Ok(())
}

async fn check(d: &Daemon, source: &Path) -> Result<Value> {
    let original = serde_json::from_slice::<Value>(&fs::read(source.join("latest.json"))?)?;
    assert_eq!(d.call("android.latest", json!({})).await?, Value::Null);
    publish(d, source, None).await?;
    publish(d, source, Some("Build number must increase")).await?;
    let manifest = d.call("android.latest", json!({})).await?;
    assert_eq!(manifest, original);
    let size = manifest["size"].as_u64().unwrap() as usize;
    let mut sha = Sha256::new();
    let mut offset = 0;
    while offset < size {
        let raw = d
            .call(
                "android.read",
                json!({"offset":offset,"sha256":manifest["sha256"]}),
            )
            .await?;
        let piece = STANDARD.decode(string(&raw))?;
        assert_eq!(piece.len(), CHUNK.min(size - offset));
        sha.update(&piece);
        offset += piece.len();
    }
    assert_eq!(offset, size);
    assert_eq!(manifest["sha256"], format!("{:x}", sha.finalize()));
    d.denied(
        "android.read",
        json!({"offset":size,"sha256":manifest["sha256"]}),
        "invalid offset",
    )
    .await?;
    Ok(manifest)
}

fn stage(source: &Path, version: u32, data: &[u8]) -> Result<Value> {
    let hash = format!("{:x}", Sha256::digest(data));
    let manifest = json!({"versionCode":version,"size":data.len(),"sha256":hash});
    fs::write(source.join("saturn.apk"), data)?;
    fs::write(source.join("latest.json"), serde_json::to_vec(&manifest)?)?;
    Ok(manifest)
}

#[tokio::test]
async fn local_release_is_monotonic_and_only_the_current_build_is_downloadable() -> Result<()> {
    let mut owner = Daemon::new("updates")
        .await
        .context("open temporary owner")?;
    let dir = tempfile::tempdir()?;
    let source = dir.path();
    let bytes = (0..CHUNK * 2 + 37)
        .map(|i| (i % 251) as u8)
        .collect::<Vec<_>>();
    stage(source, 12, &bytes)?;
    let previous = check(&owner, source).await?;
    owner.restart().await.context("restart after publishing")?;
    assert_eq!(owner.call("android.latest", json!({})).await?, previous);

    stage(source, 11, b"old payload")?;
    publish(&owner, source, Some("Build number must increase")).await?;
    stage(source, 13, b"new payload")?;
    fs::write(source.join("saturn.apk"), b"new")?;
    publish(&owner, source, Some("Incomplete package")).await?;
    fs::write(source.join("saturn.apk"), b"bad payload")?;
    publish(&owner, source, Some("Checksum mismatch")).await?;
    assert_eq!(owner.call("android.latest", json!({})).await?, previous);
    // A transfer already in progress cannot switch releases midway.
    let next = stage(source, 14, b"final payload")?;
    publish(&owner, source, None).await?;
    owner
        .denied(
            "android.read",
            json!({"offset":CHUNK,"sha256":previous["sha256"]}),
            "release changed",
        )
        .await?;
    assert_eq!(owner.call("android.latest", json!({})).await?, next);

    let hub = Daemon::new("hub").await.context("open temporary Hub")?;
    hub.hub(true).await?;
    hub.link(&owner).await?;
    for method in ["android.latest", "android.read"] {
        hub.denied(
            "hub.call",
            json!({"name":"updates","method":method,"params":{"sha256":next["sha256"],"offset":0}}),
            "unavailable",
        )
        .await?;
    }
    hub.stop().await.context("stop temporary Hub")?;
    owner.stop().await.context("stop update owner")
}

#[tokio::test]
#[ignore = "set SATURN_TEST_ANDROID_RELEASE to a directory with a staged APK and latest.json"]
async fn staged_android_release_round_trips_without_installing() -> Result<()> {
    let source = PathBuf::from(
        env::var_os("SATURN_TEST_ANDROID_RELEASE").context("missing staged release directory")?,
    );
    ensure!(
        source.is_absolute() && source.is_dir(),
        "pass an absolute release directory"
    );
    let owner = Daemon::new("staged").await?;
    let manifest = check(&owner, &source).await?;
    eprintln!(
        "Verified {} bytes of Android build {}",
        manifest["size"], manifest["versionCode"]
    );
    owner.stop().await
}
