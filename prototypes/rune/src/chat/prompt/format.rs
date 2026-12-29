//! Native rich presentation over one Markdown TextEdit. Switching views
//! never replaces the source or its native undo history.
use super::*;
use rune_ui::{Key,KeyEvent};
use std::cell::{Ref,RefCell};
use projection::Projection;

mod projection;
mod edit;
#[cfg(test)]
mod tests;

#[derive(Default)]
pub(crate) struct Format{
    pub enabled:bool,
    language:Option<TextEdit>,
    layout:RefCell<Option<Projection>>,
}

impl Format{
    fn project(&self,edit:&TextEdit)->Ref<'_,Projection>{
        let key=edit.text_fingerprint();
        if self.layout.borrow().as_ref().is_none_or(|p|p.key!=key){
            self.layout.replace(Some(Projection::parse(edit)));
        }
        Ref::map(self.layout.borrow(),|v|v.as_ref().unwrap())
    }

    pub fn field(&self,edit:&TextEdit,style:TextStyle,t:&Appearance)->El{
        if self.enabled{self.project(edit).input(edit,style,t)}else{text_input(edit,style)}
    }
}

impl Draft{
    fn format(self,s:&State)->Option<&Format>{
        self.body(s)?;
        Some(match self{Draft::Chat(_)=>&current(s)?.format,Draft::Compose(_)=>&files::draft(s)?.format})
    }
    fn format_mut(self,s:&mut State)->Option<&mut Format>{
        self.body(s)?;
        Some(match self{Draft::Chat(_)=>&mut current_mut(s).format,Draft::Compose(_)=>&mut files::draft_mut(s)?.format})
    }
}

#[derive(Clone,Copy,Debug,PartialEq,Eq)]
enum Action{
    Bold,Italic,Strike,Inline,Heading,Bullet,Numbered,Task,Quote,Fence,Undo,Redo,
}

const ACTIONS:[(Action,&str,&str,&str);12]=[
    (Action::Bold,"bold","Bold","B"),
    (Action::Italic,"italic","Italic","𝘐"),
    (Action::Strike,"strike","Strikethrough","S̶"),
    (Action::Inline,"inline","Inline code","‹›"),
    (Action::Heading,"heading","Heading","H₂"),
    (Action::Bullet,"bullet","Bullet list","• ≡"),
    (Action::Numbered,"numbered","Numbered list","1."),
    (Action::Task,"task","Checklist","☑"),
    (Action::Quote,"quote","Quote","❞"),
    (Action::Fence,"code","Code block","{ }"),
    (Action::Undo,"undo","Undo","↶"),
    (Action::Redo,"redo","Redo","↷"),
];

fn run(s:&mut State,draft:Draft,action:Action,tx:&mut Tx){
    if !draft.format(s).is_some_and(|f|f.enabled){return;}
    s.chat.prompt.suggestions=None;
    if let Some(editor)=draft.body_mut(s){edit::apply(editor,action);}
    if let Some(f)=draft.format_mut(s){f.language=None;}
    tx.focus_when_shown(draft.input(),false);
}

fn toggle(s:&mut State,draft:Draft,tx:&mut Tx){
    if draft.body(s).is_none_or(|e|e.is_composing()){return;}
    s.chat.prompt.suggestions=None;
    if matches!(draft,Draft::Chat(_)){
        let thread=current_mut(s);
        thread.preview=false;
        s.chat.menu=None;
    }
    if let Some(format)=draft.format_mut(s){
        *format=Format{enabled:!format.enabled,..Default::default()};
        tx.focus_when_shown(draft.input(),false);
    }
}

pub(in crate::chat) fn toggle_chat(s:&mut State,tx:&mut Tx){
    toggle(s,Draft::Chat(s.chat.generation),tx);
}

pub(crate) fn compose_toggle(s:&State)->El{
    let t=&s.theme;
    let active=files::draft(s).is_some_and(|d|d.format.enabled);
    button("dialog-format","Rich text",t).min_w(26.).px(4.)
        .fill(c(if active{t.selected}else{t.elevated})).child(label("Aa",13.,480.,if active{t.text}else{t.muted}))
        .on_press(|s:&mut State,tx:&mut Tx|if let Some(g)=files::generation(s){toggle(s,Draft::Compose(g),tx)})
}

fn language(s:&mut State,draft:Draft,name:&str,tx:&mut Tx){
    if let Some(body)=draft.body_mut(s){edit::language(body,name);}
    if let Some(f)=draft.format_mut(s){f.language=None;}
    tx.focus_when_shown(draft.input(),false);
}

fn language_bar(s:&State,draft:Draft,edit:&TextEdit,format:&Format,code:&projection::Fence)->El{
    let t=&s.theme;
    let syntax=edit.text[code.language.clone()].to_owned();
    let mut bar=row().w_full().gap(4.).center_y().flex_wrap();
    let Some(value)=&format.language else{
        let text=if syntax.is_empty(){"Plain text"}else{&syntax};
        let button=button("format-language","Code block language",t).gap(6.).fill(c(t.button))
            .child(label(text,12.,540.,t.text).truncate()).child(icon("chev-d",11.,t.muted));
        return bar.child(button.on_press(move|s:&mut State,tx:&mut Tx|{
            let Some(f)=draft.format_mut(s)else{return;};
            let mut field=TextEdit::new(&syntax);
            field.set_max_len(Some(64));
            field.set_selection(0,syntax.len());
            f.language=Some(field);
            tx.focus_when_shown("format-language-input",false);
        }));
    };
    bar=bar.child(text_input(value,TextStyle::new(12.,440.)).key("format-language-input").label("Code language")
        .single_line().w(136.).h(30.).px(8.).center_y().radius(7.).fill(c(t.code)).color(c(t.text))
        .placeholder("Language ID",c(t.dim))
        .on_edit_opt(move|s:&mut State|draft.format_mut(s)?.language.as_mut())
        .on_submit(move|s:&mut State,tx:&mut Tx|{
            let Some(name)=draft.format(s).and_then(|f|f.language.as_ref()).map(|e|e.text.trim().to_owned())else{return;};
            language(s,draft,&name,tx);
        }));
    let q=value.text.to_ascii_lowercase();
    let mut offered=0;
    for lang in ["","rust","python","bash","javascript","typescript","sql","json","go","ruby","markdown","c","cpp","csharp","lua","nix","toml","html","tsx","yaml","swift","kotlin","diff","dockerfile","css","java","graphql","php","r","dart","svelte","xml","zig","mermaid"]{
        let name=if lang.is_empty(){"Plain text"}else{lang};
        if !q.is_empty() && !name.to_ascii_lowercase().contains(&q){continue;}
        bar=bar.child(button(format!("format-lang-{lang}"),name,t).fill(c(t.button)).child(label(name,12.,520.,t.text))
            .on_press(move|s:&mut State,tx:&mut Tx|language(s,draft,lang,tx)));
        offered+=1;
        if offered>=4{break;}
    }
    bar
}

fn toolbar(s:&State,draft:Draft)->Option<El>{
    let f=draft.format(s).filter(|f|f.enabled)?;
    let t=&s.theme;
    let edit=draft.body(s)?;
    let view=f.project(edit);
    let mut tools=row().key("prompt-format").w_full().center_y().flex_wrap().gap(3.);
    let preview=matches!(draft,Draft::Chat(_)) && current(s)?.preview;
    if !preview{
        for (action,key,tip,text) in ACTIONS{
            if matches!(action,Action::Heading|Action::Undo){tools=tools.child(el().w(1.).h(16.).mx(3.).fill(c(t.border)));}
            let active=view.active(edit,action);
            let ink=if active{t.accent}else{t.text};
            let caption=label(text,13.,if action==Action::Bold{750.}else{480.},ink);
            let control=button(format!("format-{key}"),tip,t).h(27.).min_w(27.).px(5.).radius(6.).child(caption)
                .on_press(move|s:&mut State,tx:&mut Tx|run(s,draft,action,tx));
            tools=tools.child(if active{control.fill(c(t.selected))}else{control});
        }
        if view.active(edit,Action::Task){
            tools=tools.child(button("format-check","Toggle current checkbox",t)
                .child(icon("check",13.,t.accent)).on_press(move|s:&mut State,tx:&mut Tx|{
                    if let Some(edit)=draft.body_mut(s){edit::check(edit);}
                    tx.focus_when_shown(draft.input(),false);
                }));
        }
    }
    if matches!(draft,Draft::Chat(_)){
        let name=if preview{"Edit Markdown"}else{"Preview"};
        tools=tools.child(spring()).child(button("chat-preview",name,t).child(label(name,12.,530.,t.muted))
            .on_press(move|s:&mut State,tx:&mut Tx|{
                if draft.body(s).is_none(){return;}
                let thread=current_mut(s);
                thread.preview=!thread.preview;
                if !thread.preview{tx.focus_when_shown(draft.input(),false);}
            }));
    }
    let mut container=col().w_full().gap(5.).child(tools);
    if !preview && let Some(code)=view.fence(edit.focus){
        container=container.child(language_bar(s,draft,edit,f,code));
    }
    Some(container)
}

pub(in crate::chat) fn chat_tools(s:&State)->Option<El>{toolbar(s,Draft::Chat(s.chat.generation))}
pub(crate) fn compose_tools(s:&State)->Option<El>{toolbar(s,Draft::Compose(files::generation(s)?))}

pub(super) fn key(s:&mut State,draft:Draft,event:&KeyEvent,tx:&mut Tx)->bool{
    let Some(edit)=draft.body(s)else{return false;};
    if edit.is_composing(){return false;}
    let rich=draft.format(s).is_some_and(|f|f.enabled);
    if rich && event.mods.cmd && !event.mods.alt{
        let ch=tx.key_base().or_else(||match &event.key{Key::Text(k)=>k.chars().next(),_=>None});
        let action=match (ch.map(|c|c.to_ascii_lowercase()),event.mods.shift){
            (Some('b'),false)=>Some(Action::Bold),
            (Some('i'),false)=>Some(Action::Italic),
            (Some('x'),true)=>Some(Action::Strike),
            (Some('e'),false)=>Some(Action::Inline),
            _=>None,
        };
        if let Some(action)=action{
            run(s,draft,action,tx);
            return true;
        }
    }
    let newline=rich || matches!(draft,Draft::Compose(_)) || s.preference("send_key")=="mod-enter" || event.mods.shift;
    draft.body_mut(s).is_some_and(|e|lists::key(e,event,newline))
}
