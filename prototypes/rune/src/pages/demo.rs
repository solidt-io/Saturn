//! In-memory RPC fixture for the sample window. Never opens a database or
//! contacts a configured host. The same completion code runs as in live mode.
use super::*;

pub(super) struct Demo {
    tasks: Vec<Value>,
    sequence: u64,
    pub(super) docs: docs::Memory,
    team: spaces::Sample,
    pub(super) bots: Vec<Value>,
    pub(super) files: BTreeMap<String, Value>,
    pub(super) wiki: Value,
    approvals: Vec<u64>,
    history:BTreeMap<String,Vec<Value>>,
    reviewers:BTreeMap<u64,Vec<Value>>,
}

impl Default for Demo {
    fn default() -> Self {
        let mut demo = Self {
            tasks: vec![],
            sequence: 0,
            docs: docs::Memory::default(),
            team: spaces::Sample::default(),
            bots: vec![],
            files: BTreeMap::new(),
            wiki: json!({"exists":true,"path":"/sample/wiki","isGit":true,"commits":3,"sync":{},"maintainer":{}}),
            approvals: vec![],
            history: BTreeMap::new(),
            reviewers: BTreeMap::new(),
        };
        for (project, title, status, area, tag, priority) in [
            (
                "saturn",
                "Make the workspace layout scriptable",
                "doing",
                "Workspace",
                "Rune",
                "high",
            ),
            (
                "saturn",
                "Review changes before merging",
                "review",
                "Automation",
                "Git",
                "high",
            ),
            (
                "saturn",
                "Link the project wiki to new threads",
                "backlog",
                "Knowledge",
                "Wiki",
                "medium",
            ),
            (
                "saturn",
                "Share branch status across machines",
                "backlog",
                "Automation",
                "Git",
                "low",
            ),
            (
                "saturn",
                "Restore editor tabs on restart",
                "done",
                "Workspace",
                "Editor",
                "medium",
            ),
            (
                "saturn",
                "Add keyboard navigation to task cards",
                "backlog",
                "Workspace",
                "Accessibility",
                "low",
            ),
            (
                "mobile",
                "Read a conversation from another machine",
                "doing",
                "Sync",
                "Mobile",
                "medium",
            ),
        ] {
            let subtasks = match demo.sequence {
                0 => vec!["Reload ui.rn after a change", "Preserve the unsent draft"],
                1 => vec!["Confirm the test run"],
                _ => vec![],
            };
            demo.create(
                &json!({"project":project,"title":title,"status":status,"module":area,
                "labels":[tag],"priority":priority,"subtasks":subtasks}),
            );
        }
        for (path, text) in [
            (
                "AGENTS.md",
                "# Working in Saturn\n\nRead the project notes and run relevant tests before handing back a change.",
            ),
            (
                "Workspace.md",
                "# Workspace\n\nEdit `ui.rn` to change the navigation and pane layout.\n\n- Keep an unsent draft\n- Reload the interface",
            ),
            (
                "skills/review/SKILL.md",
                "---\nname: review\ndescription: Check a local change\n---\n\n# Review\n\nRead the diff and run relevant tests.",
            ),
        ] {
            demo.files
                .insert(path.into(), json!({"path":path,"text":text,"updatedAt":1}));
        }
        demo.bots = vec![
            json!({"id":"review","projectId":"saturn","name":"Release reviewer","agent":"codex","model":"gpt-6.3-astra",
                "instructions":"Review pending changes and flag risks before merging.","task":"Review the latest changes","intervalHours":0,"threads":["0"]}),
            json!({"id":"wiki","projectId":"saturn","name":"Wiki gardener","agent":"claude","model":"",
                "instructions":"Turn decisions from completed threads into concise notes.","task":"Draft a wiki update","intervalHours":0,"threads":[]}),
        ];
        demo
    }
}
impl Demo {
    fn create(&mut self, p: &Value) -> String {
        self.sequence += 1;
        let project = p["project"].as_str().unwrap_or("saturn");
        let id = self.sequence.to_string();
        let key = format!("{project}/{id}");
        let mut row = json!({"id":id,"projectId":project,"ref":key,"status":"backlog","column":"backlog",
            "body":"","subtasks":[],"labels":[],"blockedBy":[],"waitingOn":[],"updatedAt":self.sequence,
            "path":format!("{project}/tasks/{id}.md")});
        patch(&mut row, p);
        self.tasks.push(row);
        self.refresh();
        key
    }
    fn refresh(&mut self) {
        let done: Vec<_> = self
            .tasks
            .iter()
            .filter(|x| x["status"] == "done")
            .map(|x| x["ref"].clone())
            .collect();
        for row in &mut self.tasks {
            let waiting: Vec<_> = row["blockedBy"]
                .as_array()
                .into_iter()
                .flatten()
                .filter(|v| !done.contains(v))
                .cloned()
                .collect();
            row["column"] = if waiting.is_empty() {
                row["status"].clone()
            } else {
                json!("blocked")
            };
            row["waitingOn"] = waiting.into();
        }
    }
    fn find(&mut self, key: &str) -> Result<&mut Value> {
        self.tasks
            .iter_mut()
            .find(|r| r["ref"] == key)
            .ok_or_else(|| anyhow::anyhow!("Task no longer exists"))
    }
}
fn patch(row: &mut Value, p: &Value) {
    for key in [
        "title",
        "module",
        "labels",
        "priority",
        "due",
        "workType",
        "status",
        "body",
        "blockedBy",
    ] {
        if let Some(value) = p.get(key) {
            row[key] = if value == "" && key != "body" {
                Value::Null
            } else {
                value.clone()
            };
        }
    }
    let mut body = row["body"]
        .as_str()
        .unwrap_or_default()
        .trim_end()
        .to_owned();
    for line in p
        .get("subtasks")
        .or_else(|| p.get("addSubtasks"))
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        if !body.is_empty() {
            body.push('\n');
        }
        body.push_str("- [ ] ");
        body.push_str(line.as_str().unwrap_or_default());
    }
    let subs = body
        .lines()
        .filter_map(|line| {
            let done = line.starts_with("- [x] ") || line.starts_with("- [X] ");
            (done || line.starts_with("- [ ] ")).then(|| (&line[6..], done))
        })
        .enumerate()
        .map(|(i, (text, done))| {
            let old = &row["subtasks"][i];
            let session = if old["text"] == text {
                old["sessionId"].clone()
            } else {
                Value::Null
            };
            json!({"index":i,"text":text,"done":done,"review":false,"sessionId":session,"notes":[]})
        })
        .collect::<Vec<_>>();
    row["body"] = body.into();
    row["subtasks"] = subs.into();
}

fn board(demo: &mut Demo, method: &str, p: &Value) -> Result<Value> {
    let id = p["ref"].as_str().unwrap_or_default();
    match method {
        "board.list" => return Ok(json!(demo.tasks)),
        "board.history"=>return Ok(json!(demo.history.get(id).cloned().unwrap_or_default())),
        "board.create" => {
            let key = demo.create(p);
            demo.history.insert(key.clone(),vec![json!({"at":chrono::Local::now().timestamp_millis(),"changes":["Task created"]})]);
            return Ok(demo.find(&key)?.clone());
        }
        "board.update" => patch(demo.find(id)?, p),
        "board.remove" => {
            demo.history.remove(id);
            demo.tasks.retain(|x| x["ref"] != id);
            demo.refresh();
            return Ok(Value::Null);
        }
        "board.subtask" => {
            let row = demo.find(id)?;
            let index = p["index"].as_u64().unwrap_or_default() as usize;
            ensure!(row["subtasks"][index].is_object(), "Unknown checklist item");
            row["subtasks"][index]["done"] = p["done"].clone();
            let mut marks = row["subtasks"].as_array().into_iter().flatten();
            let mut body = String::new();
            for line in row["body"].as_str().unwrap_or_default().lines() {
                if !body.is_empty() {
                    body.push('\n');
                }
                if (line.starts_with("- [ ] ")
                    || line.starts_with("- [x] ")
                    || line.starts_with("- [X] "))
                    && let Some(v) = marks.next()
                {
                    body.push_str(if v["done"] == true {
                        "- [x] "
                    } else {
                        "- [ ] "
                    });
                    body.push_str(&line[6..]);
                } else {
                    body.push_str(line);
                }
            }
            row["body"] = body.into();
        }
        _ => bail!("Unknown sample method {method}"),
    }
    let change=if method=="board.subtask"{"Checklist updated"}else{"Task updated"};
    demo.history.entry(id.into()).or_default().insert(0,json!({"at":chrono::Local::now().timestamp_millis(),"changes":[change]}));
    demo.refresh();
    demo.sequence += 1;
    let version = demo.sequence;
    let row = demo.find(id)?;
    row["updatedAt"] = json!(version);
    Ok(row.clone())
}

fn thread(s: &mut State, p: Value) -> Result<Value> {
    let memory = s
        .memory
        .as_mut()
        .ok_or_else(|| anyhow::anyhow!("No local fixture"))?;
    let (answer, event) = memory.call("sessions.create", &p);
    s.replies.extend(event);
    answer.map_err(anyhow::Error::msg)
}
pub(super) fn respond(s: &mut State, method: &str, p: &Value) -> Result<Value> {
    ensure!(s.sample, "Sample data requested in a live window");
    let demo = s.pages.demo.get_or_insert_with(Demo::default);
    match method {
        "forge.get" => {
            let items=[(30,"Link wiki updates to pull requests","review"),(28,"Restore a workspace on another machine","review"),
                (24,"Keep the active thread across reloads","review"),(23,"Add a keyboard shortcut to create tasks","pr"),
                (17,"Group thread results by repository","issue")]
                .into_iter().map(|(number,title,kind)|json!({
                    "kind":kind,"number":number,"title":title,"forge":"sample","repo":"dev/saturn","author":"Saturn",
                    "url":format!("https://example.test/dev/saturn/pull/{number}"),"updatedAt":number,"fork":false,
                    "base":"main","branch":format!("saturn/change-{number}"),"draft":false,"labels":[],
                    "review":demo.approvals.contains(&number).then_some("approved"),
                    "ci":"success","additions":18,"deletions":3
                })).collect::<Vec<_>>();
            Ok(
                json!({"accounts":[{"id":"sample","kind":"github","host":"example.test","user":"Saturn"}],
                "loading":false,"repos":[
                    {"forge":"sample","name":"dev/saturn","url":"https://example.test/dev/saturn","cloneUrl":"https://example.test/dev/saturn.git","pushedAt":1,"projectId":"saturn","attention":3},
                    {"forge":"sample","name":"dev/platform","url":"https://example.test/dev/platform","cloneUrl":"https://example.test/dev/platform.git","pushedAt":0,"attention":0}
                ],"items":items}),
            )
        }
        "forge.detail" => Ok(
            json!({"body":"This change connects project documentation to an active Saturn thread.",
            "head":"0123456789abcdef","reviewers":demo.reviewers.get(&p["number"].as_u64().unwrap_or_default()).cloned().unwrap_or_default(),
            "comments":[{"author":"Reviewer","body":"Please check that reloading keeps the active draft."}],
            "commits":[{"author":"Contributor","message":"Keep draft state on layout reload"}]}),
        ),
        "forge.patch" => Ok(json!(
            "diff --git a/ui.rn b/ui.rn\n--- a/ui.rn\n+++ b/ui.rn\n@@ -1 +1,2 @@\n ui::nav(\"board\", \"Tasks\", \"tasks\");\n+ui::nav(\"wiki\", \"LLM Wiki\", \"wiki\");"
        )),
        "forge.reviewerCandidates"=>Ok(json!({"candidates":[{"login":"alex","team":false,"name":"Alex"},{"login":"platform","team":true,"name":"Platform"}],"warnings":[]})),
        "forge.setReviewers"=>{
            let people=demo.reviewers.entry(p["number"].as_u64().unwrap_or_default()).or_default();
            for entry in p["reviewers"].as_array().into_iter().flatten(){
                people.retain(|person|person!=entry);
                if p["requested"]==true {people.push(entry.clone());}
            }
            Ok(Value::Null)
        }
        "forge.workspace"=>{
            let diff=respond(s,"forge.patch",p)?;
            let session=thread(s,json!({"projectId":"saturn","kind":"shell","title":format!("Review #{}",p["number"])}))?;
            Ok(json!({"session":session,"diff":diff,"head":"0123456789abcdef","dirty":false}))
        }
        "forge.clone"=>{
            let repo=p["repo"].as_str().unwrap_or_default();
            let memory=s.memory.as_mut().ok_or_else(||anyhow::anyhow!("No local fixture"))?;
            let (answer,event)=memory.call("projects.clone",&json!({"url":repo}));
            s.replies.extend(event);
            answer.map_err(anyhow::Error::msg)
        }
        "forge.approve" => {
            demo.approvals
                .push(p["number"].as_u64().unwrap_or_default());
            Ok(Value::Null)
        }
        "forge.open" => {
            Ok(json!({"session":thread(s,json!({"title":format!("Review #{}",p["number"])}))?}))
        }
        "board.send" => {
            let key = p["ref"].as_str().unwrap_or_default();
            let index = p["index"].as_u64().unwrap_or_default() as usize;
            let row = demo.find(key)?;
            ensure!(row["subtasks"][index].is_object(), "Unknown checklist item");
            let args = json!({"title":row["subtasks"][index]["text"],"projectId":row["projectId"],"agent":p["agent"]});
            let session = thread(s, args)?;
            let row = s.pages.demo.as_mut().unwrap().find(key)?;
            row["subtasks"][index]["sessionId"] = session["id"].clone();
            Ok(json!({"task":row,"session":session}))
        }
        "bots.list" => Ok(json!(demo.bots)),
        "bots.save" => {
            let mut item = p.clone();
            if let Some(old) = demo.bots.iter_mut().find(|row| row["id"] == p["id"]) {
                item["threads"] = old["threads"].clone();
                *old = item.clone();
            } else {
                demo.sequence += 1;
                item["id"] = json!(format!("bot-{}", demo.sequence));
                item["threads"] = json!([]);
                demo.bots.push(item.clone());
            }
            Ok(item)
        }
        "bots.delete" => {
            demo.bots.retain(|b| b["id"] != p["id"]);
            Ok(json!(true))
        }
        "bots.run" => {
            let index = demo
                .bots
                .iter()
                .position(|row| row["id"] == p["id"])
                .ok_or_else(|| anyhow::anyhow!("Bot not found"))?;
            let bot = &demo.bots[index];
            let title = p["task"]
                .as_str()
                .filter(|t| !t.is_empty())
                .or_else(|| bot["task"].as_str())
                .unwrap_or_default();
            ensure!(!title.is_empty(), "Give the bot a task");
            let args = json!({"projectId":if bot["orchestrator"]==true {"saturn"} else {bot["projectId"].as_str().unwrap_or("saturn")},
                "title":title,"agent":bot["agent"],"model":bot["model"]});
            let session = thread(s, args)?;
            s.pages.demo.as_mut().unwrap().bots[index]["threads"] = json!([session["id"]]);
            Ok(session)
        }
        "board.docs" => demo.docs.respond(p["project"].as_str().unwrap_or_default(),&p["request"]),
        "hub.docs" => demo.docs.respond("shared",p),
        "hub.settings" | "hub.issues" => demo.team.respond(method,p),
        "wiki.maintain" => {
            ensure!(demo.wiki["maintainer"]["run"].is_string(), "Set up wiki maintenance first");
            let session=thread(s,json!({"projectId":"saturn","title":"Wiki maintenance","agent":"codex"}))?;
            let wiki=&mut s.pages.demo.as_mut().unwrap().wiki;
            wiki["maintainer"]["lastSession"]=session["id"].clone();
            wiki["maintainer"]["lastRun"]=chrono::Local::now().timestamp_millis().into();
            Ok(session)
        }
        _ if method.starts_with("wiki.") => wiki::demo(demo, method, p),
        _ if method.starts_with("board.") => board(demo, method, p),
        _ => bail!("Unknown sample method {method}"),
    }
}
