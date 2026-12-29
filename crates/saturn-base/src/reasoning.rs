//! Picking reasoning levels when a legacy CLI does not publish a catalogue.
//! A provider package always supplies its own per-model choices.
use crate::protocol::{AgentDef, ChatDriver, Effort};
use regex::Regex;
use std::sync::LazyLock;

impl AgentDef {
    pub fn effort_options(&self, model: &str) -> &[Effort] {
        let model = model.trim();
        if self.chat == Some(ChatDriver::Provider) {
            if !self.provider.as_ref().is_some_and(|p| p.has("effort")) {
                return &[];
            }
            return self.efforts.get(model).map_or(&[], Vec::as_slice);
        }
        // An explicitly empty list is authoritative too.
        self.efforts.get(model)
            .or_else(|| self.efforts.get(&model.to_ascii_lowercase()))
            .map_or_else(|| Effort::fallback(self.chat,model), Vec::as_slice)
    }
}

impl Effort {
    pub fn fallback(driver: Option<ChatDriver>, model: &str) -> &'static [Self] {
        use Effort::*;
        const BASE:&[Effort] = &[Low, Medium, High, Xhigh, Max];
        static CLAUDE_46:LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(opus|sonnet)[ -]4[.-]6").unwrap());
        static CLAUDE:LazyLock<Regex> = LazyLock::new(|| Regex::new(
            r"^(opus|sonnet|fable|haiku)$|fable[ -]5|opus[ -](5|4[.-][78])|sonnet[ -]5|haiku[ -]5[.-]5"
        ).unwrap());
        static GPT6:LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^gpt-6(\.[0-9]+)?-(astra|sol|terra|luna)$").unwrap());

        let lower = model.trim().to_ascii_lowercase();
        let id = lower.strip_suffix("[1m]").unwrap_or(&lower);
        match driver {
            Some(ChatDriver::Pi) => BASE,
            Some(ChatDriver::Claude) if CLAUDE_46.is_match(id) => &[Low, Medium, High, Max],
            Some(ChatDriver::Claude) if id.is_empty() || CLAUDE.is_match(id) => BASE,
            Some(ChatDriver::Codex) if id == "gpt-6.3-astra" => &[Low, Medium, High, Xhigh, Max, Ultra, Persistent],
            Some(ChatDriver::Codex) if id.is_empty() => BASE,
            Some(ChatDriver::Codex) if GPT6.is_match(id) => {
                if id.ends_with("-luna") { BASE } else { &[Low, Medium, High, Xhigh, Max, Ultra] }
            }
            _ => &[],
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use Effort::*;

    #[test]
    fn exact_catalogue_overrides_every_legacy_fallback() {
        let mut a=crate::config::default_agents().into_iter().find(|a|a.chat==Some(ChatDriver::Codex)).unwrap();
        assert!(a.effort_options(" GPT-6.3-Astra ").contains(&Persistent));
        assert!(a.effort_options("gpt-6.2-sol").contains(&Ultra));
        assert!(!a.effort_options("gpt-6.2-sol").contains(&Persistent));
        assert!(!a.effort_options("gpt-6.2-luna").contains(&Ultra));
        assert!(a.effort_options("unknown").is_empty());
        a.efforts.insert("gpt-6.3-astra".into(),vec![]);
        assert!(a.effort_options("gpt-6.3-astra").is_empty());
        a.efforts.insert("gpt-6.2-sol".into(),vec![Low]);
        assert_eq!(a.effort_options("GPT-6.2-SOL"),[Low]);
    }

    #[test]
    fn fallback_does_not_infer_package_capabilities_from_the_alias(){
        for driver in [ChatDriver::Provider,ChatDriver::Acp] {
            assert!(Effort::fallback(Some(driver),"gpt-6.3-astra").is_empty());
            assert!(Effort::fallback(Some(driver),"opus").is_empty());
        }
        let claude=|id:&str| Effort::fallback(Some(ChatDriver::Claude),id);
        assert!(claude("claude-opus-5-5[1m]").contains(&Xhigh));
        assert!(!claude("Sonnet 4.6").contains(&Xhigh));
        assert!(claude("haiku-4-5").is_empty());
        assert!(!Effort::fallback(Some(ChatDriver::Pi),"any").contains(&Ultra));
    }
}
