//! Saturn Spaces. A member-only Rune UI client shared by native and web.
#![forbid(unsafe_code)]

pub mod member;
mod pages;
mod preferences;
mod requests;

// These portable components contain no daemon client, filesystem discovery
// or machine operations. Both apps use the same fonts, theme and Markdown.
#[path = "../../../prototypes/rune/src/appearance.rs"]
pub mod appearance;
mod chat;
#[path = "../../../prototypes/rune/src/icons.rs"]
mod icons;
#[path = "../../../prototypes/rune/src/style/common.rs"]
mod style;

use appearance::Appearance;
use member::{Member, Resource};
use requests::Requests;
use rune_ui::{AppSpec, Key, KeyEvent, SecretInput, TextEdit, Tx, Waker};
use serde_json::json;

#[derive(Default)]
struct Login {
    address: TextEdit,
    key: SecretInput,
    error: Option<String>,
    busy: bool,
}

enum Exit {
    Logout,
    Close,
    Quit,
}

struct State {
    theme: Appearance,
    markdown: chat::markdown::Interaction,
    light: bool,
    login: Login,
    member: Option<Member>,
    pages: pages::Pages,
    requests: Requests,
    exit: Option<Exit>,
    cancel_quit: bool,
    list: bool,
    dirty: bool,
    notice: Option<String>,
    notice_until: f64,
}

impl State {
    fn new() -> Self {
        let prefs = preferences::load();
        Self {
            theme: preferences::palette(prefs.light),
            markdown: Default::default(),
            light: prefs.light,
            login: Login {
                address: TextEdit::new(prefs.server),
                ..Default::default()
            },
            member: None,
            pages: Default::default(),
            requests: Default::default(),
            exit: None,
            cancel_quit: false,
            list: prefs.list,
            dirty: false,
            notice: None,
            notice_until: 0.,
        }
    }

    fn setup(&mut self, wake: Waker) {
        self.markdown.setup(wake.clone());
        self.requests.wake = Some(wake)
    }

    fn remember(&self) {
        preferences::save(
            self.member.as_ref().map(Member::server),
            self.light,
            self.list,
        );
    }

    fn theme(&mut self) {
        self.light = !self.light;
        self.theme = preferences::palette(self.light);
        self.remember();
    }

    fn connect(&mut self, tx: &mut Tx) {
        if self.login.busy || self.member.is_some() {
            return;
        }
        let credentials = self
            .login
            .key
            .expose_secret(|key| Member::new(&self.login.address.text, key));
        let member = match credentials {
            Ok(m) => m,
            Err(error) => {
                self.login.error = Some(error);
                return;
            }
        };
        self.login.key.clear_and_hide();
        self.login.error = None;
        self.login.busy = true;
        requests::post(
            self,
            member.clone(),
            Resource::Issues,
            json!({"action":"list"}),
            tx,
            move |s, result, tx| {
                s.login.busy = false;
                match result.and_then(|board| pages::join(s, member, board, tx)) {
                    Ok(()) => {
                        s.remember();
                        tx.focus(
                            if s.pages.spaces.docs {
                                "doc-search"
                            } else {
                                "shared-board"
                            },
                            false,
                        );
                    }
                    Err(error) => {
                        s.login.error = Some(error);
                        tx.focus("spaces-member-key", false);
                    }
                }
            },
        );
    }

    fn leave(&mut self, tx: &mut Tx) {
        match self.exit.take() {
            Some(Exit::Logout) => self.logout(tx),
            Some(Exit::Close) => tx.close_window(),
            Some(Exit::Quit) => tx.quit(),
            None => (),
        }
    }

    fn logout(&mut self, tx: &mut Tx) {
        // Keep the command counter monotonic and disconnect all completions.
        // Replies from an old membership cannot enter a fresh workspace,
        // even on the same origin with matching issue/document identifiers.
        #[cfg(target_arch = "wasm32")]
        {
            pages::clear_picker();
            let _ = tx.replace_url("/");
        }
        // Immediately retire exiting document and modal elements too.
        // Another member can sign in as soon as the login form appears.
        tx.settle();
        self.markdown.clear();
        self.requests.clear();
        self.pages = Default::default();
        self.member = None;
        self.exit = None;
        self.login.key.clear_and_hide();
        self.login.error = None;
        self.notice = None;
        self.notice_until = 0.;
        tx.focus("spaces-member-key", false);
    }

    fn key(&mut self, event: &KeyEvent, tx: &mut Tx) -> bool {
        if self.exit.is_some() {
            if event.key == Key::Escape {
                if matches!(self.exit.take(), Some(Exit::Quit)) {
                    tx.cancel_quit();
                }
                return true;
            }
            return false;
        }
        !self.markdown.visible() && self.member.is_some() && pages::key(self, event, tx)
    }

    fn poll(&mut self, now: f64, tx: &mut Tx) -> bool {
        // Rune's browser IME bridge defaults to a password-manager input.
        // Member keys are deliberately short lived and never autofilled.
        #[cfg(target_arch = "wasm32")]
        if self.member.is_none()
            && let Some(document) = web_sys::window().and_then(|w| w.document())
            && let Ok(Some(proxy)) = document.query_selector("input[type=password]")
            && proxy.get_attribute("autocomplete").as_deref() != Some("off")
        {
            let _ = proxy.set_attribute("autocomplete", "off");
            if let Some(form) = proxy.parent_element() {
                let _ = form.set_attribute("autocomplete", "off");
            }
        }
        let mut changed = requests::drain(self, tx);
        changed |= self.markdown.poll(now, tx);
        if self.member.is_some() {
            changed |= pages::poll(self, now, tx);
        }
        if std::mem::take(&mut self.cancel_quit) {
            tx.cancel_quit();
        }
        let dirty = self.member.is_some() && pages::dirty(self);
        if self.dirty != dirty {
            self.dirty = dirty;
            tx.set_confirm_leave(dirty);
        }
        if self.notice.is_some() {
            if self.notice_until == 0. {
                self.notice_until = now + 3.;
                tx.wake_at(self.notice_until);
            } else if now >= self.notice_until {
                self.notice = None;
                self.notice_until = 0.;
                changed = true;
            }
        }
        changed
    }
}

mod browser {
    use super::*;
    // No browser host, shell commands or untrusted HTML execution.
    pub(crate) const HTML_PREVIEW: Option<fn(&mut State, &str, &mut Tx)> = None;
    pub(crate) fn link(s: &mut State, href: &str, tx: &mut Tx) {
        let Ok(url) = url::Url::parse(href) else {
            return;
        };
        if !matches!(url.scheme(), "http" | "https")
            || !url.username().is_empty()
            || url.password().is_some()
        {
            return;
        }
        if s.member
            .as_ref()
            .is_some_and(|m| m.server() == url.origin().ascii_serialization())
            && url.path() == "/"
            && url.query().is_none()
            && let Some(id) = url.fragment().and_then(preferences::page_id)
        {
            pages::open_link(s, id, tx);
            return;
        }
        if tx.open_url_redacted(url.as_str()).is_err() {
            s.notice = Some("Could not open this link.".into());
        }
    }
}

#[cfg_attr(target_arch = "wasm32", wasm_bindgen::prelude::wasm_bindgen(start))]
pub fn start() {
    let spec = AppSpec {
        min_size: Some((320., 360.)),
        fonts: style::FONTS,
        families: style::FAMILIES,
        setup: Some(State::setup),
        poll: Some(State::poll),
        on_key: Some(State::key),
        ..AppSpec::new("Saturn Spaces", (1240., 800.), State::new, pages::render)
    };
    let app = rune_ui::App::new(spec)
        .on_focus(pages::focus)
        .on_close_request(|s, _| {
            if pages::dirty(s) {
                s.exit = Some(Exit::Close);
                rune_ui::CloseResponse::Defer
            } else {
                rune_ui::CloseResponse::Close
            }
        })
        .on_quit_request(|s, _| {
            if pages::dirty(s) {
                s.exit = Some(Exit::Quit);
                rune_ui::QuitResponse::Defer
            } else {
                rune_ui::QuitResponse::Quit
            }
        });
    #[cfg(target_arch = "wasm32")]
    let app = app
        .canvas_id("saturn-spaces")
        .full_viewport()
        .on_url_change(pages::on_url_change);
    app.run();
}

rune_ui::android_main!(start);
