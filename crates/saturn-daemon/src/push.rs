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
}

#[derive(Serialize, Deserialize, Default)]
struct Saved {
    key: String,
    devices: Vec<Device>,
}

#[derive(Serialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    Approval,
    Done,
    /// The approval was answered elsewhere, so the phone takes its notification away.
    Dismiss,
    Test,
}

/// What the phone shows. It builds the link to the session itself, from the name it paired this machine as.
#[derive(Serialize, Clone, Debug, PartialEq)]
pub struct Note {
    pub kind: Kind,
    pub session: String,
    pub title: String,
    pub body: String,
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
    file: PathBuf,
    key: SecretKey,
    devices: Mutex<Vec<Device>>,
    seen: Mutex<HashMap<String, Seen>>,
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
            devices: Mutex::new(saved.devices),
            seen: Mutex::default(),
            tx,
            http: reqwest::Client::builder()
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
                    p.send_all(note).await;
                }
            }
        });
        push
    }

    pub fn public_key(&self) -> String {
        webpush::public_b64(&self.key)
    }

    pub fn devices(&self) -> Vec<Device> {
        lock(&self.devices).clone()
    }

    pub fn register(&self, d: Device) -> R<()> {
        webpush::encrypt(&d.p256dh, &d.auth, b"")?;
        url::Url::parse(&d.endpoint)?;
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
            session: sid.to_string(),
            title,
            body,
        })
    }

    async fn send_all(&self, note: Note) {
        let wants = |d: &Device| match note.kind {
            Kind::Approval | Kind::Dismiss => d.approvals,
            Kind::Done => d.done,
            Kind::Test => true,
        };
        for d in self.devices().into_iter().filter(wants) {
            if let Err(e) = self.send(&d, &note).await {
                eprintln!("saturnd: push to {}: {e}", d.name);
            }
        }
    }

    pub async fn test(&self, endpoint: &str) -> R<()> {
        let d = self
            .devices()
            .into_iter()
            .find(|d| d.endpoint == endpoint)
            .ok_or_else(|| anyhow::anyhow!("this phone is not registered for notifications"))?;
        let note = Note {
            kind: Kind::Test,
            session: String::new(),
            title: "Saturn".into(),
            body: "Notifications from this machine work.".into(),
        };
        self.send(&d, &note).await
    }

    async fn send(&self, d: &Device, note: &Note) -> R<()> {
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
