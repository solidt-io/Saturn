//! Small, disconnected fixture for the sample window. Real Hub behavior is
//! exercised by bench/spaces.py with two keys and a standalone server.
use super::{
    issues::{Board, Issue},
    *,
};

pub(in crate::pages) struct Team {
    board: Board,
    comments: Vec<Value>,
    activity: Vec<(u64, Value)>,
    revision: u64,
}

impl Default for Team {
    fn default() -> Self {
        let mut board = Board {
            organization: "Saturn team".into(),
            members: vec!["Ada".into(), "Noah".into()],
            ..Default::default()
        };
        for (i, (stage, title)) in [
            ("doing", "Publish the onboarding guide"),
            ("ready", "Make quick actions easier to discover"),
            ("backlog", "Plan the next developer demo"),
            ("review", "Check the release notes"),
            ("done", "Send the meeting agenda"),
        ]
        .into_iter()
        .enumerate()
        {
            let mut item = Issue::new(stage);
            item.id = i as u64 + 1;
            item.version = 1;
            item.title = title.into();
            item.assignee = board.members[i % 2].clone();
            item.labels = vec![if i % 2 == 0 { "Docs" } else { "Product" }.into()];
            board.issues.push(item);
        }
        Self {
            board,
            comments: vec![],
            activity: vec![],
            revision: 1,
        }
    }
}
impl Team {
    pub fn respond(&mut self, method: &str, p: &Value) -> Result<Value> {
        if method == "hub.settings" {
            return Ok(
                json!({"joined":null,"enabled":true,"organization":self.board.organization,"members":self.board.members}),
            );
        }
        let board = &mut self.board;
        board.comments.clear();
        board.activity.clear();
        let now = chrono::Utc::now().timestamp_millis();
        match p["action"].as_str() {
            Some("save") => {
                let mut issue: Issue = serde_json::from_value(p["issue"].clone())?;
                if issue.id == 0 {
                    issue.id = board.issues.iter().map(|x| x.id).max().unwrap_or_default() + 1;
                } else {
                    ensure!(
                        board
                            .issues
                            .iter()
                            .any(|x| x.id == issue.id && x.version == issue.version),
                        "Issue changed"
                    );
                    board.issues.retain(|r| r.id != issue.id);
                }
                issue.version += 1;
                self.activity.push((issue.id,json!({"version":issue.version,"author":"Ada","created":now,"summary":"Saved issue"})));
                board.issues.insert(0, issue);
                self.revision += 1;
            }
            Some("comment" | "thread") => {
                let issue = p["issue"].as_u64().unwrap_or_default();
                if p["action"] == "comment" {
                    self.comments
                        .push(json!({"issue":issue,"author":"Ada","created":now,"body":p["body"]}));
                    self.revision += 1;
                }
                board.comments = self
                    .comments
                    .iter()
                    .filter(|x| x["issue"] == issue)
                    .cloned()
                    .collect();
                board.activity = self
                    .activity
                    .iter()
                    .filter(|(id, _)| *id == issue)
                    .map(|(_, x)| x.clone())
                    .collect();
            }
            Some("list" | "poll") => {}
            _ => bail!("Unknown sample issue action"),
        }
        board.revision = self.revision.to_string();
        Ok(serde_json::to_value(board)?)
    }
}
