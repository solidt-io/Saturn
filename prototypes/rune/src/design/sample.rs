//! An editable project with a prior revision and an unaccepted proposal.
//! All mutations are confined to this process.
use super::{Document, Proposal};
use serde_json::{Value, json};
use std::collections::BTreeMap;

#[derive(Default)]
pub struct Sample {
    projects: BTreeMap<String, Project>,
}

struct Project {
    doc: Document,
    history: BTreeMap<u64, Document>,
    proposals: BTreeMap<u64, (Proposal, Document)>,
    next: u64,
}

impl Default for Project {
    fn default() -> Self {
        let doc = Document {
            version: 2,
            html: r#"<main>
  <header>
    <strong>Saturn</strong>
    <span>Workspace</span>
  </header>
  <section id="welcome">
    <small>PROJECTS</small>
    <h1>What are you building?</h1>
    <p>Start a new chat or open a project.</p>
    <button id="create">New project</button>
  </section>
</main>"#
                .into(),
            css: r#"main {
  background: #f5f4fa;
  padding: 48px;
  height: 100%;
  color: #242135;
}
header {
  display: flex;
  justify-content: space-between;
  font-size: 24px;
}
#welcome {
  background: white;
  margin-top: 80px;
  padding: 64px;
  border-radius: 24px;
  gap: 20px;
}
small {
  color: #6751e8;
  font-weight: bold;
}
h1 { font-size: 52px; margin: 0; }
p { font-size: 26px; color: #636175; }
#create {
  background: #6751e8;
  color: white;
  font-size: 20px;
  border-radius: 12px;
  padding: 14px 26px;
}"#
            .into(),
            purposes: BTreeMap::from([(
                "create".to_owned(),
                "Open a folder and add it as a new project.".to_owned(),
            )]),
            strokes: vec![],
            components: vec![],
        };
        let mut prior = doc.clone();
        prior.version = 1;
        prior.html = prior
            .html
            .replace("What are you building?", "Your workspace");
        let mut candidate = doc.clone();
        candidate.html = candidate.html.replace("New project", "Open project");
        candidate
            .purposes
            .insert("create".into(), "Choose a project from disk.".into());
        let meta = Proposal {
            id: 1,
            session: "0".into(),
            version: doc.version,
        };
        Self {
            doc,
            history: BTreeMap::from([(1, prior)]),
            proposals: BTreeMap::from([(1, (meta, candidate))]),
            next: 2,
        }
    }
}

impl Sample {
    pub fn call(&mut self, method: &str, p: &Value) -> Result<Value, String> {
        let id = p["projectId"].as_str().ok_or("Select a project")?;
        let project = self.projects.entry(id.to_owned()).or_default();
        let proposal = || p["proposal"].as_u64().ok_or("Select a proposal");
        Ok(match method {
            "design.history" => json!(project.history.keys().rev().collect::<Vec<_>>()),
            "design.read" => {
                if let Some(revision) = p["revision"].as_u64()
                    && revision != project.doc.version
                {
                    json!(
                        project
                            .history
                            .get(&revision)
                            .ok_or("Design revision unavailable")?
                    )
                } else if p["version"] == project.doc.version {
                    Value::Null
                } else {
                    json!(project.doc)
                }
            }
            "design.proposals" => json!(
                project
                    .proposals
                    .values()
                    .rev()
                    .map(|(meta, _)| meta)
                    .collect::<Vec<_>>()
            ),
            "design.preview" => json!(
                project
                    .proposals
                    .get(&proposal()?)
                    .ok_or("Proposal unavailable")?
                    .1
            ),
            "design.dismiss" => json!(project.proposals.remove(&proposal()?).is_some()),
            "design.save" => {
                let mut doc: Document =
                    serde_json::from_value(p.clone()).map_err(|e| e.to_string())?;
                if doc.version != project.doc.version {
                    return Err("Design changed. Read the latest version before saving.".into());
                }
                doc.version += 1;
                doc.validate()?;
                if let Some(id) = p["proposal"].as_u64() {
                    project.proposals.remove(&id);
                }
                let previous = std::mem::replace(&mut project.doc, doc);
                project.history.insert(previous.version, previous);
                json!(project.doc)
            }
            "design.propose" => {
                if !p["strokes"].is_null() {
                    return Err("Proposals must preserve sketches".into());
                }
                let mut value = json!(project.doc);
                for key in ["html", "css", "version", "purposes"] {
                    if !p[key].is_null() {
                        value[key] = p[key].clone();
                    }
                }
                let doc: Document = serde_json::from_value(value).map_err(|e| e.to_string())?;
                if doc.version != project.doc.version {
                    return Err("Design changed. Read the latest version before proposing.".into());
                }
                doc.validate()?;
                let id = project.next;
                project.next += 1;
                let meta = Proposal {
                    id,
                    session: p["session"].as_str().unwrap_or("0").into(),
                    version: doc.version,
                };
                project.proposals.insert(id, (meta, doc));
                json!(id)
            }
            _ => return Err(format!("Unknown design request {method}")),
        })
    }
}
