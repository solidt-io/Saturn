//! An owner publishes immutable APKs locally. Only an authenticated direct
//! pairing can read the current release. No RPC writes or executes a package.
use anyhow::{Result, ensure};
use base64::{Engine, engine::general_purpose::STANDARD};
use serde::{Deserialize, Serialize};
use std::path::Path;
use tokio::io::{AsyncReadExt, AsyncSeekExt};

const CHUNK: u64 = 512 * 1024;
#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Release {
    version_code: u32,
    sha256: String,
    size: u64,
}

pub async fn latest(root: &Path) -> Result<Option<Release>> {
    let data = match tokio::fs::read(root.join("latest.json")).await {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        data => data?,
    };
    let r: Release = serde_json::from_slice(&data)?;
    ensure!(
        (1..=2100000000).contains(&r.version_code)
            && (1..=256 * 1024 * 1024).contains(&r.size)
            && r.sha256.len() == 64
            && r.sha256.bytes().all(|b| b.is_ascii_hexdigit()),
        "Invalid Android release"
    );
    Ok(Some(r))
}

pub async fn read(root: &Path, sha256: &str, offset: u64) -> Result<String> {
    let release = latest(root)
        .await?
        .ok_or_else(|| anyhow::anyhow!("No Android release"))?;
    ensure!(
        release.sha256 == sha256 && offset < release.size,
        "Android release changed or invalid offset"
    );
    let mut file = tokio::fs::File::open(root.join(format!("{}.apk", release.sha256))).await?;
    ensure!(
        file.metadata().await?.len() == release.size,
        "Incomplete Android release"
    );
    file.seek(std::io::SeekFrom::Start(offset)).await?;
    let mut buf = vec![0; CHUNK.min(release.size - offset) as usize];
    file.read_exact(&mut buf).await?;
    Ok(STANDARD.encode(buf))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[tokio::test]
    async fn only_reads_bounded_chunks_of_the_current_build() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let root = dir.path();
        assert!(latest(root).await?.is_none());
        let hash = "a".repeat(64);
        let release = Release {
            version_code: 2,
            size: CHUNK + 3,
            sha256: hash.clone(),
        };
        let manifest = root.join("latest.json");
        std::fs::write(&manifest, serde_json::to_vec(&release)?)?;
        std::fs::write(
            root.join(format!("{hash}.apk")),
            vec![1; release.size as usize],
        )?;
        assert_eq!(
            STANDARD.decode(read(root, &hash, 0).await?)?.len(),
            CHUNK as usize
        );
        assert_eq!(read(root, &hash, CHUNK).await?, "AQEB");
        assert!(read(root, &hash, release.size).await.is_err());
        assert!(read(root, "../token", 0).await.is_err());
        std::fs::write(
            &manifest,
            serde_json::to_vec(&Release {
                sha256: "b".repeat(64),
                ..release
            })?,
        )?;
        assert!(read(root, &hash, 0).await.is_err());
        Ok(())
    }
}
