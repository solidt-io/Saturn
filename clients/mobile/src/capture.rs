//! Foreground camera and microphone requests. Native callbacks must match
//! the active ticket. QR decoding is entirely local. Only confirmed speech
//! requests can upload media to a specific paired machine.
mod languages;
mod speech;
use super::*;
use base64::{Engine, engine::general_purpose::STANDARD};
pub use languages::valid as valid_language;
use rune_ui::Pixels;
use serde::Deserialize;
use serde_json::json;
pub use speech::language;
pub use speech::{Input, Phase, Voice};
use std::time::{Duration, Instant};
use uuid::Uuid;

pub struct Scanner {
    id: String,
    pending: bool,
    pub preview: Pixels,
    pub size: Option<(u32, u32)>,
    started: Instant,
}

#[derive(Default)]
pub struct Capture {
    pub scanner: Option<Scanner>,
    pub voice: Option<Voice>,
    pub languages: languages::Languages,
    pub open_voice: Option<Target>,
}

#[derive(Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
enum Event {
    ScanFrame {
        id: String,
        width: u32,
        height: u32,
        data: String,
    },
    Listening {
        id: String,
    },
    Recorded {
        id: String,
        data: String,
    },
    Transcript {
        id: String,
        text: String,
        #[serde(default)]
        partial: bool,
    },
    SpeechError {
        id: String,
    },
    Languages {
        id: String,
        #[serde(default)]
        available: Vec<String>,
        #[serde(default)]
        installed: Vec<String>,
        download: Option<bool>,
    },
    CaptureError {
        id: String,
    },
    Silence {
        id: String,
    },
}

fn ticket() -> String {
    Uuid::new_v4().to_string()
}
fn cancel(id: &str) {
    host::post(json!({"kind":"cancelCapture","id":id}));
}
fn access() -> String {
    "Check microphone or camera permissions and try again.".into()
}

impl State {
    pub fn camera(&mut self) {
        if self.hidden
            || self.page != Page::Connect
            || self.offer.is_some()
            || self.capture.scanner.is_some()
        {
            return;
        }
        self.cancel_voice();
        self.pair_text.clear_and_hide();
        let id = ticket();
        if host::post(json!({"kind":"scan","id":id})) {
            self.capture.scanner = Some(Scanner {
                id,
                pending: false,
                preview: Pixels::new(),
                size: None,
                started: Instant::now(),
            });
            self.message = None;
        } else {
            self.message = Some(access());
        }
    }

    pub fn cancel_scan(&mut self) {
        if let Some(scan) = self.capture.scanner.take() {
            cancel(&scan.id);
        }
    }

    fn scan_frame(&mut self, id: String, w: u32, h: u32, encoded: String) {
        let Some(scanner) = self
            .capture
            .scanner
            .as_mut()
            .filter(|v| v.id == id && !v.pending)
        else {
            return;
        };
        if self.hidden || self.page != Page::Connect || self.offer.is_some() {
            self.cancel_scan();
            return;
        }
        if !(64..=1280).contains(&w)
            || !(64..=1280).contains(&h)
            || w * h > 1280 * 960
            || encoded.len() > 1_640_000
        {
            return;
        }
        let Some(jobs) = &self.jobs else { return };
        scanner.pending = true;
        jobs.run(
            async move {
                tokio::task::spawn_blocking(move || {
                    let bytes = STANDARD.decode(encoded).ok()?;
                    if bytes.len() != (w * h) as usize {
                        return None;
                    }
                    let pair = qr::gray(w, h, &bytes);
                    let mut rgba = Vec::with_capacity(bytes.len() * 4);
                    for shade in bytes {
                        rgba.extend_from_slice(&[shade, shade, shade, 255]);
                    }
                    Some((rgba, pair))
                })
                .await
            },
            move |s, result| {
                let Some(scan) = s.capture.scanner.as_mut().filter(|v| v.id == id) else {
                    return;
                };
                scan.pending = false;
                if s.hidden || s.page != Page::Connect || s.offer.is_some() {
                    s.cancel_scan();
                    return;
                }
                if let Ok(Some((pixels, offer))) = result {
                    if let Some(pair) = offer {
                        s.cancel_scan();
                        s.pair_text.clear_and_hide();
                        s.offer = Some(pair);
                    } else {
                        scan.preview.set(w, h, pixels);
                        scan.size = Some((w, h));
                    }
                }
            },
        );
    }

    pub fn capture_event(&mut self, raw: &str) -> bool {
        if raw.len() > 2_570_000 {
            return true;
        }
        let Ok(event) = serde_json::from_str::<Event>(raw) else {
            return false;
        };
        match event {
            Event::ScanFrame {
                id,
                width,
                height,
                data,
            } => self.scan_frame(id, width, height, data),
            Event::Languages {
                id,
                available,
                installed,
                download,
            } => self.language_result(id, available, installed, download),
            Event::Transcript { id, text, partial } => {
                if self.voice_current(&id)
                    && let Some(v) = &mut self.capture.voice
                    && v.input != Input::Server
                    && matches!(v.phase, Phase::Listening | Phase::Stopping)
                {
                    if partial {
                        v.heard = text.chars().take(500).collect();
                    } else {
                        self.accept_speech(id, text);
                    }
                }
            }
            Event::SpeechError { id } => {
                if self.voice_current(&id) {
                    self.cancel_voice();
                    self.message=Some("Speech recognition unavailable. Check the selected language and phone permissions.".into());
                }
            }
            Event::CaptureError { id } => {
                if self.capture.scanner.as_ref().is_some_and(|s| s.id == id) {
                    self.cancel_scan();
                    self.message = Some(access());
                } else if self.voice_current(&id) {
                    self.cancel_voice();
                    self.message = Some(access());
                }
            }
            Event::Listening { id } => {
                if self.voice_current(&id)
                    && let Some(v) = &mut self.capture.voice
                    && v.phase == Phase::Opening
                {
                    v.enter(Phase::Listening);
                }
            }
            Event::Silence { id } => {
                if self.voice_current(&id) {
                    self.cancel_voice();
                    self.message = Some("Voice paused after silence.".into());
                }
            }
            Event::Recorded { id, data } => {
                if self.voice_current(&id) {
                    self.transcribe(id, data);
                }
            }
        }
        true
    }

    pub fn poll_capture(&mut self, now: f64, tx: &mut Tx) -> bool {
        if let Some(scanner) = &self.capture.scanner {
            let expired = scanner.started.elapsed() >= Duration::from_secs(90);
            if expired || self.page != Page::Connect || self.offer.is_some() || self.hidden {
                self.cancel_scan();
                if expired {
                    self.message = Some("Camera paused. Scan again when the code is ready.".into());
                }
                return true;
            }
            tx.wake_at(now + 1.);
        }
        if let Some(target) = self.capture.open_voice.clone()
            && self.loading.is_none()
        {
            self.capture.open_voice = None;
            if self.page == Page::Chat && self.active() == Some(&target) {
                self.voice_offer();
            }
            return true;
        }
        self.poll_voice(now, tx)
    }
}
