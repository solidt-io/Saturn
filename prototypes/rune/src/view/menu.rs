use super::*;
use rune_ui::ScrollSpec;

fn choices(s: &State, menu: &str) -> Vec<(&'static str, &'static str, &'static str)> {
    match menu {
        "layout" => vec![
            ("sessions", "Tabs", "tab_mode"),
            ("lanes", "Columns", "columns"),
            ("rows", "Rows", "rows"),
            ("overview", "Grid", "grid"),
        ],
        "tabs" => vec![
            ("chat", "New side chat", "side_chat"),
            ("terminal", "Split terminal", "terminal"),
            ("pencil", "Open editor", "open_editor"),
            ("device", "Emulator", "device"),
            ("inspector", "Inspector", "inspector"),
        ],
        _ => {
            let mut list = vec![
                ("compose", "New thread", "new_thread"),
                ("pencil", "Rename thread", "rename"),
                ("chat", "Ask in side chat", "side_chat"),
                ("copy", "Copy thread title", "copy_title"),
                ("camera", "Snapshots", "snapshots"),
            ];
            if inspector::workers::available(s) {
                list.push(("laptop","Personal workers…","workers"));
            }
            if s.active().is_some_and(|x| x.branch.is_some()) {
                list.push(("branch", "Copy branch name", "copy_branch"));
            }
            if !s.sample && let Some(target) = s.focused_session() {
                if s.chat_pane(&target.id) && s.active.as_ref()==Some(&target.id) {
                    list.push(("branch","Workspace changes","session.changes"));
                }
                list.push(if target.status==saturn_base::protocol::SessionStatus::Exited {
                    ("play","Restart…","session.restart")
                }else{
                    ("stop","Stop thread…","session.stop")
                });
                list.push(("archive","Archive…","session.archive"));
            }
            list.extend([
                ("terminal", "Split terminal", "terminal"),
                ("folder", "Open project", "project"),
                (
                    "inspector",
                    if s.ui.inspector {
                        "Hide Inspector"
                    } else {
                        "Show Inspector"
                    },
                    "inspector",
                ),
                ("search", "Command palette", "search"),
                ("settle", "Settle…", "settle"),
                ("x", "Close session tab", "close_session"),
            ]);
            list
        }
    }
}

fn dismiss(s: &mut State, _: &mut Tx) {
    s.ui.menu = None;
}

pub(super) fn render(s: &State, menu: &str, cx: &Cx<State>) -> El {
    let (w, h) = cx.window_size();
    let t = &s.theme;
    let (key, title) = match menu {
        "tabs" => ("add-pane", "Add pane"),
        "layout" => ("pane-layout", "Layout"),
        _ => ("tool-more", "Session"),
    };
    let mut items = choices(s, menu);
    if menu!="layout" && browser::available(s) {
        let at=items.iter().position(|(_,_,action)| *action=="terminal").map_or(items.len(),|i|i+1);
        items.insert(at,("globe",if browser::visible(s){"Hide browser"}else{"Open browser"},"browser"));
    }
    let [x, y, width, height] = cx.window_layout(key).unwrap_or([w - 260., 10., 0., 24.]);
    let menu_width = if menu == "layout" { 178. } else { 246. };
    let mut existing=Vec::new();
    if menu=="tabs"{
        existing.extend(s.sessions.iter().filter(|r|compatible(s,&r.id) && !s.ui.panes.panes.contains(&r.id)));
        existing.sort_by_key(|r|(!s.ui.panes.hidden.contains(&r.id),std::cmp::Reverse(r.last_activity)));
    }
    let count=items.len()+existing.len()+usize::from(!existing.is_empty());
    let menu_height = (count as f32 * 32. + 42.).min(480.).min(h - 12.);
    let x = if menu == "tabs" {
        x
    } else {
        x + width - menu_width
    };
    let x = x.clamp(6., (w - menu_width - 6.).max(6.));
    let y = (y + height + 6.).min(h - menu_height - 6.).max(6.);
    let mut popup = col()
        .key("action-menu")
        .role("menu")
        .label(title)
        .focusable(true)
        .modal_tx(true, dismiss)
        .on_key_preview(|s: &mut State, event: &KeyEvent, tx: &mut Tx| {
            match event.key {
                Key::Down => tx.focus_next_in("action-menu", true),
                Key::Up => tx.focus_previous_in("action-menu", true),
                Key::Escape => dismiss(s, tx),
                _ => return false,
            }
            true
        })
        .absolute(x, y)
        .w(menu_width)
        .max_h(menu_height)
        .scroll(ScrollSpec::default())
        .padding(5.)
        .radius(12.)
        .fill(c(t.elevated))
        .border(1., c(t.border))
        .child(label(title, t.meta_font, 600., t.dim).px(10.).py(6.));
    for (ico, title, action) in items {
        let selected = menu == "layout" && command(s.ui.panes.mode) == action;
        let mut item = button(format!("menu-{action}"), title, action)
            .role("menuitem")
            .w_full()
            .h(32.)
            .radius(7.)
            .px(10.)
            .gap(8.)
            .child(icon(ico, 14., if selected { t.accent } else { t.muted }))
            .child(label(title, t.sidebar_font, 400., t.text))
            .child(spring());
        if selected {
            item = item.child(icon("check", 13., t.accent));
        } else {
            let hint = s.commands.hint(action);
            if !hint.is_empty() {
                item = item.child(label(hint, 11., 400., t.dim));
            }
        }
        popup = popup.child(item);
    }
    if !existing.is_empty(){
        popup=popup.child(label("Open in this workspace",t.meta_font,600.,t.dim).px(10.).py(8.));
        for session in existing{
            let glyph=if s.chat_pane(&session.id){"chat"}else{"terminal"};
            popup=popup.child(button(format!("menu-attach-{}",session.id),format!("Attach {}",session.title),format!("attach:{}",session.id))
                .role("menuitem").w_full().h(32.).radius(7.).px(10.).gap(8.)
                .child(icon(glyph,14.,t.muted))
                .child(label(&session.title,t.sidebar_font,400.,t.text).truncate()));
        }
    }
    popup
}
