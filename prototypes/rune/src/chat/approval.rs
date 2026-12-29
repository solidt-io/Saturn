use super::*;

pub(super) struct Answer {
    selected: Vec<String>,
    pub(super) input: TextEdit,
}

impl Answer {
    pub(super) fn new(secret: bool) -> Self {
        Self {
            selected: vec![],
            input: if secret {
                TextEdit::new("").secure()
            } else {
                TextEdit::new("")
            },
        }
    }
    pub(super) fn values(&self, multi: bool) -> Vec<String> {
        let mut values = self.selected.clone();
        if !self.input.text.is_empty() {
            if !multi {
                values.clear();
            }
            values.push(self.input.text.clone());
        }
        values
    }
}

fn answer(s: &mut State, id: &str) {
    let Some(thread) = current(s) else {
        return;
    };
    let Some(a) = thread.approvals.iter().find(|a| a.id == id) else {
        return;
    };
    let mut answers = json!({});
    let mut secret = Vec::new();
    for q in &a.questions {
        let Some(answer) = thread.answers.get(&(id.to_owned(), q.id.clone())) else {
            return;
        };
        let values = answer.values(q.multi);
        if values.is_empty() {
            return;
        }
        answers[&q.id] = json!(values);
        if q.secret {
            secret.push(&q.id);
        }
    }
    let params = json!({"approval":id,"answers":answers,"secret":secret});
    tell(s, "chat.answer", params);
}

pub(super) fn render(s: &State, thread: &Thread, a: &ChatApproval) -> El {
    let t = &s.theme;
    let mut card = col()
        .w_full()
        .padding(15.)
        .gap(10.)
        .fill(c(t.panel))
        .radius(12.)
        .border(1., c(t.border))
        .child(label(&a.title, t.chat_font, 600., t.text).wrap());
    if !a.detail.is_empty() {
        card = card.child(
            mono(&a.detail, t.small_font, t.muted)
                .wrap()
                .selectable(true),
        );
    }
    let mut bar = row().gap(7.).center_y();
    let mut ready = true;
    for q in &a.questions {
        let key = (a.id.clone(), q.id.clone());
        let Some(answer) = thread.answers.get(&key) else {
            return card;
        };
        let selected = answer.values(q.multi);
        ready &= !selected.is_empty();
        card = card.child(label(&q.question, t.chat_font, 400., t.text).wrap());
        for (i, opt) in q.options.iter().enumerate() {
            let name = opt.label.clone();
            let checked = selected.contains(&name);
            let key = key.clone();
            let multi = q.multi;
            let mut choice = col()
                .key(format!("chat-option-{}-{}-{i}", a.id, q.id))
                .role("button")
                .label(&name)
                .focusable(true)
                .padding(8.)
                .radius(8.)
                .border(1., c(if checked { t.accent } else { t.border }))
                .hover(c(t.hover))
                .child(label(&name, t.chat_font, 500., t.text).wrap());
            if checked {
                choice = choice.fill(c(t.selected));
            }
            if !opt.description.is_empty() {
                choice = choice.child(label(&opt.description, t.small_font, 400., t.muted).wrap());
            }
            card = card.child(choice.on_press(move |s: &mut State| {
                let Some(answer) = current_mut(s).answers.get_mut(&key) else {
                    return;
                };
                if !multi {
                    answer.selected.clear();
                    answer.input = Answer::new(answer.input.is_secure()).input;
                }
                if let Some(i) = answer.selected.iter().position(|v| v == &name) {
                    answer.selected.remove(i);
                } else {
                    answer.selected.push(name.clone());
                }
            }));
        }
        if q.other || q.options.is_empty() {
            card = card.child(
                text_input(&answer.input, TextStyle::new(t.chat_font, 400.))
                    .key(format!("chat-answer-{}-{}", a.id, q.id))
                    .label(&q.question)
                    .w_full()
                    .h(36.)
                    .px(8.)
                    .radius(7.)
                    .color(c(t.text))
                    .fill(c(t.code))
                    .on_edit_opt(move |s: &mut State| {
                        Some(&mut current_mut(s).answers.get_mut(&key)?.input)
                    }),
            );
        }
    }
    if a.questions.is_empty() {
        for (value, title) in [("allow", "Allow"), ("always", "Always"), ("deny", "Deny")] {
            let id = a.id.clone();
            let mut btn = button(format!("chat-decide-{id}-{value}"), title, t)
                .child(label(title, t.small_font, 500., t.text))
                .on_press(move |s: &mut State| {
                    tell(s, "chat.approve", json!({"approval":id,"decision":value}))
                });
            if value == "allow" {
                btn = btn.fill(c(t.selected));
            }
            bar = bar.child(btn);
        }
    } else {
        let id = a.id.clone();
        bar = bar.child(
            button(format!("chat-submit-{id}"), "Submit answers", t)
                .fill(c(if ready { t.selected } else { t.hover }))
                .child(label(
                    "Submit",
                    t.small_font,
                    500.,
                    if ready { t.text } else { t.dim },
                ))
                .on_press(move |s: &mut State| answer(s, &id)),
        );
    }
    card.child(bar)
}
