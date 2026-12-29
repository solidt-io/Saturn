use super::*;

/// Locale tags are passed to platform speech APIs. Do not copy arbitrary
/// provider metadata into settings or platform command arguments.
pub fn valid(tag: &str) -> bool {
    let mut parts = tag.split('-');
    tag.len() <= 40
        && parts.next().is_some_and(|language| {
            (2..=3).contains(&language.len()) && language.bytes().all(|v| v.is_ascii_alphabetic())
        })
        && parts.all(|segment| {
            (1..=8).contains(&segment.len()) && segment.bytes().all(|c| c.is_ascii_alphanumeric())
        })
}

#[derive(Default)]
pub struct Languages {
    pub id: Option<String>,
    pub supported: BTreeSet<String>,
    pub installed: BTreeSet<String>,
}

impl State {
    pub fn languages(&mut self, download: bool) {
        if self.hidden
            || self.page != Page::Workspace
            || self.tools.screen != tools::Screen::Settings
        {
            return;
        }
        let language = language(&self.saved.preferences.language);
        if download && (!cfg!(any(target_os = "android", test)) || !valid(language)) {
            return;
        }
        let id = ticket();
        let kind = if download {
            "downloadSpeech"
        } else {
            "voiceLanguages"
        };
        if host::post(json!({"kind":kind,"id":id,"language":language})) {
            self.capture.languages.id = Some(id);
        } else {
            self.message = Some("Phone recognition is unavailable.".into());
        }
    }

    pub(super) fn language_result(
        &mut self,
        id: String,
        available: Vec<String>,
        installed: Vec<String>,
        download: Option<bool>,
    ) {
        let languages = &mut self.capture.languages;
        if languages.id.as_ref() != Some(&id) {
            return;
        }
        languages.id = None;
        if self.hidden
            || self.page != Page::Workspace
            || self.tools.screen != tools::Screen::Settings
        {
            return;
        }
        if let Some(ok) = download {
            self.message = Some(
                if ok {
                    "Requested the language pack. Refresh phone languages after Android finishes."
                } else {
                    "Language download unavailable. Check your device speech settings."
                }
                .into(),
            );
            return;
        }
        let tags = |items: Vec<String>| {
            items
                .into_iter()
                .filter(|v| valid(v))
                .take(512)
                .collect::<BTreeSet<_>>()
        };
        languages.supported = tags(available);
        languages.installed = tags(installed);
        languages
            .supported
            .extend(languages.installed.iter().cloned());
        if languages.supported.is_empty() {
            self.message = Some(
                "The speech service did not list its languages. You can still select a locale."
                    .into(),
            );
        }
    }
}
