//! Only window-local reading positions. A fresh chat reusing an old ID, or
//! the same name on another server, cannot resolve the same target digest.
use super::{BTreeMap, Deserialize, Path, Result, Serialize, ensure, read, write};

const LIMIT: usize = 512;
const MAX_OFFSET: f32 = 1_000_000_000.;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Position {
    pub(crate) offset: f32,
    /// Digest of the first visible virtual row, and its viewport-relative
    /// start. Short timelines have exact dimensions and use offset alone.
    pub(crate) anchor: Option<(String, f32)>,
}

fn digest(s: &str) -> bool {
    s.len() == 64 && s.bytes().all(|c| c.is_ascii_hexdigit())
}

impl Position {
    fn valid(&self) -> bool {
        (0.0..=MAX_OFFSET).contains(&self.offset)
            && self
                .anchor
                .as_ref()
                .is_none_or(|(row, top)| digest(row) && top.abs() <= MAX_OFFSET)
    }
}

pub(super) type Change = (String, Option<Position>);

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Store {
    version: u8,
    entries: BTreeMap<String, (u64, Position)>,
    sequence: u64,
}

impl Default for Store {
    fn default() -> Self {
        Self {
            version: 1,
            entries: BTreeMap::new(),
            sequence: 0,
        }
    }
}

impl Store {
    pub(super) fn load(path: &Path) -> Result<Self> {
        let Some(bytes) = read(path)? else {
            return Ok(Self::default());
        };
        let store: Self = serde_json::from_slice(&bytes)?;
        ensure!(
            store.version == 1
                && store.entries.len() <= LIMIT
                && store.entries.iter().all(|(key, (stamp, pos))| digest(key)
                    && pos.valid()
                    && *stamp <= store.sequence),
            "Invalid reading positions"
        );
        Ok(store)
    }

    pub(super) fn write(&self, path: &Path) -> Result<()> {
        write(path, &serde_json::to_vec(self)?)
    }

    pub(super) fn get(&self, key: &str) -> Option<&Position> {
        self.entries.get(key).map(|(_, pos)| pos)
    }

    pub(super) fn apply(&mut self, change: &Change) -> bool {
        let (key, pos) = change;
        if !digest(key) || self.get(key) == pos.as_ref() {
            return false;
        }
        let Some(pos) = pos else {
            return self.entries.remove(key).is_some();
        };
        if !pos.valid() {
            return false;
        }
        self.sequence = self.sequence.saturating_add(1);
        self.entries
            .insert(key.clone(), (self.sequence, pos.clone()));
        if self.entries.len() > LIMIT
            && let Some(drop) = self
                .entries
                .iter()
                .min_by_key(|(_, entry)| entry.0)
                .map(|(key, _)| key.clone())
        {
            self.entries.remove(&drop);
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::view::book::Book;
    fn key(i: usize) -> String {
        format!("{i:064x}")
    }
    fn pos() -> Position {
        Position {
            offset: 300.,
            anchor: Some((key(6), -1.5)),
        }
    }
    #[test]
    fn bounded_and_rejects_non_digests_and_invalid_dimensions() {
        let mut store = Store::default();
        for i in 0..=LIMIT {
            assert!(store.apply(&(key(i), Some(pos()))));
        }
        assert_eq!(store.entries.len(), LIMIT);
        assert!(store.get(&key(0)).is_none());
        assert!(!store.apply(&(key(1), Some(pos()))));
        assert!(!store.apply(&(String::from("history"), Some(pos()))));
        assert!(!store.apply(&(
            key(3),
            Some(Position {
                offset: f32::NAN,
                anchor: None
            })
        )));
        assert!(!store.apply(&(
            key(3),
            Some(Position {
                offset: 5.,
                anchor: Some(("user text".into(), 2.))
            })
        )));
        assert!(store.apply(&(key(3), None)));
    }
    #[test]
    fn main_window_lease_protects_write_and_delete_across_reopen() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let open = |profile: &str, name: &str| Book::open(temp.path(), profile, Some(name));
        let mut book = open("default", "main")?;
        book.save_position((key(4), Some(pos())));
        drop(book);
        assert_eq!(open("default", "other")?.position(&key(4)), None);
        assert_eq!(open("other", "main")?.position(&key(4)), None);
        let mut book = open("default", "main")?;
        assert_eq!(book.position(&key(4)), Some(&pos()));
        book.save_position((key(4), None));
        drop(book);
        assert_eq!(open("default", "main")?.position(&key(4)), None);
        Ok(())
    }
    #[test]
    fn corrupt_history_keeps_layout_and_drafts_writable_and_does_not_destroy_the_original()
    -> Result<()> {
        let temp = tempfile::tempdir()?;
        let open = || Book::open(temp.path(), "default", Some("main"));
        drop(open()?);
        let file = std::fs::read_dir(temp.path().join("rune/workspaces"))?
            .next()
            .unwrap()?
            .path()
            .with_extension("positions.json");
        std::fs::write(&file, b"broken")?;
        let mut book = open()?;
        assert!(book.error().is_some());
        book.save_position((key(1), Some(pos())));
        assert_eq!(book.position(&key(1)), Some(&pos()));
        drop(book);
        assert_eq!(std::fs::read(file)?, b"broken");
        Ok(())
    }
}
