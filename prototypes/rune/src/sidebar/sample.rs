//! Sample records go through the same protocol as live sessions. Project names
//! retain their original casing on each machine, while matching origins share one group.
use serde_json::{Value, json};

pub(super) const HOSTS: [&str; 3] = ["thor", "odin", "freja"];
pub(super) const REVIEWS: [(&str, u64); 3] = [("0", 30), ("2", 28), ("6", 24)];
const PROJECTS: [(&str, &str); 12] = [
    ("saturn", "saturn"),
    ("saturn-odin", "Saturn"),
    ("saturn-freja", "saturn"),
    ("matematik", "matematik"),
    ("wiki", "wiki"),
    ("mobile", "Saturn Mobile"),
    ("sdk", "Saturn SDK"),
    ("cli", "saturn-cli"),
    ("design", "Design"),
    ("tools", "tools"),
    ("database", "Database"),
    ("docs", "Documentation"),
];

pub(super) fn host(project: &str) -> &'static str {
    match project {
        "saturn-odin" => HOSTS[1],
        "saturn-freja" => HOSTS[2],
        _ => HOSTS[0],
    }
}

pub(super) fn terminals(id: &str) -> usize {
    match id {
        "0" => 2,
        "4" => 1,
        _ => 0,
    }
}

pub fn projects() -> Vec<Value> {
    PROJECTS
        .iter()
        .enumerate()
        .map(|(i, (id, name))| {
            let repo = if i < 3 { "saturn" } else { id };
            json!({
                "id": id, "name": name, "createdAt": i, "wiki": null,
                "repos": [{"name": repo, "path": format!("/sample/{repo}"), "remote": format!("https://example.test/dev/{repo}.git")}]
            })
        })
        .collect()
}

// The first eleven rows are the visible threads. The remaining projects let us exercise
// scrolling, project filtering and the single working thread outside the initial viewport.
const THREADS: &[(&str, &str, &str, &str)] = &[
    (
        "saturn",
        "Få forberedet llm wiki og pr auto hvis man slår llm wiki ti…",
        "saturn/f-forberedet-llm-wiki-og",
        "codex",
    ),
    (
        "saturn",
        "for det første kan jeg åbenbart ikke åbne en samtale",
        "saturn/for-det-frste-kan-jeg",
        "codex-privat",
    ),
    (
        "saturn",
        "prøv og se forskellen på en chat fra hver maskine",
        "saturn/prv-og-se-forskellen-p",
        "claude",
    ),
    (
        "saturn",
        "virker vores chat modul ikke til alle agenter?",
        "saturn/virker-vores-chat-modul-ikke",
        "codex-privat",
    ),
    (
        "saturn-odin",
        "Lokal ansigtsgenkendelse til login",
        "main",
        "claude",
    ),
    (
        "saturn",
        "kan vi ikke gøre sådan vi kan håndtere flere profiler?",
        "saturn/kan-vi-ikke-gre-sdan",
        "codex",
    ),
    (
        "saturn",
        "kan vi fikse sådan at når den skifter tråd",
        "saturn/kan-vi-fikse-sdan-at",
        "codex",
    ),
    (
        "saturn",
        "okay jeg er ikke særlig vil med den løsning",
        "saturn/okay-jeg-er-ikke-srlig",
        "claude",
    ),
    (
        "saturn-odin",
        "Orkestrator med voice mode",
        "main",
        "claude",
    ),
    ("saturn-odin", "Salgsside og produkttema", "main", "claude"),
    (
        "saturn-odin",
        "Tværplatforms password manager",
        "main",
        "claude",
    ),
    (
        "mobile",
        "Synkroniser tråde mellem enheder",
        "mobile/sync",
        "codex",
    ),
    ("mobile", "Notifikationer på mobilen", "main", "claude"),
    (
        "mobile",
        "Genoptag arbejdet på telefonen",
        "mobile/continue",
        "codex",
    ),
    ("sdk", "Dokumentér plugin API'et", "sdk/docs", "codex"),
    ("sdk", "Projektoversigt", "main", "claude"),
    ("sdk", "Eksempel på workspace", "sdk/example", "codex"),
    ("cli", "Hjælp til kommandolinjen", "main", "claude"),
    ("cli", "Vis aktive sessioner", "cli/sessions", "codex"),
    ("cli", "Farver i terminalen", "cli/colors", "claude"),
    ("cli", "Fjernforbindelser", "main", "codex"),
    ("design", "Tastaturgenveje", "main", "claude"),
    ("design", "Tilgængelighed i dialoger", "main", "codex"),
    ("design", "Temaer til editoren", "theme", "claude"),
    ("tools", "Styring af arbejdsmapper", "main", "codex"),
    ("tools", "Søgning i filer", "search", "claude"),
    ("tools", "Test af shell-integration", "main", "codex"),
    (
        "database",
        "Vis relationer mellem tabeller",
        "db/relations",
        "claude",
    ),
    ("database", "Gem seneste forespørgsel", "main", "codex"),
    ("database", "Vis resultater som tabel", "db/table", "claude"),
    ("database", "SQLite migrations", "main", "codex"),
];

fn row(i: usize, project: &str, title: &str, branch: &str, agent: &str, archived: bool) -> Value {
    let codex = agent.starts_with("codex");
    let last = super::now()
        - if i == 0 {
            0
        } else {
            3 * 86_400_000 + i as i64 * 60_000
        };
    let repo = if project.starts_with("saturn") {
        "saturn"
    } else {
        project
    };
    json!({
        "id": i.to_string(), "projectId": project, "repo": repo, "branch": branch,
        "cwd": format!("/sample/{repo}"), "kind": "agent", "agent": agent,
        "model": if codex { "gpt-6.3-astra" } else { "claude-opus-4-7" },
        "effort": if codex { "low" } else { "default" }, "command": [],
        "title": title, "titleLocked": true, "status": if i == 11 { "running" } else { "idle" },
        "exitCode": null, "archived": archived, "createdAt": last - ((i * 13) % 17) as i64 * 60_000,
        "lastActivity": last, "prompt": null, "settledAt": archived.then_some(last), "summaryPath": null,
        "view": "chat", "driver": if codex { "codex" } else { "claude" }, "ref": null, "access": "auto", "parentId": null
    })
}

pub fn sessions() -> Vec<Value> {
    THREADS
        .iter()
        .enumerate()
        .map(|(i, &(project, title, branch, agent))| row(i, project, title, branch, agent, false))
        .collect()
}

pub fn settled() -> Vec<Value> {
    (100..139)
        .map(|id| {
            row(
                id,
                "saturn",
                &format!("Tidligere Saturn-tråd {}", id - 99),
                "main",
                "codex",
                true,
            )
        })
        .collect()
}
