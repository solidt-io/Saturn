use super::*;
use std::io::{Read, Write};
use std::os::unix::fs::OpenOptionsExt;

pub(super) use saturn_distribution::daemon as available;

fn read(path: &Path) -> Result<Option<Lock>> {
    let file = match fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(path)
    {
        Ok(file) => file,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e.into()),
    };
    ensure!(
        file.metadata()?.is_file(),
        "The daemon package lock is not a regular file"
    );
    let mut bytes = Vec::new();
    file.take(32 * 1024 * 1024 + 1).read_to_end(&mut bytes)?;
    ensure!(
        bytes.len() <= 32 * 1024 * 1024,
        "Package lock exceeds 32 MiB"
    );
    let lock: Lock = serde_json::from_slice(&bytes)?;
    ensure!(
        lock.api == 1 && lock.installed.len() <= package::MAX_PACKAGES,
        "Unsupported package lock"
    );
    Ok(Some(lock))
}

pub(super) fn write(path: &Path, next: &Lock) -> Result<()> {
    let parent = path.parent().unwrap();
    fs::create_dir_all(parent)?;
    ensure!(
        parent.symlink_metadata()?.is_dir(),
        "Invalid Rune state directory"
    );
    let mut tmp = tempfile::NamedTempFile::new_in(parent)?;
    let bytes = serde_json::to_vec(next)?;
    ensure!(
        bytes.len() <= 32 * 1024 * 1024,
        "Package lock exceeds 32 MiB"
    );
    tmp.write_all(&bytes)?;
    tmp.as_file().sync_all()?;
    tmp.persist(path)?;
    fs::File::open(parent)?.sync_all()?;
    Ok(())
}

#[derive(Deserialize, Default)]
#[serde(default, deny_unknown_fields)]
struct Initial {
    profile: Profile,
    disable: Vec<String>,
}

pub(super) fn load(path: &Path, config: &Path, storage: &storage::Service) -> Result<State> {
    let pending = path.with_extension("pending");
    if let Some(draft) = read(&pending)? {
        let saved = read(path)?.context("Missing prior package lock")?;
        ensure!(
            draft.machine == saved.machine && draft.revision == saved.revision + 1,
            "Stale package journal"
        );
        let before = Generation::build(&saved)?;
        let after = Generation::build(&draft)?;
        storage.transition(&saved, &before, &draft, &after)?;
        fs::rename(&pending, path)?;
    }
    storage.recover()?;
    let saved = read(path)?;
    let mut lock = if let Some(lock) = &saved {
        lock.clone()
    } else {
        let init = match fs::read_to_string(config.join("profiles/daemon.toml")) {
            Ok(text) => toml::from_str::<Initial>(&text)?,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Initial::default(),
            Err(e) => return Err(e.into()),
        };
        let mut lock = Lock::fresh(init.profile);
        lock.choices
            .extend(init.disable.into_iter().map(|id| (id, false)));
        lock
    };

    let mut problems = BTreeMap::new();
    for release in available()? {
        let id = release.id.clone();
        let Some(existing) = lock.installed.get_mut(&id) else {
            // Distribution membership never grants native program execution.
            if release.release()?.manifest.provider.is_some(){
                lock.choices.insert(id.clone(),false);
            }
            lock.installed.insert(
                id.clone(),
                Install {
                    executable:None,
                    identity: format!("distribution:{id}"),
                    stamp: None,
                    release,
                    previous: None,
                    pinned: false,
                    editable: false,
                    workspaces: Default::default(),
                },
            );
            continue;
        };
        if existing.pinned || existing.release == release || existing.stamp.is_some() {
            continue;
        }
        let old = existing.release.release()?;
        let new = release.release()?;
        if new.manifest.provider.is_some() || old.manifest.provider.is_some() || new.manifest.grants.iter().any(|g| !old.manifest.can(g))
            || new.manifest.databases != old.manifest.databases
        {
            problems.insert(id, "Review new grants or migrations before updating".to_owned());
            continue;
        }
        existing.previous = Some(std::mem::replace(&mut existing.release, release));
    }
    let generation = match Generation::build(&lock) {
        Ok(generation) => generation,
        Err(e) => {
            let Some(saved) = saved else { return Err(e) };
            return Ok(State {
                generation: Arc::new(Generation::build(&saved)?),
                lock: saved,
                error: Some(format!("Distribution update: {e:#}")),
                problems,
            });
        }
    };
    if saved.as_ref() != Some(&lock) {
        if saved.is_some() {
            lock.revision += 1;
        }
        write(path, &lock)?;
    }
    Ok(State {
        lock,
        generation: Arc::new(generation),
        problems,
        error: None,
    })
}
