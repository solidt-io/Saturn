//! Window-local capture, transcription and speech. Only explicit UI actions
//! can start a local provider. Session media uses the normal machine RPCs.
mod history;
#[cfg(target_os = "linux")]
mod ink;
mod platform;
#[cfg(target_os = "linux")]
mod portal;
mod ui;
mod voice;
mod worker;

use crate::{State, markup::Markup};
use history::{Delivery, Transfer};
use image::RgbaImage;
use platform::{Region, Source};
use rune_ui::{Tx, Waker};
use saturn_base::protocol::{Session, SessionView, Snapshot, SnapshotKind};
use serde_json::{Value, json};
use std::time::{Duration, Instant};
use worker::Task;

pub(crate) use ui::{bar, overlay};
pub(crate) use voice::read;

#[derive(Clone, Debug, Eq, PartialEq)]
struct Owner {
    id: String,
    host: String,
    project: String,
}

impl Owner {
    fn new(s: &State, row: &Session) -> Self {
        Self {
            id: row.id.clone(),
            host: s.machine(&row.id).into(),
            project: row.project_id.clone(),
        }
    }

    fn active(s: &State) -> Option<Self> {
        s.active()
            .filter(|row| !row.archived && row.settled_at.is_none())
            .map(|row| Self::new(s, row))
    }

    fn row<'a>(&self, s: &'a State) -> Option<&'a Session> {
        if self.host != s.machine(&self.id) {
            return None;
        }
        s.sessions.iter().find(|r| {
            r.id == self.id && r.project_id == self.project && !r.archived && r.settled_at.is_none()
        })
    }

    fn valid(&self, s: &State) -> bool {
        self.row(s).is_some()
    }
    fn current(&self, s: &State) -> bool {
        s.active.as_ref() == Some(&self.id) && self.valid(s)
    }
    fn in_project(&self, s: &State) -> bool {
        self.valid(s)
            && s.active()
                .is_some_and(|r| r.project_id == self.project && s.machine(&r.id) == self.host)
    }
    fn chat(&self, s: &State) -> bool {
        self.row(s).is_some_and(|row| row.view == SessionView::Chat)
    }
    fn title<'a>(&self, s: &'a State) -> &'a str {
        self.row(s).map_or("Closed thread", |r| r.title.as_str())
    }
    fn machine<'a>(&'a self, s: &'a State) -> &'a str {
        s.machines
            .iter()
            .find(|m| m.key == self.host)
            .map(|m| m.name.as_str())
            .filter(|n| !n.is_empty())
            .unwrap_or(if self.host.is_empty() {
                "Primary daemon"
            } else {
                &self.host
            })
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Capture {
    Review,
    Area,
    Keep,
    Attach,
}

struct Countdown {
    until: Instant,
    mode: Capture,
    source: Source,
}
struct Work {
    owner: Owner,
    source: Option<Source>,
    task: Task<RgbaImage>,
    mode: Capture,
}

struct Review {
    owner: Owner,
    source: Option<Source>,
    mark: Markup,
    selecting: bool,
    start: [f32; 2],
    region: Option<Region>,
    width: f32,
    error: Option<String>,
}

struct Recording {
    #[cfg(target_os = "linux")]
    drawing: ink::Drawing,
    owner: Owner,
    source: String,
    task: Task<platform::Video>,
    #[cfg(not(target_os = "linux"))]
    start: Instant,
    microphone: bool,
    language: String,
    marks: Vec<u32>,
    deliver: bool,
    stopping: bool,
}

impl Recording {
    fn elapsed(&self) -> Option<Duration> {
        // On Linux, choosing a monitor and preparing the encoder can take
        // time. Sample from the stream clock, not the confirmation click.
        #[cfg(target_os = "linux")]
        return self.drawing.bridge.elapsed();
        #[cfg(not(target_os = "linux"))]
        Some(self.start.elapsed())
    }
}

enum Sheet {
    Sources,
    History,
    Remove(Owner, String),
    Send(Owner, String, bool),
    Record(bool),
    Review(Box<Review>),
    #[cfg(target_os = "linux")]
    Drawing,
}

#[derive(Default)]
pub(crate) struct Media {
    #[cfg(target_os = "linux")]
    app: Option<rune_ui::AppHandle<State>>,
    wake: Option<Waker>,
    panel: Option<Owner>,
    generation: u64,
    sheet: Option<Sheet>,
    history: Option<history::History>,
    discover: Option<Task<Vec<Source>>>,
    sources: Vec<Source>,
    target: Option<usize>,
    error: Option<String>,
    area: Option<Region>,
    mic: bool,
    countdown: Option<Countdown>,
    work: Option<Work>,
    reading: Option<u64>,
    recording: Option<Recording>,
    transfer: Option<Transfer>,
    sending: Option<Owner>,
    clips: std::collections::VecDeque<history::Clip>,
    voice: voice::Voice,
    player: bool,
    clock: u64,
    #[cfg(target_os = "linux")]
    keys: Option<portal::Keys>,
}

pub(crate) fn run(spec: rune_ui::AppSpec<State>) {
    #[cfg(target_os = "linux")]
    {
        let app = rune_ui::App::new(spec).on_key_capture(crate::commands::capture);
        let handle = app.handle();
        app.init(move || {
            let mut state = State::new();
            state.media.app = Some(handle);
            state
        })
        .run();
    }
    #[cfg(not(target_os = "linux"))]
    rune_ui::App::new(spec)
        .on_key_capture(crate::commands::capture)
        .run();
}

impl Media {
    pub fn setup(&mut self, wake: Waker) {
        self.wake = Some(wake);
        self.player = platform::available("ffplay");
    }
    pub(crate) fn is_recording(&self) -> bool {
        self.recording.is_some()
    }

    pub fn overlay_open(&self) -> bool {
        self.sheet.is_some() || self.voice.prompt.is_some()
    }

    fn dismiss(&mut self) {
        self.reading = None;
        self.sheet = None;
        self.voice.prompt = None;
    }

    fn close(&mut self) {
        self.dismiss();
        self.panel = None;
        self.history = None;
        self.discover = None;
        self.sources.clear();
        self.target = None;
        self.area = None;
        self.countdown = None;
        self.work = None;
        self.mic = false;
        self.error = None;
        #[cfg(target_os = "linux")]
        if self.recording.is_none() {
            self.keys = None;
        }
    }

    fn source(&self) -> Option<&Source> {
        self.sources.get(self.target?)
    }
    fn review(&mut self) -> Option<&mut Review> {
        match &mut self.sheet {
            Some(Sheet::Review(review)) => Some(review),
            _ => None,
        }
    }

    fn busy(&self) -> bool {
        self.recording.is_some()
            || self.countdown.is_some()
            || self.work.is_some()
            || self.transfer.is_some()
            || self.sending.is_some()
    }
}

fn discover(s: &mut State, tx: &mut Tx) {
    if s.sample || s.media.busy() {
        return;
    }
    s.media.target = None;
    s.media.area = None;
    s.media.error = None;
    s.media.sources.clear();
    s.media.discover = Some(Task::spawn(s.media.wake.clone(), platform::sources));
    tx.request_poll();
}

fn close(s: &mut State, _tx: &mut Tx) {
    if s.media.recording.is_none() {
        s.media.close();
    }
}

pub(crate) fn dispatch(s: &mut State, action: &str, tx: &mut Tx) {
    match action {
        "snapshots" => {
            // After a thread switch the recording still belongs to the old
            // thread. Opening Sources here would obscure Stop and leave the
            // dialog empty, since discovery cannot run during capture.
            if s.media.recording.is_some()
                || s.media.transfer.is_some()
                || s.media.sending.is_some()
            {
                return;
            }
            if s.media.panel.is_some() {
                close(s, tx);
                return;
            }
            let Some(owner) = Owner::active(s) else {
                s.error = Some("Open a thread to use Snapshots.".into());
                return;
            };
            s.media.panel = Some(owner.clone());
            s.media.sheet = Some(Sheet::Sources);
            if s.sample {
                s.media.error = Some(
                    "The sample does not capture your screen. Open a live thread to use Snapshots."
                        .into(),
                );
            } else {
                discover(s, tx);
                history::load(s, owner, tx);
            }
        }
        "dictation" => voice::toggle(s, tx),
        "recording.stop" => stop(s, false),
        "recording.keep" => stop(s, true),
        "recording.mark" => mark(s),
        #[cfg(target_os = "linux")]
        "recording.draw" => ink::toggle(s, tx),
        _ => {}
    }
}

pub(crate) fn event(s: &mut State, machine: &str, name: &str, data: &Value, tx: &mut Tx) {
    if name == "snapshots.changed"
        && let Some(h) = &s.media.history
        && h.owner.host == machine
        && data["session"] == h.owner.id
    {
        history::load(s, h.owner.clone(), tx);
    }
}

fn shot(s: &mut State, mode: Capture, tx: &mut Tx) {
    if s.sample || s.media.busy() {
        return;
    }
    let Some(source) = s.media.source().cloned() else {
        s.media.sheet = Some(Sheet::Sources);
        return;
    };
    let delay = s.number_preference("snap_delay", 0).min(10);
    s.media.dismiss();
    s.media.countdown = Some(Countdown {
        until: Instant::now() + Duration::from_secs(delay),
        source,
        mode,
    });
    tx.request_poll();
}

fn import(s: &mut State, tx: &mut Tx) {
    let Some(owner) = s.media.panel.clone() else {
        return;
    };
    if s.sample || s.media.busy() {
        return;
    }
    let options = rune_ui::FileDialogOptions {
        title: "Choose a picture to review".into(),
        ..Default::default()
    }
    .filter("Pictures", &["png", "jpg", "jpeg", "webp"])
    .add_to_recent(false);
    s.media.dismiss();
    tx.open_file(options, move |s: &mut State, result, tx| {
        if !owner.current(s) || s.media.panel.as_ref() != Some(&owner) || s.media.busy() {
            return;
        }
        match result {
            Ok(Some(path)) => {
                let task = Task::spawn(s.media.wake.clone(), move |_| platform::image(&path));
                s.media.work = Some(Work {
                    owner,
                    source: None,
                    mode: Capture::Review,
                    task,
                });
                tx.request_poll();
            }
            Ok(None) => {}
            Err(e) => s.error = Some(e.to_string()),
        }
    });
}

fn start_recording(s: &mut State, tx: &mut Tx) {
    let Some(Sheet::Record(deliver)) = s.media.sheet.take() else {
        return;
    };
    let Some(owner) = s.media.panel.clone().filter(|o| o.current(s)) else {
        return;
    };
    let Some(source) = s.media.source().cloned().filter(Source::can_record) else {
        return;
    };
    if s.sample || s.media.busy() || s.media.voice.dictation.is_some() || deliver && !owner.chat(s)
    {
        return;
    }
    s.media.voice.speaking = None;
    s.media.voice.movie = None;
    let fps = s.number_preference("snap_fps", 30).clamp(5, 60) as u32;
    let seconds = s.number_preference("snap_limit", 5).clamp(1, 15) * 60;
    let microphone = s.media.mic;
    let language = s.preference("speech_language").to_owned();
    let title = source.title.clone();
    #[cfg(target_os = "linux")]
    let drawing = ink::Drawing::new(brush(s));
    let options = platform::RecordingOptions {
        region: s.media.area,
        fps,
        microphone,
        seconds,
        #[cfg(target_os = "linux")]
        ink: drawing.bridge.clone(),
    };
    let task = Task::spawn(s.media.wake.clone(), move |worker| {
        source.record(worker, options)
    });
    s.media.recording = Some(Recording {
        #[cfg(target_os = "linux")]
        drawing,
        owner,
        source: title,
        task,
        #[cfg(not(target_os = "linux"))]
        start: Instant::now(),
        microphone,
        language,
        marks: vec![],
        deliver,
        stopping: false,
    });
    tx.request_poll();
}

fn mark(s: &mut State) {
    if let Some(record) = &mut s.media.recording
        && !record.stopping
        && record.marks.len() < 4096
    {
        let elapsed = record.elapsed().unwrap_or_default();
        record.marks.push(elapsed.as_millis() as u32);
    }
}

fn stop(s: &mut State, keep_only: bool) {
    if let Some(record) = &mut s.media.recording
        && !record.stopping
    {
        if keep_only {
            record.deliver = false;
        }
        #[cfg(target_os = "linux")]
        {
            record.drawing.interact();
            if matches!(s.media.sheet, Some(Sheet::Drawing)) {
                s.media.sheet = None;
            }
        }
        record.stopping = true;
        record.task.stop();
    }
}

fn discard(s: &mut State) {
    #[cfg(target_os = "linux")]
    if matches!(s.media.sheet, Some(Sheet::Drawing)) {
        s.media.sheet = None;
    }
    s.media.recording = None;
    s.notice = Some("Recording discarded.".into());
    #[cfg(target_os = "linux")]
    if s.media.panel.is_none() {
        s.media.keys = None;
    }
}

fn clock_tick(clock: &mut u64, now: f64) -> bool {
    let next = (now * 2.) as u64;
    let changed = *clock != next;
    *clock = next;
    changed
}

fn brush(s: &State) -> (u32, f32) {
    let color = u32::from_str_radix(s.preference("snap_color").trim_start_matches('#'), 16)
        .ok()
        .filter(|v| crate::markup::COLORS.contains(v))
        .unwrap_or(crate::markup::COLORS[0]);
    let width = match s.preference("snap_pen") {
        "thin" => 2.,
        "thick" => 8.,
        _ => 4.,
    };
    (color, width)
}

fn poll_picture(s: &mut State, now: f64, tx: &mut Tx) -> bool {
    let mut dirty = false;
    if let Some(list) = s.media.discover.as_ref().and_then(Task::poll) {
        s.media.discover = None;
        match list {
            Ok(sources) => s.media.sources = sources,
            Err(error) => s.media.error = Some(format!("{error:#}")),
        }
        dirty = true;
    }
    if let Some(countdown) = &s.media.countdown {
        if countdown.until <= Instant::now() {
            let Countdown { source, mode, .. } = s.media.countdown.take().unwrap();
            let shot = source.clone();
            if let Some(owner) = s.media.panel.clone() {
                let task = Task::spawn(s.media.wake.clone(), move |worker| shot.picture(worker));
                s.media.work = Some(Work {
                    owner,
                    task,
                    source: Some(source),
                    mode,
                });
            }
            dirty = true;
        } else {
            tx.wake_at(now + 0.25);
            dirty |= clock_tick(&mut s.media.clock, now);
        }
    }
    if let Some(result) = s.media.work.as_ref().and_then(|job| job.task.poll()) {
        let work = s.media.work.take().unwrap();
        if !work.owner.current(s) {
            return true;
        }
        match result {
            Err(e) => s.error = Some(format!("Snapshot · {e:#}")),
            Ok(image) => {
                let mut mark = Markup::new(image);
                let (color, width) = brush(s);
                mark.color = color;
                let region = work
                    .source
                    .as_ref()
                    .and(s.media.area)
                    .filter(|r| r.screen == mark.dimensions());
                s.media.sheet = Some(Sheet::Review(Box::new(Review {
                    owner: work.owner,
                    source: work.source,
                    mark,
                    selecting: work.mode == Capture::Area || region.is_some(),
                    start: [0.; 2],
                    region,
                    width,
                    error: None,
                })));
                if matches!(work.mode, Capture::Keep | Capture::Attach) && region.is_none() {
                    ui::review::finish(
                        s,
                        work.mode == Capture::Keep,
                        work.mode == Capture::Attach,
                        tx,
                    );
                }
            }
        }
        dirty = true;
    }
    dirty
}

fn poll_movie(s: &mut State, now: f64, tx: &mut Tx) -> bool {
    let Some(record) = &s.media.recording else {
        return false;
    };
    if !record.owner.valid(s) {
        discard(s);
        return true;
    }
    let Some(reply) = record.task.poll() else {
        tx.wake_at(now + 0.5);
        return clock_tick(&mut s.media.clock, now);
    };
    #[cfg(target_os = "linux")]
    if matches!(s.media.sheet, Some(Sheet::Drawing)) {
        s.media.sheet = None;
    }
    let record = s.media.recording.take().unwrap();
    #[cfg(target_os = "linux")]
    if s.media.panel.is_none() {
        s.media.keys = None;
    }
    match reply {
        Ok(video) => {
            let delivery = Delivery {
                send: record.deliver,
                microphone: record.microphone,
                language: record.language,
                marks: record.marks,
            };
            Transfer::movie(s, record.owner, video, delivery, tx);
        }
        Err(e) => s.error = Some(format!("Recording · {e:#}")),
    }
    true
}

pub(crate) fn tick(s: &mut State, now: f64, tx: &mut Tx) -> bool {
    let mut dirty = false;
    if s.media.panel.as_ref().is_some_and(|o| !o.current(s)) {
        s.media.close();
        dirty = true;
    }
    #[cfg(target_os = "linux")]
    while let Some(portal) = s.media.keys.as_mut() {
        let reply = portal.poll();
        match reply {
            Ok(Some(portal::Event::Stop)) => stop(s, false),
            Ok(Some(portal::Event::Draw)) => ink::toggle(s, tx),
            Ok(Some(portal::Event::Ready(label))) => portal.label = label,
            Err(e) => {
                s.media.keys = None;
                s.error = Some(format!("{e:#}"));
            }
            Ok(None) => break,
        }
        dirty = true;
    }
    dirty |= poll_picture(s, now, tx);
    dirty |= poll_movie(s, now, tx);
    #[cfg(target_os = "linux")]
    {
        dirty |= ink::poll(s, now, tx);
    }
    dirty |= Transfer::tick(s, now, tx);
    dirty |= voice::poll(s, now, tx);
    dirty
}
