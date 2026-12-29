//! Searchable agent and model menu shared by wiki settings and bot profiles.
//! Agent lists are snapshots from the daemon hosting the feature.
use super::*;
use saturn_base::protocol::AgentDef;

#[derive(Default)]
pub(super) struct Catalog {
    pub agents: Vec<AgentDef>,
    pub loaded: bool,
    picker: bool,
    search: TextEdit,
    request: u64,
    problem: Option<String>,
}

type Select = fn(&mut State) -> &mut Catalog;
type Pick = fn(&mut State, &str, &str);

impl Catalog {
    pub fn load(
        s: &mut State,
        host: &str,
        select: Select,
        include: fn(&AgentDef) -> bool,
        ready: fn(&mut State),
    ) {
        s.pages.next += 1;
        let request = s.pages.next;
        select(s).request = request;
        s.request(host, "agents.list", json!({}), move |s, result, _| {
            let m = select(s);
            if m.request != request {
                return;
            }
            m.loaded = true;
            match result
                .and_then(|v| serde_json::from_value::<Vec<AgentDef>>(v).map_err(|e| e.to_string()))
            {
                Ok(items) => {
                    m.agents = items.into_iter().filter(include).collect();
                    m.agents.sort_by_key(|a| a.installed == Some(false));
                    m.problem = None;
                }
                Err(e) => {
                    m.agents.clear();
                    m.problem = Some(e);
                }
            }
            ready(s);
        });
    }
    pub fn close(&mut self) {
        self.picker = false;
        self.search.clear();
    }
    pub fn menu(
        &self,
        t: &Appearance,
        prefix: &'static str,
        agent: &str,
        model: &str,
        select: Select,
        pick: Pick,
    ) -> El {
        let caption = match (agent, model) {
            ("", _) => "Choose agent and model".to_owned(),
            (_, "") => format!("{agent}  ·  Default model"),
            _ => format!("{agent}  ·  {model}"),
        };
        let menu = col().w_full().gap(6.).child(
            button(t, format!("{prefix}-picker"), &caption, self.picker)
                .w_full()
                .on_press(move |s: &mut State, tx: &mut Tx| {
                    let m = select(s);
                    if m.picker {
                        m.close()
                    } else {
                        m.picker = true;
                        tx.focus(format!("{prefix}-search"), false);
                    }
                }),
        );
        if let Some(problem) = &self.problem {
            return menu.child(label(problem, 12., 400., t.error).wrap());
        }
        if !self.picker {
            return menu;
        }
        let mut list = col()
            .w_full()
            .max_h(158.)
            .scroll(ScrollSpec::default())
            .key(format!("{prefix}-models"));
        let query = self.search.text.trim().to_lowercase();
        let mut found = 0;
        for a in &self.agents {
            let matches = a.name.to_lowercase().contains(&query);
            for (ix, id) in std::iter::once("")
                .chain(
                    a.models
                        .iter()
                        .map(String::as_str)
                        .filter(|m| !m.is_empty()),
                )
                .enumerate()
            {
                if !matches && !id.to_lowercase().contains(&query) {
                    continue;
                }
                let title = format!(
                    "{}  ·  {}{}",
                    a.name,
                    if id.is_empty() { "Default" } else { id },
                    if a.installed == Some(false) {
                        "  ·  Not installed"
                    } else {
                        ""
                    }
                );
                let selected = a.name == agent && id == model;
                let id = id.to_owned();
                let name = a.name.clone();
                list = list.child(
                    button(t, format!("{prefix}-{}-{ix}", name), &title, selected)
                        .w_full()
                        .on_press(move |s: &mut State| {
                            let m = select(s);
                            if !m.agents.iter().any(|a| {
                                a.name == name && (id.is_empty() || a.models.contains(&id))
                            }) {
                                return;
                            }
                            m.close();
                            pick(s, &name, &id);
                        }),
                );
                found += 1;
            }
        }
        if found == 0 {
            list = list.child(note(
                t,
                "No matching models. Enter a custom model ID below.",
            ));
        }
        menu.child(input(
            t,
            &format!("{prefix}-search"),
            "Find an agent or model",
            &self.search,
            move |s| &mut select(s).search,
        ))
        .child(list)
    }
}
