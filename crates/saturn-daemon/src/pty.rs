use std::collections::{HashMap, HashSet};
use std::io::{Read, Write};
use std::path::PathBuf;
use std::sync::{Arc, Mutex, Weak};
use std::time::{Duration, Instant};

use portable_pty::{CommandBuilder, MasterPty, PtySize, native_pty_system};
use saturn_base::env::inherited_env;

const MAX_SCROLLBACK: usize = 2_000_000;

#[derive(Default, Clone)]
pub struct Scrollback {
    text: String,
    max: usize,
}

impl Scrollback {
    pub fn new() -> Self {
        Self {
            text: String::new(),
            max: MAX_SCROLLBACK,
        }
    }

    pub fn with_max(max: usize) -> Self {
        Self {
            text: String::new(),
            max,
        }
    }

    pub fn push(&mut self, data: &str) {
        self.text.push_str(data);
        if self.text.len() * 4 <= self.max * 5 {
            return;
        }
        let mut cut = self.text.len() - self.max;
        while !self.text.is_char_boundary(cut) {
            cut += 1;
        }
        let mut rest = &self.text[cut..];
        if let Some(nl) = rest.find('\n').filter(|&n| n > 0 && n < 4096) {
            rest = &rest[nl + 1..];
        }
        self.text = rest.to_string();
    }

    pub fn text(&self) -> &str {
        &self.text
    }
}

pub struct SpawnOpts {
    pub id: String,
    pub argv: Vec<String>,
    pub cwd: String,
    pub env: Vec<(String, String)>,
    pub cols: Option<u16>,
    pub rows: Option<u16>,
}

pub trait PtyEvents: Send + Sync {
    fn data(&self, id: &str, data: &str);
    fn exit(&self, id: &str, code: Option<i64>);
    fn activity(&self, id: &str, busy: bool);
    fn first_command(&self, id: &str, line: &str);
}

struct Live {
    master: Box<dyn MasterPty + Send>,
    writer: Box<dyn Write + Send>,
    pid: Option<u32>,
    cols: u16,
    rows: u16,
    scrollback: Scrollback,
    last_output: Instant,
    input: String,
    saw_command: bool,
    quiet_until: Instant,
}

#[derive(Default)]
struct State {
    live: HashMap<String, Live>,
    dead: HashMap<String, Scrollback>,
    busy: HashSet<String>,
}

pub struct PtyManager {
    state: Mutex<State>,
    dir: PathBuf,
    ev: Mutex<Option<Weak<dyn PtyEvents>>>,
}

impl PtyManager {
    pub fn new(dir: PathBuf) -> Arc<Self> {
        let m = Arc::new(Self {
            state: Mutex::new(State::default()),
            dir,
            ev: Mutex::new(None),
        });
        let weak = Arc::downgrade(&m);
        std::thread::spawn(move || {
            loop {
                std::thread::sleep(Duration::from_secs(1));
                let Some(m) = weak.upgrade() else { return };
                m.tick();
            }
        });
        m
    }

    /// Events go to the core, which owns this manager; a weak link keeps the two from holding each other alive.
    pub fn set_events(&self, ev: Weak<dyn PtyEvents>) {
        *self.ev.lock().unwrap() = Some(ev);
    }

    fn events(&self) -> Option<Arc<dyn PtyEvents>> {
        self.ev.lock().unwrap().as_ref().and_then(Weak::upgrade)
    }

    fn st(&self) -> std::sync::MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub fn has(&self, id: &str) -> bool {
        self.st().live.contains_key(id)
    }

    pub fn ids(&self) -> Vec<String> {
        self.st().live.keys().cloned().collect()
    }

    pub fn pid(&self, id: &str) -> Option<u32> {
        self.st().live.get(id).and_then(|l| l.pid)
    }

    pub fn spawn(self: &Arc<Self>, o: SpawnOpts) -> anyhow::Result<()> {
        if self.has(&o.id) {
            anyhow::bail!("session {} is already running", o.id);
        }
        let Some((file, args)) = o.argv.split_first() else {
            anyhow::bail!("nothing to run")
        };
        let cols = o.cols.unwrap_or(120);
        let rows = o.rows.unwrap_or(32);
        let pair = native_pty_system().openpty(PtySize {
            rows,
            cols,
            pixel_width: 0,
            pixel_height: 0,
        })?;
        let mut cmd = CommandBuilder::new(file);
        cmd.args(args);
        cmd.cwd(&o.cwd);
        cmd.env_clear();
        for (k, v) in inherited_env() {
            cmd.env(k, v);
        }
        for (k, v) in [
            ("TERM", "xterm-256color"),
            ("COLORTERM", "truecolor"),
            ("TERM_PROGRAM", "saturn"),
        ] {
            cmd.env(k, v);
        }
        for (k, v) in &o.env {
            cmd.env(k, v);
        }
        let mut child = pair
            .slave
            .spawn_command(cmd)
            .map_err(|e| anyhow::anyhow!("{e}"))?;
        drop(pair.slave);
        let reader = pair.master.try_clone_reader()?;
        let writer = pair.master.take_writer()?;
        let pid = child.process_id();

        let prev = {
            let mut st = self.st();
            st.dead.remove(&o.id)
        }
        .or_else(|| self.load_saved(&o.id));
        let restarted = prev.is_some();
        let mut scrollback = prev.unwrap_or_default();
        if scrollback.max == 0 {
            scrollback.max = MAX_SCROLLBACK;
        }
        if restarted {
            scrollback.push("\r\n\x1b[2m── restarted ──\x1b[0m\r\n");
        }
        let now = Instant::now();
        self.st().live.insert(
            o.id.clone(),
            Live {
                master: pair.master,
                writer,
                pid,
                cols,
                rows,
                scrollback,
                last_output: now,
                input: String::new(),
                saw_command: false,
                quiet_until: now,
            },
        );

        let me = Arc::clone(self);
        let id = o.id.clone();
        std::thread::spawn(move || me.read_loop(&id, reader));

        let me = Arc::clone(self);
        let id = o.id;
        std::thread::spawn(move || {
            let code = child.wait().ok().map(|s| s.exit_code() as i64);
            me.exited(&id, code);
        });
        Ok(())
    }

    fn read_loop(&self, id: &str, mut reader: Box<dyn Read + Send>) {
        let mut buf = [0u8; 16384];
        let mut pending: Vec<u8> = Vec::new();
        loop {
            let n = match reader.read(&mut buf) {
                Ok(0) | Err(_) => break,
                Ok(n) => n,
            };
            pending.extend_from_slice(&buf[..n]);
            let text = decode_stream(&mut pending);
            if !text.is_empty() {
                self.output(id, &text);
            }
        }
    }

    fn exited(&self, id: &str, code: Option<i64>) {
        let sb = {
            let mut st = self.st();
            st.busy.remove(id);
            let Some(mut l) = st.live.remove(id) else {
                return;
            };
            let c = code.map(|c| c.to_string()).unwrap_or_else(|| "null".into());
            l.scrollback
                .push(&format!("\r\n\x1b[2m── exited {c} ──\x1b[0m\r\n"));
            st.dead.insert(id.to_string(), l.scrollback.clone());
            l.scrollback
        };
        self.save(id, &sb);
        if let Some(ev) = self.events() {
            ev.exit(id, code);
        }
    }

    pub fn write(&self, id: &str, data: &str) {
        let first = {
            let mut st = self.st();
            let Some(l) = st.live.get_mut(id) else { return };
            let _ = l.writer.write_all(data.as_bytes());
            let _ = l.writer.flush();
            if l.saw_command {
                return;
            }
            let mut first = None;
            for ch in data.chars() {
                if ch == '\r' {
                    let line = l.input.trim().to_string();
                    l.input.clear();
                    if !line.is_empty() {
                        l.saw_command = true;
                        first = Some(line);
                        break;
                    }
                } else if ch == '\x7f' {
                    l.input.pop();
                } else if ch == '\x03' || ch == '\x15' {
                    l.input.clear();
                } else if ch >= ' ' && !data.starts_with('\x1b') {
                    l.input.push(ch);
                }
            }
            first
        };
        if let (Some(line), Some(ev)) = (first, self.events()) {
            ev.first_command(id, &line);
        }
    }

    pub fn resize(&self, id: &str, cols: f64, rows: f64) {
        let mut st = self.st();
        let Some(l) = st.live.get_mut(id) else { return };
        if cols <= 1.0 || rows <= 1.0 {
            return;
        }
        let (c, r) = (
            cols.floor().min(u16::MAX as f64) as u16,
            rows.floor().min(u16::MAX as f64) as u16,
        );
        if l.cols == c && l.rows == r {
            return;
        }
        l.quiet_until = Instant::now() + Duration::from_millis(400);
        l.cols = c;
        l.rows = r;
        let _ = l.master.resize(PtySize {
            rows: r,
            cols: c,
            pixel_width: 0,
            pixel_height: 0,
        });
    }

    pub fn scrollback(&self, id: &str) -> String {
        {
            let st = self.st();
            if let Some(l) = st.live.get(id) {
                return l.scrollback.text().to_string();
            }
            if let Some(d) = st.dead.get(id) {
                return d.text().to_string();
            }
        }
        match self.load_saved(id) {
            Some(d) => {
                let t = d.text().to_string();
                self.st().dead.insert(id.to_string(), d);
                t
            }
            None => String::new(),
        }
    }

    pub fn kill(&self, id: &str) {
        if let Some(pid) = self.pid(id) {
            // SAFETY: plain signal delivery to a child we spawned.
            unsafe {
                libc::kill(pid as i32, libc::SIGHUP);
            }
        }
    }

    pub fn forget(&self, id: &str) {
        self.st().dead.remove(id);
        let _ = std::fs::remove_file(self.file(id));
    }

    pub fn shutdown(&self) {
        let live: Vec<(String, Scrollback, Option<u32>)> = self
            .st()
            .live
            .iter()
            .map(|(id, l)| (id.clone(), l.scrollback.clone(), l.pid))
            .collect();
        for (id, sb, pid) in live {
            self.save(&id, &sb);
            if let Some(pid) = pid {
                // SAFETY: plain signal delivery to a child we spawned.
                unsafe {
                    libc::kill(pid as i32, libc::SIGHUP);
                }
            }
        }
    }

    fn output(&self, id: &str, d: &str) {
        let became_busy = {
            let mut st = self.st();
            let State { live, busy, .. } = &mut *st;
            let Some(l) = live.get_mut(id) else { return };
            l.scrollback.push(d);
            let now = Instant::now();
            if now >= l.quiet_until {
                l.last_output = now;
                busy.insert(id.to_string())
            } else {
                false
            }
        };
        if let Some(ev) = self.events() {
            if became_busy {
                ev.activity(id, true);
            }
            ev.data(id, d);
        }
    }

    fn tick(&self) {
        let idle: Vec<String> = {
            let mut st = self.st();
            let now = Instant::now();
            let State { live, busy, .. } = &mut *st;
            let mut out = Vec::new();
            busy.retain(|id| match live.get(id) {
                Some(l) if now.duration_since(l.last_output) <= Duration::from_millis(2500) => true,
                Some(_) => {
                    out.push(id.clone());
                    false
                }
                None => false,
            });
            out
        };
        if let Some(ev) = self.events() {
            for id in idle {
                ev.activity(&id, false);
            }
        }
    }

    fn file(&self, id: &str) -> PathBuf {
        self.dir.join(format!("{id}.log"))
    }

    fn save(&self, id: &str, sb: &Scrollback) {
        let _ = std::fs::write(self.file(id), sb.text());
    }

    fn load_saved(&self, id: &str) -> Option<Scrollback> {
        let bytes = std::fs::read(self.file(id)).ok()?;
        let mut sb = Scrollback::new();
        sb.push(&String::from_utf8_lossy(&bytes));
        Some(sb)
    }
}

/// Decodes what is complete and keeps a UTF-8 sequence split across reads for the next one.
pub fn decode_stream(pending: &mut Vec<u8>) -> String {
    let mut out = String::new();
    loop {
        match std::str::from_utf8(pending) {
            Ok(s) => {
                out.push_str(s);
                pending.clear();
                return out;
            }
            Err(e) => {
                let good = e.valid_up_to();
                out.push_str(std::str::from_utf8(&pending[..good]).unwrap_or_default());
                match e.error_len() {
                    Some(bad) => {
                        out.push('\u{FFFD}');
                        pending.drain(..good + bad);
                    }
                    None => {
                        pending.drain(..good);
                        return out;
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scrollback_trims_at_a_line() {
        let mut sb = Scrollback::with_max(100);
        for i in 0..50 {
            sb.push(&format!("line {i}\n"));
        }
        assert!(sb.text().len() <= 125);
        assert!(sb.text().starts_with("line "));
        assert!(sb.text().ends_with("line 49\n"));
    }

    #[test]
    fn decodes_split_utf8() {
        let mut p = "æø".as_bytes().to_vec();
        let tail = p.split_off(3);
        assert_eq!(decode_stream(&mut p), "æ");
        p.extend(tail);
        assert_eq!(decode_stream(&mut p), "ø");
        let mut bad = vec![b'a', 0xff, b'b'];
        assert_eq!(decode_stream(&mut bad), "a\u{FFFD}b");
    }
}
