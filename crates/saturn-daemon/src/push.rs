//! Notifications on the phones that registered: when a chat waits on an approval and when it is done.

use std::collections::{HashMap, HashSet};
use std::io::Write;
use std::os::unix::fs::OpenOptionsExt;
use std::path::PathBuf;
use std::sync::{Arc, LazyLock, Mutex, MutexGuard, Weak};
use std::time::Duration;

use p256::SecretKey;
use regex::Regex;
use saturn_base::protocol::{ChatApproval, ChatItem};
use serde::{Deserialize, Serialize};
use tokio::sync::mpsc;

use crate::core::{Core, R};
use crate::util::now;
use crate::webpush;

fn yes() -> bool {
    true
}

/// A phone's UnifiedPush registration; it registers once per paired machine.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Device {
    pub endpoint: String,
    pub p256dh: String,
    pub auth: String,
    pub name: String,
    #[serde(default = "yes")]
    pub approvals: bool,
    #[serde(default = "yes")]
    pub done: bool,
    #[serde(default)]
    pub relay: bool,
    #[serde(default = "yes")]
    pub previews: bool,
}

#[derive(Serialize, Deserialize, Default)]
struct Saved {
    key: String,
    devices: Vec<Device>,
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    Approval,
    Done,
    /// The approval was answered elsewhere, so the phone takes its notification away.
    Dismiss,
    Test,
}

/// What the phone shows. It builds the link to the session itself, from the name it paired this machine as.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Note {
    pub kind: Kind,
    pub session: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub environment: Option<String>,
    pub title: String,
    pub body: String,
}

impl Note {
    pub fn generic(&self) -> Self {
        Self {
            title: "Saturn".into(),
            body: match self.kind {
                Kind::Approval => "A chat is waiting for you.",
                Kind::Done => "A chat finished a turn.",
                Kind::Dismiss | Kind::Test => "",
            }
            .into(),
            ..self.clone()
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct Cursor {
    pub epoch: String,
    pub seq: u64,
}

#[derive(Serialize, Deserialize)]
pub struct Replay {
    pub cursor: Cursor,
    pub notes: Vec<Note>,
    // On first contact only pending approvals are replayed. A matching live
    // packet may already be queued while the Hub awaits this snapshot.
    #[serde(default)]
    pub live_only: HashSet<u64>,
}

// Never retain a command, title or response for catch-up. Each session only
// needs its most recent state, so an answered approval cannot resurface.
struct Journal {
    head: Cursor,
    recent: std::collections::VecDeque<(u64, i64, Note)>,
}
impl Journal {
    fn new() -> Self {
        Self {
            head: Cursor {
                epoch: uuid::Uuid::new_v4().to_string(),
                seq: 0,
            },
            recent: Default::default(),
        }
    }
    fn record(&mut self, note: &Note, at: i64) -> Cursor {
        self.head.seq += 1;
        self.recent.retain(|(_, _, old)| {
            old.session != note.session || old.environment != note.environment
        });
        self.recent.push_back((self.head.seq, at, note.generic()));
        if self.recent.len() > 256 {
            self.recent.pop_front();
        }
        self.head.clone()
    }
    fn replay(&self, after: Option<Cursor>, at: i64) -> Replay {
        let start = after.filter(|c| c.epoch == self.head.epoch && c.seq <= self.head.seq);
        let notes = self
            .recent
            .iter()
            .filter(|(seq, time, note)| {
                *time >= at - 86_400_000
                    && start
                        .as_ref()
                        .map_or(note.kind == Kind::Approval, |c| *seq > c.seq)
            })
            .map(|(_, _, n)| n.clone())
            .collect();
        let live_only = self
            .recent
            .iter()
            .filter(|(_, time, n)| {
                start.is_none() && *time >= at - 86_400_000 && n.kind != Kind::Approval
            })
            .map(|(seq, _, _)| *seq)
            .collect();
        Replay {
            live_only,
            cursor: self.head.clone(),
            notes,
        }
    }
}

#[derive(Debug, PartialEq)]
enum Change {
    Asked(ChatApproval),
    Done,
    Answered,
}

#[derive(Default)]
struct Seen {
    busy: bool,
    approvals: HashSet<String>,
}

pub struct Push {
    pub(crate) apple: crate::apns::Apple,
    file: PathBuf,
    key: SecretKey,
    devices: Mutex<Vec<Device>>,
    seen: Mutex<HashMap<String, Seen>>,
    journal: Mutex<Journal>,
    // Phones see this Hub and all its sources. Keep this separate from the
    // local-only relay journal so reciprocal Hubs cannot forward in circles.
    direct: Mutex<Journal>,
    live: tokio::sync::broadcast::Sender<(Cursor, Note)>,
    tx: mpsc::UnboundedSender<(String, Change)>,
    http: reqwest::Client,
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

/// A long answer is cut at a word, since a notification shows a few lines.
/// Markdown as a notification shows it: the words, without the markers around them.
fn plain(md: &str) -> String {
    static LINE: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"(?m)^\s*(?:```.*|#{1,6}\s+|>\s?|[-*+]\s+|\d+[.)]\s+)").unwrap()
    });
    static LINK: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"!?\[([^\]]*)\]\([^)]*\)").unwrap());
    let t = LINE.replace_all(md, "");
    let t = LINK.replace_all(&t, "$1");
    t.replace("**", "").replace("__", "").replace('`', "")
}

fn clip(text: &str, max: usize) -> String {
    let t = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if t.chars().count() <= max {
        return t;
    }
    let cut: String = t.chars().take(max).collect();
    let cut = cut.rsplit_once(' ').map_or(cut.as_str(), |(a, _)| a);
    format!("{}…", cut.trim_end_matches(|c: char| !c.is_alphanumeric()))
}

impl Push {
    /// The VAPID key is made on first start and kept with the devices in push.json (mode 0600).
    pub fn open(file: PathBuf, core: Weak<Core>) -> Arc<Self> {
        let saved: Saved = std::fs::read_to_string(&file)
            .ok()
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or_default();
        let fresh = webpush::key_from_b64(&saved.key).is_err();
        let key = webpush::key_from_b64(&saved.key).unwrap_or_else(|_| webpush::random_key());
        let (tx, mut rx) = mpsc::unbounded_channel::<(String, Change)>();
        let push = Arc::new(Push {
            file,
            key,
            apple: crate::apns::Apple::open(),
            devices: Mutex::new(saved.devices),
            seen: Mutex::default(),
            journal: Mutex::new(Journal::new()),
            direct: Mutex::new(Journal::new()),
            live: tokio::sync::broadcast::channel(128).0,
            tx,
            http: reqwest::Client::builder()
                .redirect(reqwest::redirect::Policy::none())
                .timeout(Duration::from_secs(20))
                .build()
                .unwrap_or_default(),
        });
        if fresh {
            push.save();
        }
        // The chat log calls in with its lock held, so the session and its last answer are read here instead.
        let me = Arc::downgrade(&push);
        tokio::spawn(async move {
            while let Some((sid, change)) = rx.recv().await {
                let (Some(c), Some(p)) = (core.upgrade(), me.upgrade()) else {
                    return;
                };
                if let Some(note) = p.note(&c, &sid, change) {
                    // Only locally produced notes enter the relay. Forwarded notes
                    // go straight to devices, even with reciprocal pairings.
                    let cursor = lock(&p.journal).record(&note, now());
                    let mut event = serde_json::to_value(&note).unwrap();
                    event["cursor"] = serde_json::json!(cursor);
                    c.emitter().emit("push.note", &event);
                    p.send_all(note).await;
                }
            }
        });
        push
    }

    pub fn missed(&self, after: Option<Cursor>) -> Replay {
        lock(&self.journal).replay(after, now())
    }

    pub fn public_key(&self) -> String {
        webpush::public_b64(&self.key)
    }

    pub fn devices(&self) -> Vec<Device> {
        lock(&self.devices).clone()
    }

    pub fn register(&self, d: Device) -> R<()> {
        if let Some(token) = d.endpoint.strip_prefix("apns:") {
            self.apple.validate(token)?;
        } else {
            webpush::encrypt(&d.p256dh, &d.auth, b"")?;
            url::Url::parse(&d.endpoint)?;
        }
        {
            let mut list = lock(&self.devices);
            list.retain(|x| x.endpoint != d.endpoint);
            list.push(d);
        }
        self.save();
        Ok(())
    }

    pub fn unregister(&self, endpoint: &str) {
        let before = lock(&self.devices).len();
        lock(&self.devices).retain(|x| x.endpoint != endpoint);
        if lock(&self.devices).len() != before {
            self.save();
        }
    }

    fn save(&self) {
        let saved = Saved {
            key: webpush::b64(&self.key.to_bytes()),
            devices: self.devices(),
        };
        let tmp = self.file.with_extension("json.tmp");
        let wrote = std::fs::OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(true)
            .mode(0o600)
            .open(&tmp)
            .and_then(|mut f| f.write_all(serde_json::to_string_pretty(&saved)?.as_bytes()))
            .and_then(|_| std::fs::rename(&tmp, &self.file));
        if let Err(e) = wrote {
            eprintln!("saturnd: could not save {}: {e}", self.file.display());
        }
    }

    /// Fed every chat.status; only a new approval, a finished turn or an approval answered elsewhere is sent.
    pub fn status(&self, sid: &str, busy: bool, approvals: &[ChatApproval]) {
        for change in self.change(sid, busy, approvals) {
            let _ = self.tx.send((sid.to_string(), change));
        }
    }

    fn change(&self, sid: &str, busy: bool, approvals: &[ChatApproval]) -> Vec<Change> {
        let mut seen = lock(&self.seen);
        let s = seen.entry(sid.to_string()).or_default();
        let mut out: Vec<Change> = approvals
            .iter()
            .filter(|a| !s.approvals.contains(&a.id))
            .map(|a| Change::Asked(a.clone()))
            .collect();
        let had = !s.approvals.is_empty();
        if s.busy && !busy {
            out.push(Change::Done);
        } else if had && approvals.is_empty() {
            out.push(Change::Answered);
        }
        s.busy = busy;
        s.approvals = approvals.iter().map(|a| a.id.clone()).collect();
        if !busy && approvals.is_empty() {
            seen.remove(sid);
        }
        out
    }

    fn note(&self, c: &Core, sid: &str, change: Change) -> Option<Note> {
        let s = c.store.session(sid)?;
        let title = if s.title.trim().is_empty() {
            "Chat".to_string()
        } else {
            s.title.clone()
        };
        let (kind, body) = match change {
            Change::Asked(a) => {
                let (t, d) = (a.title.trim(), a.detail.trim());
                // The title often already holds the command the detail repeats.
                let what = if d.is_empty() || t.contains(d) {
                    t.to_string()
                } else if t.is_empty() {
                    d.to_string()
                } else {
                    format!("{t}: {d}")
                };
                (
                    Kind::Approval,
                    clip(&format!("Waiting for you. {what}"), 180),
                )
            }
            // A delegated task reports to the chat that started it, not to the phone.
            Change::Done if s.parent_id.is_some() => return None,
            Change::Done => {
                let last = c.chat.state(&s).items.iter().rev().find_map(|it| match it {
                    ChatItem::Assistant { text, .. } if !text.trim().is_empty() => {
                        Some(text.clone())
                    }
                    _ => None,
                });
                (
                    Kind::Done,
                    clip(&plain(last.as_deref().unwrap_or("Done.")), 180),
                )
            }
            Change::Answered => (Kind::Dismiss, String::new()),
        };
        Some(Note {
            kind,
            environment: None,
            session: sid.to_string(),
            title,
            body,
        })
    }

    pub(crate) fn subscribe_phone(
        &self,
        after: Option<Cursor>,
    ) -> (Replay, tokio::sync::broadcast::Receiver<(Cursor, Note)>) {
        // Subscribe under the same lock as publication. Nothing can land
        // between the snapshot and the first live packet.
        let journal = lock(&self.direct);
        (journal.replay(after, now()), self.live.subscribe())
    }

    pub(crate) async fn send_all(&self, note: Note) {
        {
            let mut journal = lock(&self.direct);
            let cursor = journal.record(&note, now());
            let _ = self.live.send((cursor, note.clone()));
        }
        let wants = |d: &Device| {
            (note.environment.is_none() || d.relay)
                && match note.kind {
                    Kind::Approval | Kind::Dismiss => d.approvals,
                    Kind::Done => d.done || d.approvals,
                    Kind::Test => true,
                }
        };
        use futures_util::StreamExt;
        // A slow endpoint must not delay the same notification on other
        // phones. Finish this batch before processing the next change.
        let note = &note;
        futures_util::stream::iter(self.devices().into_iter().filter(wants))
            .for_each_concurrent(8, |d| async move {
                // With completion alerts disabled, still clear a pending approval.
                let clear;
                let outgoing = if note.kind == Kind::Done && !d.done {
                    clear = Note {
                        kind: Kind::Dismiss,
                        body: String::new(),
                        title: "Saturn".into(),
                        ..note.clone()
                    };
                    &clear
                } else {
                    note
                };
                if let Err(e) = self.send(&d, outgoing).await {
                    eprintln!("saturnd: push to {}: {e}", d.name);
                }
            })
            .await;
    }

    pub async fn test(&self, endpoint: &str) -> R<()> {
        let d = self
            .devices()
            .into_iter()
            .find(|d| d.endpoint == endpoint)
            .ok_or_else(|| anyhow::anyhow!("this phone is not registered for notifications"))?;
        let note = Note {
            kind: Kind::Test,
            environment: None,
            session: String::new(),
            title: "Saturn".into(),
            body: "Notifications from this machine work.".into(),
        };
        self.send(&d, &note).await
    }

    async fn send(&self, d: &Device, note: &Note) -> R<()> {
        if let Some(token) = d.endpoint.strip_prefix("apns:") {
            if !self.apple.send(&self.http, token, note).await? {
                self.unregister(&d.endpoint);
                anyhow::bail!("Apple invalidated this device registration");
            }
            return Ok(());
        }
        let redacted;
        let note = if !d.previews && note.kind != Kind::Test {
            redacted = note.generic();
            &redacted
        } else {
            note
        };
        let body = webpush::encrypt(&d.p256dh, &d.auth, &serde_json::to_vec(note)?)?;
        let urgency = if note.kind == Kind::Done {
            "normal"
        } else {
            "high"
        };
        let res = self
            .http
            .post(&d.endpoint)
            .header("TTL", "86400")
            .header("Urgency", urgency)
            .header("Content-Encoding", "aes128gcm")
            .header("Content-Type", "application/octet-stream")
            .header(
                "Authorization",
                webpush::vapid(&self.key, &d.endpoint, now() / 1000)?,
            )
            .body(body)
            .send()
            .await?;
        let status = res.status();
        // The distributor dropped the registration, for example when the app was uninstalled.
        if status.as_u16() == 404 || status.as_u16() == 410 {
            self.unregister(&d.endpoint);
            anyhow::bail!("{} is gone ({status}); removed it", d.endpoint);
        }
        if !status.is_success() {
            let text = res.text().await.unwrap_or_default();
            anyhow::bail!("the push server answered {status} {}", clip(&text, 200));
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn push() -> (tempfile::TempDir, Arc<Push>) {
        let dir = tempfile::tempdir().unwrap();
        let p = Push::open(dir.path().join("push.json"), Weak::new());
        (dir, p)
    }

    fn ask(id: &str) -> ChatApproval {
        ChatApproval {
            id: id.into(),
            title: "Bash".into(),
            detail: "cargo test".into(),
            ..Default::default()
        }
    }

    #[tokio::test]
    async fn reports_new_approvals_finished_turns_and_answers() {
        let (_d, p) = push();
        assert!(p.change("s", true, &[]).is_empty());
        assert_eq!(
            p.change("s", true, &[ask("a")]),
            vec![Change::Asked(ask("a"))]
        );
        assert!(p.change("s", true, &[ask("a")]).is_empty());
        assert_eq!(p.change("s", true, &[]), vec![Change::Answered]);
        assert_eq!(p.change("s", false, &[]), vec![Change::Done]);
        assert!(p.change("s", false, &[]).is_empty());
        // A turn that ends while it waits is done; its approval goes with it.
        p.change("t", true, &[ask("b")]);
        assert_eq!(p.change("t", false, &[]), vec![Change::Done]);
    }

    #[tokio::test]
    async fn keeps_the_key_and_devices_private_and_across_restarts() {
        let (dir, p) = push();
        let key = p.public_key();
        let sub = webpush::public_b64(&webpush::random_key());
        p.register(Device {
            endpoint: "https://ntfy.example.net/upX?up=1".into(),
            p256dh: sub.clone(),
            auth: webpush::b64(&[7u8; 16]),
            name: "Pixel".into(),
            approvals: true,
            relay: false,
            previews: true,
            done: false,
        })
        .unwrap();
        assert!(
            p.register(Device {
                endpoint: "https://x".into(),
                p256dh: "nope".into(),
                auth: "x".into(),
                name: "bad".into(),
                approvals: true,
                relay: false,
                previews: true,
                done: true,
            })
            .is_err()
        );
        let file = dir.path().join("push.json");
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(
            std::fs::metadata(&file).unwrap().permissions().mode() & 0o777,
            0o600
        );
        let again = Push::open(file, Weak::new());
        assert_eq!(again.public_key(), key);
        assert_eq!(again.devices().len(), 1);
        assert!(!again.devices()[0].done);
        again.unregister("https://ntfy.example.net/upX?up=1");
        assert!(again.devices().is_empty());
    }

    #[test]
    fn replay_is_bounded_private_and_only_returns_the_latest_state() {
        let mut j = Journal::new();
        let mut n = Note {
            session: "s".into(),
            kind: Kind::Approval,
            environment: None,
            title: "private".into(),
            body: "command".into(),
        };
        let initial = j.head.clone();
        let pending = j.record(&n, 0);
        let fresh = j.replay(None, 1);
        assert_eq!(fresh.notes, vec![n.generic()]);
        n.kind = Kind::Dismiss;
        j.record(&n, 2);
        n.kind = Kind::Done;
        j.record(&n, 3);
        assert_eq!(j.replay(Some(initial), 4).notes, vec![n.generic()]);
        assert!(j.replay(Some(pending), 86_400_004).notes.is_empty());
        assert!(j.replay(Some(j.head.clone()), 4).notes.is_empty());
        let first = j.replay(None, 4);
        assert!(first.notes.is_empty());
        assert_eq!(first.live_only, HashSet::from([3]));
        assert!(j.replay(Some(j.head.clone()), 4).live_only.is_empty());
        assert!(j.replay(None, 86_400_004).live_only.is_empty());
        assert!(j.replay(Some(Journal::new().head), 4).notes.is_empty());
        for i in 0..300 {
            n.session = i.to_string();
            j.record(&n, 5);
        }
        assert_eq!(j.recent.len(), 256);
    }

    #[tokio::test]
    async fn phone_replay_distinguishes_sources_without_relaying_them_again() {
        let (_dir, p) = push();
        let (snapshot, mut live) = p.subscribe_phone(None);
        for source in [None, Some("desk".to_string())] {
            p.send_all(Note {
                kind: Kind::Approval,
                session: "same".into(),
                environment: source.clone(),
                title: "hidden".into(),
                body: "private".into(),
            })
            .await;
            assert_eq!(live.recv().await.unwrap().1.environment, source);
        }
        let (back, _) = p.subscribe_phone(Some(snapshot.cursor));
        assert_eq!(back.notes.len(), 2);
        assert!(back.notes.iter().all(|n| n.title == "Saturn"));
        assert!(p.missed(None).notes.is_empty());
    }

    #[test]
    fn clips_at_a_word() {
        assert_eq!(clip("short", 20), "short");
        assert_eq!(
            clip("Moved the discount before VAT, and added tests", 20),
            "Moved the discount…"
        );
        assert_eq!(clip("a\n\nb", 20), "a b");
    }

    #[test]
    fn drops_markdown_markers() {
        assert_eq!(
            clip(
                &plain(
                    "## Done\nRounds to **100.00** with `round_half_up`:\n- one\n2. two\n```rust\nx\n```\nSee [the PR](https://x/1)."
                ),
                200
            ),
            "Done Rounds to 100.00 with round_half_up: one two x See the PR."
        );
    }
}
