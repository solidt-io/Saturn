use super::*;
use saturn_base::protocol::SessionView;

impl Frame<'_> {
    pub(super) fn titlebar(&self) -> El {
        let s = self.s;
        let t = &s.theme;
        let active = s.active();
        let is_chat = active.is_some_and(|session| session.view == SessionView::Chat);
        let glyph = if self.rail == 0. {
            "sessions"
        } else if is_chat {
            "chat"
        } else if active.is_some() {
            "terminal"
        } else {
            "folder"
        };
        let badge = button("space-icon", "Toggle sidebar", "toggle_sidebar")
            .size(26., 26.)
            .radius(8.)
            .fill(c(t.ink))
            .child(icon(glyph, 16., 0xffffff));
        let header = row()
            .key("titlebar")
            .w_full()
            .h(t.titlebar_height)
            .pl(16.)
            .pr(10.)
            .center_y()
            .gap(9.)
            .clip_x()
            .border_sides([0., 0., 1., 0.], c(0xffffff).alpha(0.10))
            .child(badge);
        let mut title = row()
            .center_y()
            .gap(7.5)
            .pb(2.)
            .w(0.)
            .min_w(0.)
            .grow(1.)
            .clip_x();
        let available = self.cx.window_width() - self.rail;
        if let Some(session) = active {
            if let Some(project) = s.projects.iter().find(|p| p.id == session.project_id)
                && available > 540.
            {
                title = title
                    .child(
                        label(&project.name, 14., 620., t.text)
                            .font(rune_ui::TextStyle::new(14., 620.).tracking(-0.4))
                            .max_w(165.)
                            .truncate(),
                    )
                    .child(icon("chev-r", 13., t.dim));
            }
            if let Some(id) = s.ui.parents.get(&session.id)
                && let Some(parent) = s.sessions.iter().find(|x| &x.id == id)
            {
                title = title
                    .child(
                        button("parent-thread", "Return to main chat", format!("open:{id}")).child(
                            label(&parent.title, t.sidebar_font, 500., t.accent)
                                .max_w(164.)
                                .truncate(),
                        ),
                    )
                    .child(icon("chev-r", 13., t.dim));
            }
            title = title.child(
                label(&session.title, t.sidebar_font, 500., t.text)
                    .key("session-title")
                    .max_w(365.)
                    .truncate()
                    .on_double_press(|s: &mut State, tx: &mut Tx| s.dispatch("rename", tx)),
            );
            if available > 830. {
                let key = s.machine(&session.id);
                let sub = [session.branch.as_deref(), (!key.is_empty()).then_some(key)]
                    .into_iter()
                    .flatten()
                    .collect::<Vec<_>>()
                    .join(" · ");
                title = title.child(label(sub, t.small_font, 400., t.muted).truncate());
            }
        } else {
            title = title.child(label(&t.brand, t.sidebar_font, 500., t.muted));
        }
        let control = |id: &str, ico: &str, desc: &str, command: &str, on: bool| {
            button(id, desc, command)
                .size(28., 28.)
                .radius(14.)
                .border(1., c(0xffffff).alpha(0.10))
                .fill(c(if on { t.bubble } else { t.panel }))
                .hover(c(t.selected))
                .child(icon(ico, 16., if on { t.text } else { t.muted }))
        };
        let mut tools = row().key("session-tools").center_y().gap(5.);
        if active.is_some() && !self.narrow {
            let switch = |text: &str, action: &str, on: bool| {
                let mut pill = button(format!("show-{action}"), text, action)
                    .h(23.)
                    .px(12.);
                if on {
                    pill = pill.fill(c(t.active_button));
                }
                pill.child(label(
                    text,
                    t.small_font,
                    400.,
                    if on { t.text } else { t.muted },
                ))
            };
            tools = tools.child(control(
                "close-session",
                "x",
                "Close session tab",
                "close_session",
                false,
            ));
            if active.is_some_and(|x| x.driver.is_some() && (x.ref_.is_some() || s.sample)) {
                tools = tools.child(
                    row()
                        .center_y()
                        .h(27.)
                        .mr(4.)
                        .padding(2.)
                        .radius(15.)
                        .fill(c(0xffffff).alpha(0.035))
                        .border(1., c(0xffffff).alpha(0.10))
                        .child(switch("Chat", "chat_view", is_chat))
                        .child(switch("Terminal", "terminal_view", !is_chat)),
                );
            }
        }
        for (ico, description, action) in &s.tools {
            if self.narrow && !matches!(action.as_str(), "more" | "editor" | "inspector") {
                continue;
            }
            if action == "editor" && !s.root.has_slot(Slot::Editor) {
                continue;
            }
            if action == "browser" && !browser::available(s){continue;}
            let on = if action == "browser" {
                browser::visible(s)
            } else if action == "artifact" {
                design::panel::visible(s)
            } else if action == "device" {
                s.ui.device
            } else if action == "terminal" {
                s.ui.shell.is_some()
            } else if action == "inspector" {
                s.ui.inspector
            } else if action == "editor" {
                s.ui.editor_open()
            } else {
                s.page == *action || s.ui.menu.as_ref() == Some(action)
            };
            tools = tools.child(control(
                &format!("tool-{action}"),
                ico,
                description,
                action,
                on,
            ));
        }
        header.child(title).child(tools)
    }

    pub(super) fn tabs(&self) -> El {
        let s = self.s;
        let t = &s.theme;
        let layout=visible(s);
        let windows=layout.windows();
        let chat=s.root.has_slot(Slot::Chat) && layout.panes.iter().any(|id|id==MAIN);
        let both=layout.panes.len()>1;
        let chip = |name: &str, text: &str, editor: bool,index:usize| {
            let selected = !both || if editor{layout.active==EDITOR}else{layout.active==MAIN};
            let color = if selected { t.text } else { t.muted };
            let action = if editor { "focus_editor" } else { "focus_chat" };
            let mut tab = row().h(29.).center_y().radius(17.);
            if selected {
                tab = tab.fill(c(t.panel)).border(1., c(0xffffff).alpha(0.10));
            }
            let mut focus = button(action, format!("Focus {text}"), action)
                .px(10.)
                .gap(7.)
                .child(icon(name, 14., if selected { t.accent } else { t.dim }));
            if layout.mode == Mode::Tabs && !self.narrow {
                focus = focus.child(label(index.to_string(), 10., 400., color));
            }
            tab = tab.child(focus.child(label(text, t.small_font, 400., color)));
            if editor && chat {
                tab = tab.child(
                    button("close-editor", "Hide editor", "close_editor")
                        .w(23.)
                        .mr(3.)
                        .child(label("×", 15., 400., color)),
                );
            }
            tab
        };
        let mut tabs = row()
            .key("pane-controls")
            .w_full()
            .h(t.tabs_height)
            .pl(11.)
            .pr(10.)
            .pb(2.)
            .center_y()
            .gap(5.)
            .border_sides([0., 0., 1., 0.], c(0xffffff).alpha(0.10))
            .clip_x();
        for pane in &layout.panes{
            let index=windows.iter().position(|g|g.panes.contains(pane)).unwrap_or_default()+1;
            match pane.as_str(){
                MAIN if chat=>tabs=tabs.child(if s.terminal_session(){
                    chip("terminal","Terminal",false,index)
                }else{chip("chat",&t.main_chat,false,index)}),
                MAIN=>{},
                EDITOR=>tabs=tabs.child(chip("pencil",&t.editor,true,index)),
                id=>{
                    let on=layout.active==id;
                    let chat=s.chat_pane(id);
                    let primary=s.ui.shell.as_deref()==Some(id);
                    let custom=s.desktop.pane(id);
                    let (kind,caption)=if let Some((_,name,glyph))=custom{(glyph,name)}else if chat{("chat","Side chat")}else{("terminal","Terminal")};
                    let action=if custom.is_some(){format!("pane-focus:{id}")}else{format!("attach:{id}")};
                    let mut tab=row().h(29.).center_y().radius(17.);
                    if on{tab=tab.fill(c(t.panel)).border(1.,c(t.border));}
                    let color=if on{t.text}else{t.muted};
                    let mut control=button(if primary{"focus-terminal".into()}else{format!("focus-{kind}-{id}")},
                        format!("Focus {caption}"),action).px(10.).gap(7.)
                        .child(icon(kind,14.,if on{t.accent}else{t.dim}));
                    if layout.mode==Mode::Tabs && !self.narrow{control=control.child(label(index.to_string(),10.,400.,color));}
                    let close=button(if primary{"close-terminal".into()}else{format!("close-{kind}-{id}")},
                        format!("Hide {caption}"),format!("close-pane:{id}")).w(23.).mr(3.).child(icon("x",14.,t.muted));
                    tabs=tabs.child(tab.child(control.child(label(caption,t.small_font,400.,color))).child(close));
                }
            }
        }
        tabs = tabs.child(
            button("add-pane", "Add or manage tabs", "tabs")
                .ml(2.)
                .w(29.)
                .child(icon("plus", 15., t.muted)),
        );
        if !both && !self.narrow {
            tabs = tabs.child(
                button("side-chat", "New side chat", "side_chat:")
                    .px(10.)
                    .child(label("Side chat", t.small_font, 400., t.muted)),
            );
        }
        tabs = tabs.child(spring());
        if both && !self.narrow {
            let mode = match layout.mode {
                Mode::Tabs => "Tabs",
                Mode::Rows => "Rows",
                Mode::Columns => "Columns",
                Mode::Grid => "Grid",
            };
            tabs = tabs
                .child(
                    button("pane-layout", "Pane layout", "layout")
                        .w(85.)
                        .child(label(mode, t.small_font, 400., t.muted)),
                )
                .child(
                    button("zoom", "Zoom selected pane", "zoom")
                        .px(9.)
                        .child(label(
                            if layout.zoom { "Unzoom" } else { "Zoom" },
                            t.small_font,
                            400.,
                            t.muted,
                        )),
                );
        }
        tabs
    }

    pub(super) fn terminal_caption(&self,id:&str) -> El {
        let t = &self.s.theme;
        let title=self.s.sessions.iter().find(|x|x.id==id).map_or("Terminal",|s|s.title.as_str());
        row()
            .key(format!("terminal-caption-{id}"))
            .w_full()
            .h(t.caption_height)
            .pl(14.)
            .gap(7.)
            .center_y()
            .fill(c(t.side))
            .border_sides([0., 0., 1., 0.], c(0xffffff).alpha(0.10))
            .child(icon("terminal", 13., t.dim))
            .child(
                label(title, t.small_font, 400., t.muted)
                    .truncate()
                    .min_w(0.)
                    .grow(1.),
            )
            .on_double_press(|s: &mut State, tx: &mut Tx| s.dispatch("zoom", tx))
    }

    pub(super) fn caption(&self) -> El {
        let t = &self.s.theme;
        let active = self.s.ui.panes.active==MAIN;
        let bar = button("chat-caption", "Zoom main chat", "zoom_chat")
            .w_full()
            .h(t.caption_height)
            .radius(0.)
            .fill(c(if active { t.active_caption } else { t.side }))
            .border_sides([0., 0., 1., 0.], c(0xffffff).alpha(0.10));
        let (glyph, text) = if self.s.terminal_session() {
            ("terminal", "Terminal")
        } else {
            ("chat", t.main_chat.as_str())
        };
        bar.pl(14.)
            .pb(2.)
            .gap(7.)
            .child(icon(glyph, 13., if active { t.accent } else { t.dim }))
            .child(label(
                text,
                t.small_font,
                400.,
                if active { t.accent } else { t.muted },
            ))
            .child(spring())
    }
}
