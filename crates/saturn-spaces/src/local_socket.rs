//! An optional HTTP listener for a same-user reverse proxy. The regular
//! API still authenticates every member, including Unix socket clients.
use anyhow::{Context, Result, ensure};
use axum::Router;
use std::{
    fs,
    os::unix::fs::{FileTypeExt, MetadataExt, PermissionsExt},
    path::Path,
};
use tokio::{
    net::UnixListener,
    signal::unix::{SignalKind, signal},
};

struct Binding<'a> {
    path: &'a Path,
    device: u64,
    inode: u64,
}

impl<'a> Binding<'a> {
    fn open(path: &'a Path) -> Result<(Self, UnixListener)> {
        ensure!(path.is_absolute(), "Use an absolute Unix socket path");
        let parent = path.parent().context("Specify a socket filename")?;
        let directory = fs::metadata(parent)
            .with_context(|| format!("Cannot open socket directory {}", parent.display()))?;
        ensure!(
            directory.is_dir() && directory.mode() & 0o022 == 0,
            "Use a socket directory that is not writable by other users, such as a private runtime directory"
        );
        // Never unlink an existing file or detach an already running server.
        let listener = UnixListener::bind(path)
            .with_context(|| format!("Cannot bind socket {}", path.display()))?;
        let meta = fs::symlink_metadata(path)?;
        ensure!(meta.file_type().is_socket(), "Unexpected socket path");
        let binding = Binding {
            path,
            device: meta.dev(),
            inode: meta.ino(),
        };
        fs::set_permissions(path, fs::Permissions::from_mode(0o600))?;
        Ok((binding, listener))
    }
}

impl Drop for Binding<'_> {
    fn drop(&mut self) {
        if let Ok(meta) = fs::symlink_metadata(self.path)
            && meta.file_type().is_socket()
            && (meta.dev(), meta.ino()) == (self.device, self.inode)
        {
            let _ = fs::remove_file(self.path);
        }
    }
}

pub(super) async fn serve(path: &Path, router: Router) -> Result<()> {
    let mut interrupt = signal(SignalKind::interrupt())?;
    let mut terminate = signal(SignalKind::terminate())?;
    let (_binding, listener) = Binding::open(path)?;
    eprintln!("Spaces listening at unix:{}", path.display());
    axum::serve(listener, router)
        .with_graceful_shutdown(async move {
            tokio::select! {
                _ = interrupt.recv() => {},
                _ = terminate.recv() => {},
            }
        })
        .await?;
    Ok(())
}
