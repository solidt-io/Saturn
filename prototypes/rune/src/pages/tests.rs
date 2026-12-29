use super::*;
use rune_ui::{Env, Key, KeyEvent, Runtime};

fn window() -> Runtime<State> {
    let state = State::from_options(crate::Options {
        bundled: true,
        ..Default::default()
    });
    let mut rt = Runtime::new(
        state,
        crate::view::render,
        (1440., 900.),
        Env {
            system_dark: true,
            scale: 1.,
        },
    );
    for bytes in crate::style::FONTS {
        rt.add_static_font(bytes);
    }
    let (sans, mono) = crate::style::FAMILIES;
    rt.set_font_families(sans, mono);
    rt.poll = Some(State::poll);
    rt.frame(0.);
    rt.frame(0.02);
    rt
}
fn click(rt: &mut Runtime<State>, key: &str) {
    let (x, y) = rt.find(key).unwrap_or_else(|| panic!("Missing {key}"));
    rt.pointer_down(x, y);
    rt.pointer_up(x, y);
    rt.update(|_, tx| tx.instant());
    rt.frame(0.02);
    assert!(rt.state.error.is_none(), "{:?}", rt.state.error);
}
fn type_in(rt: &mut Runtime<State>, text: &str) {
    rt.key(KeyEvent {
        key: Key::Text(text.into()),
        mods: Default::default(),
    });
    rt.frame(0.02);
}

#[test]
fn task_changes_stay_in_sample_and_survive_navigation() {
    let mut rt = window();
    click(&mut rt, "rail-link-0");
    assert_eq!(rt.state.page, "tasks");
    click(&mut rt, "task-create");
    type_in(&mut rt, "Verify reload");
    click(&mut rt, "task-status-doing");
    click(&mut rt, "task-add-subtasks");
    type_in(&mut rt, "Check the draft");
    click(&mut rt, "task-save");
    let rows = demo::respond(&mut rt.state, "board.list", &json!({})).unwrap();
    let id = rows
        .as_array()
        .unwrap()
        .iter()
        .find(|t| t["title"] == "Verify reload")
        .unwrap()["ref"]
        .as_str()
        .unwrap();
    click(&mut rt, &format!("task-card-{id}"));
    click(&mut rt, "subtask-check-0");
    click(&mut rt, "task-status-review");
    click(&mut rt, "task-save");
    click(&mut rt, "tasks-back");
    click(&mut rt, "rail-link-0");
    click(&mut rt, "tasks-nav-archive");
    let rows = demo::respond(&mut rt.state, "board.list", &json!({})).unwrap();
    let item = rows
        .as_array()
        .unwrap()
        .iter()
        .find(|t| t["ref"] == id)
        .unwrap();
    assert_eq!(item["column"], "review");
    assert_eq!(item["subtasks"][0]["done"], true);
    assert!(rt.find(&format!("task-card-{id}")).is_some());
    assert!(rt.state.client.is_none());
}

#[test]
fn wiki_and_skills_preserve_drafts_and_versions() {
    let mut rt = window();
    click(&mut rt, "rail-link-3");
    click(&mut rt, "wiki-file-Workspace.md");
    click(&mut rt, "wiki-write");
    type_in(&mut rt, "Draft");
    click(&mut rt, "rail-link-4");
    click(&mut rt, "wiki-file-AGENTS.md");
    click(&mut rt, "rail-link-3");
    assert!(rt.find("wiki-text").is_some());
    click(&mut rt, "wiki-save");
    let file = &rt.state.pages.demo.as_ref().unwrap().files["Workspace.md"];
    assert_eq!(file["updatedAt"], 2);
    assert!(file["text"].as_str().unwrap().contains("Draft"));
}

#[test]
fn navigation_removed_by_script_does_not_load_a_page() {
    let mut rt = window();
    rt.update(|s, tx| {
        s.nav.retain(|(_, _, action)| action != "tasks");
        s.dispatch("tasks", tx);
        assert!(s.page.is_empty());
        assert!(s.pages.demo.is_none());
    });
    let requests = rt.state.sequence;
    rt.update(|s, tx| event(s, "", "board.changed", &json!({}), tx));
    assert_eq!(rt.state.sequence, requests);
    assert!(rt.state.pages.demo.is_none());
}

#[test]
fn sidebar_folds_groups_and_filters_the_current_session_list() {
    let mut rt = window();
    assert_eq!(rt.state.active.as_deref(), Some("0"));
    click(&mut rt, "rail-fold-saturn");
    assert!(rt.find("rail-thread-0").is_none());
    click(&mut rt, "rail-fold-saturn");
    click(&mut rt, "rail-find");
    type_in(&mut rt, "voice");
    assert!(rt.find("rail-thread-0").is_none());
    click(&mut rt, "rail-thread-8");
    assert_eq!(rt.state.active.as_deref(), Some("8"));
}

#[test]
fn bot_editor_and_delete_confirmation_leave_the_original_untouched() {
    let mut rt = window();
    let count = rt.state.sessions.len();
    click(&mut rt, "rail-link-1");
    click(&mut rt, "bot-edit-review");
    click(&mut rt, "bot-hours-1");
    click(&mut rt, "bot-cancel");
    click(&mut rt, "bot-delete-review");
    click(&mut rt, "bot-cancel");
    let demo = rt.state.pages.demo.as_ref().unwrap();
    assert_eq!(demo.bots.len(), 2);
    assert_eq!(demo.bots[0]["intervalHours"], 0);
    assert_eq!(rt.state.sessions.len(), count);
    click(&mut rt, "bot-run-review");
    assert_eq!(rt.state.sessions.len(), count + 1);
    assert_eq!(
        rt.state.active().unwrap().title,
        "Review the latest changes"
    );
}

#[test]
fn opening_a_review_and_inspecting_the_patch_do_not_approve_it() {
    use saturn_base::protocol::ReviewState;
    let mut rt = window();
    click(&mut rt, "rail-link-2");
    click(&mut rt, "review-Code");
    click(&mut rt, "review-approve");
    click(&mut rt, "review-cancel");
    assert_eq!(rt.state.sidebar.forge.items[0].review, None);
    click(&mut rt, "review-approve");
    click(&mut rt, "review-confirm-approve");
    assert_eq!(
        rt.state.sidebar.forge.items[0].review,
        Some(ReviewState::Approved)
    );
}

#[test]
fn same_page_id_has_different_private_and_team_links_and_drafts() {
    let mut rt = window();
    click(&mut rt, "rail-link-0");
    click(&mut rt, "tasks-nav-wiki");
    click(&mut rt, "doc-open-1");
    assert!(rt.find("doc-linked-task").is_some());
    click(&mut rt, "doc-edit");
    type_in(&mut rt, "PRIVATE");
    click(&mut rt, "tasks-shared");
    click(&mut rt, "shared-issue-1");
    click(&mut rt, "issue-docs");
    click(&mut rt, "doc-open-1");
    click(&mut rt, "doc-linked-task");
    assert!(rt.find("issue-title").is_some());
    assert!(rt.find("task-title").is_none());
    click(&mut rt, "issue-close");
    click(&mut rt, "shared-private");
    assert!(rt.find("doc-body").is_some());
    click(&mut rt, "doc-save");
    click(&mut rt, "doc-linked-task");
    assert!(rt.find("task-title").is_some());
    assert!(rt.find("issue-title").is_none());
    let local = demo::respond(
        &mut rt.state,
        "board.docs",
        &json!({
            "project":"project:saturn","request":{"action":"read","id":1}
        }),
    )
    .unwrap();
    let shared =
        demo::respond(&mut rt.state, "hub.docs", &json!({"action":"read","id":1})).unwrap();
    assert!(local["page"]["body"].as_str().unwrap().contains("PRIVATE"));
    assert!(!shared["page"]["body"].as_str().unwrap().contains("PRIVATE"));
    assert!(rt.state.client.is_none());
}

#[test]
fn a_conflicting_edit_can_be_saved_separately_and_old_content_restored() {
    let mut rt = window();
    click(&mut rt, "rail-link-0");
    click(&mut rt, "tasks-shared");
    click(&mut rt, "shared-docs");
    click(&mut rt, "doc-open-1");
    click(&mut rt, "doc-edit");
    type_in(&mut rt, "Local draft");
    let mut other = demo::respond(&mut rt.state, "hub.docs", &json!({"action":"read","id":1}))
        .unwrap()["page"]
        .clone();
    let first = other["body"].clone();
    other["body"] = json!("Another member");
    demo::respond(
        &mut rt.state,
        "hub.docs",
        &json!({"action":"save","page":other}),
    )
    .unwrap();
    click(&mut rt, "doc-save");
    assert!(rt.find("doc-copy").is_some() && rt.find("doc-body").is_some());
    click(&mut rt, "doc-copy");
    let second =
        demo::respond(&mut rt.state, "hub.docs", &json!({"action":"read","id":2})).unwrap();
    assert!(
        second["page"]["body"]
            .as_str()
            .unwrap()
            .contains("Local draft")
    );
    click(&mut rt, "doc-open-1");
    click(&mut rt, "doc-history");
    click(&mut rt, "doc-version-1");
    click(&mut rt, "doc-restore");
    let stored =
        demo::respond(&mut rt.state, "hub.docs", &json!({"action":"read","id":1})).unwrap();
    assert_eq!(stored["page"]["body"], "Another member");
    click(&mut rt, "doc-save");
    let stored =
        demo::respond(&mut rt.state, "hub.docs", &json!({"action":"read","id":1})).unwrap();
    assert_eq!(stored["page"]["body"], first);
    assert_eq!(stored["history"].as_array().unwrap().len(), 3);
}

#[test]
fn page_templates_links_folding_and_navigation_guard_work_in_the_native_window() {
    let mut rt = window();
    click(&mut rt, "rail-link-0");
    click(&mut rt, "tasks-nav-wiki");
    click(&mut rt, "doc-templates");
    click(&mut rt, "doc-template-0");
    click(&mut rt, "doc-parent");
    click(&mut rt, "doc-target-1");
    click(&mut rt, "doc-link-page");
    click(&mut rt, "doc-target-1");
    click(&mut rt, "doc-open-1");
    click(&mut rt, "doc-dialog-cancel");
    assert!(rt.find("doc-save").is_some());
    click(&mut rt, "doc-save");
    let record = demo::respond(
        &mut rt.state,
        "board.docs",
        &json!({
            "project":"project:saturn","request":{"action":"read","id":2}
        }),
    )
    .unwrap();
    assert_eq!(record["page"]["parent"], 1);
    assert!(record["page"]["body"].as_str().unwrap().contains("#page-1"));
    click(&mut rt, "doc-fold-1");
    assert!(rt.find("doc-open-2").is_none());
    click(&mut rt, "doc-fold-1");
    assert!(rt.find("doc-open-2").is_some());
    click(&mut rt, "doc-ancestor");
    click(&mut rt, "doc-delete");
    click(&mut rt, "doc-confirm-delete");
    assert!(rt.find("doc-open-1").is_some() && rt.find("doc-open-2").is_some());
}

#[test]
fn markdown_picker_fills_the_form_but_needs_confirmation() {
    use rune_ui::FileDialogKind;
    let mut rt = window();
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("Exported.md");
    click(&mut rt, "rail-link-0");
    click(&mut rt, "tasks-nav-wiki");
    click(&mut rt, "doc-open-1");
    click(&mut rt, "doc-export");
    click(&mut rt, "doc-browse");
    let (kind, options) = rt.file_dialog().unwrap();
    assert_eq!(kind, FileDialogKind::Save);
    assert!(options.file_name.as_ref().unwrap().ends_with(".md"));
    rt.resolve_file_dialog(Some(file.clone())).unwrap();
    rt.frame(0.02);
    assert!(!file.exists());
    click(&mut rt, "doc-transfer");
    assert!(file.is_file());

    click(&mut rt, "doc-import");
    click(&mut rt, "doc-browse");
    assert_eq!(rt.file_dialog().unwrap().0, FileDialogKind::Open);
    rt.resolve_file_dialog(Some(file.clone())).unwrap();
    rt.frame(0.02);
    assert!(rt.find("doc-body").is_none());
    click(&mut rt, "doc-transfer");
    assert!(rt.find("doc-body").is_some());
    let pages = demo::respond(
        &mut rt.state,
        "board.docs",
        &json!({
            "project":"project:saturn","request":{"action":"list"}
        }),
    )
    .unwrap();
    assert_eq!(pages["pages"].as_array().unwrap().len(), 1);
    click(&mut rt, "doc-save");
    let result = demo::respond(
        &mut rt.state,
        "board.docs",
        &json!({
            "project":"project:saturn","request":{"action":"read","id":2}
        }),
    )
    .unwrap();
    assert_eq!(result["page"]["title"], "Exported");
    assert_eq!(
        result["page"]["body"],
        std::fs::read_to_string(file).unwrap()
    );
}

#[test]
fn reviewer_picker_and_checkout_keep_the_review_distinct_from_approval() {
    let mut rt = window();
    click(&mut rt, "rail-link-2");
    click(&mut rt, "review-manage");
    click(&mut rt, "reviewer-item-1");
    click(&mut rt, "reviewers-save");
    let detail = demo::respond(&mut rt.state, "forge.detail", &json!({"number":30})).unwrap();
    assert_eq!(detail["reviewers"],json!([{"login":"platform","team":true}]));
    click(&mut rt, "review-checkout");
    assert!(rt.find("review-workspace").is_some());
    assert!(rt.find("review-workspace-editor").is_some());
    click(&mut rt,"review-workspace-editor");
    rt.frame(0.05);
    click(&mut rt,"editor-pr");
    rt.frame(0.05);
    assert!(rt.find("review-workspace").is_some());
    assert_eq!(rt.state.sidebar.forge.items[0].review,None);
    click(&mut rt,"review-workspace-back");
    assert!(rt.find("review-manage").is_some());
}

#[test]
fn viewing_task_history_keeps_the_unsaved_form_in_memory(){
    let mut rt=window();
    click(&mut rt,"rail-link-0");
    click(&mut rt,"task-create");
    type_in(&mut rt,"Keep my changes");
    click(&mut rt,"task-save");
    let rows=demo::respond(&mut rt.state,"board.list",&json!({})).unwrap();
    let task=rows.as_array().unwrap().iter().find(|r|r["title"]=="Keep my changes").unwrap();
    let id=task["ref"].as_str().unwrap();
    click(&mut rt,&format!("task-card-{id}"));
    click(&mut rt,"task-status-review");
    click(&mut rt,"task-history");
    assert!(rt.find("task-history-events").is_some());
    click(&mut rt,"task-history-back");
    click(&mut rt,"task-save");
    let rows=demo::respond(&mut rt.state,"board.list",&json!({})).unwrap();
    let task=rows.as_array().unwrap().iter().find(|r|r["ref"]==id).unwrap();
    assert_eq!(task["status"],"review");
}

#[test]
fn add_project_exposes_the_forge_picker_and_stays_inside_the_sample(){
    let mut rt=window();
    rt.update(|s,tx|s.dispatch("add_project",tx));
    rt.frame(0.02);
    click(&mut rt,"dialog-repositories");
    click(&mut rt,"review-repo-clone-0");
    assert!(rt.state.projects.iter().any(|p|p.name=="platform"));
    assert!(rt.state.client.is_none());
}
