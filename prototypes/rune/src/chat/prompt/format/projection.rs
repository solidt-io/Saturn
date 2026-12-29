//! Render formatting on a view snapshot. The single editable buffer keeps
//! every Markdown delimiter, indentation, fence info string and undo step.
use super::*;
use pulldown_cmark::{CodeBlockKind,Event,Options,Parser,Tag,TagEnd};
use rune_ui::{Block,Mark,MarkRange};
use std::ops::Range;

#[derive(Clone,Debug)]
pub(super) struct Fence {
    pub whole:Range<usize>,
    pub code:Range<usize>,
    pub language:Range<usize>,
}

pub(super) struct Projection{
    pub key:(usize,u64),
    marks:Vec<MarkRange>,
    hidden:Vec<Range<usize>>,
    replaces:Vec<(Range<usize>,String)>,
    blocks:Vec<Block>,
    fences:Vec<Fence>,
}

impl Projection {
    fn wrap(&mut self,range:Range<usize>,n:usize,style:Mark){
        if n>0 && range.len()>2*n{
            self.hidden.push(range.start..range.start+n);
            self.hidden.push(range.end-n..range.end);
            self.marks.push(MarkRange::new(range.start+n..range.end-n,style));
        }
    }

    fn fenced(&mut self,text:&str,range:Range<usize>,first:usize,lines:&[usize]){
        let source=&text[range.clone()];
        let marker=source.as_bytes()[0];
        let count=source.bytes().take_while(|c|*c==marker).count();
        if count<3{return;}
        let Some(newline)=source.find('\n') else{return;};
        let body=range.start+newline+1;
        let info=&source[count..newline];
        let language_start=range.start+count+(info.len()-info.trim_start().len());
        let lang_len=info.split_whitespace().next().unwrap_or("").len();
        let closing=source.trim_end_matches(['\n','\r']).rfind('\n').map(|pos|pos+1)
            .filter(|pos|{
                let close=source[*pos..].trim();
                close.len()>=count && close.bytes().all(|c|c==marker)
            });
        let stop=closing.map_or(range.end,|p|range.start+p);
        self.hidden.push(range.start..body);
        let end=if closing.is_some(){
            let end=if stop>body && text.as_bytes()[stop-1]==b'\n'{stop-1}else{stop};
            self.hidden.push(end..range.end);
            end
        }else{range.end};
        for i in first..lines.len(){
            if i>first && lines[i]>=stop{break;}
            self.blocks[i]=Block::Code;
        }
        self.fences.push(Fence{whole:range,code:body..end,language:language_start..language_start+lang_len});
    }

    pub fn parse(edit:&TextEdit)->Self{
        let text=edit.text.as_str();
        let mut view=Self{key:edit.text_fingerprint(),marks:vec![],blocks:vec![],hidden:vec![],replaces:vec![],fences:vec![]};
        if text.is_empty() || text.len()>512*1024{return view;}
        let starts:Vec<_>=std::iter::once(0).chain(text.match_indices('\n').map(|(i,_)|i+1)).collect();
        view.blocks.resize(starts.len(),Block::Paragraph);
        let line=|start:usize|starts.partition_point(|p|*p<=start).saturating_sub(1);
        let mut indent=0usize;
        let parser=Parser::new_ext(text,Options::ENABLE_STRIKETHROUGH|Options::ENABLE_TASKLISTS);
        for (event,range) in parser.into_offset_iter(){
            if range.is_empty(){continue;}
            let raw=&text[range.clone()];
            match event{
                Event::Start(Tag::Strong)=>view.wrap(range,2,Mark::Bold),
                Event::Start(Tag::Emphasis)=>view.wrap(range,1,Mark::Italic),
                Event::Start(Tag::Strikethrough)=>view.wrap(range,if raw.starts_with("~~"){2}else{1},Mark::Strike),
                Event::Code(_)=>{
                    let n=raw.bytes().take_while(|c|*c==b'\x60').count();
                    view.wrap(range,n,Mark::Code);
                }
                Event::Start(Tag::Heading{level,..})=>{
                    let n=raw.bytes().take_while(|c|*c==b'#').count();
                    if n>0 {
                        let after=range.start+raw.len()-raw[n..].trim_start_matches([' ','\t']).len();
                        view.hidden.push(range.start..after);
                    }
                    view.blocks[line(range.start)]=Block::Heading(level as u8);
                }
                Event::Start(Tag::BlockQuote(_))=>{
                    let mut pos=range.start;
                    for row in raw.split_inclusive('\n'){
                        if let Some(after)=row.strip_prefix('>'){
                            let n=1+usize::from(after.starts_with(' '));
                            view.hidden.push(pos..pos+n);
                        }
                        view.blocks[line(pos)]=Block::Quote;
                        pos+=row.len();
                    }
                }
                Event::Start(Tag::CodeBlock(CodeBlockKind::Fenced(_)))=>{
                    view.fenced(text,range.clone(),line(range.start),&starts);
                }
                Event::Start(Tag::CodeBlock(CodeBlockKind::Indented))=>{
                    for i in line(range.start)..=line(range.end-1){view.blocks[i]=Block::Code;}
                }
                Event::Start(Tag::List(_))=>indent+=1,
                Event::End(TagEnd::List(_))=>indent=indent.saturating_sub(1),
                Event::Start(Tag::Item)=>{
                    let index=line(range.start);
                    let Some(marker)=lists::Marker::parse(raw.lines().next().unwrap_or_default())else{continue;};
                    let level=indent.saturating_sub(1).min(3) as u8;
                    if let Some(checked)=marker.task{
                        view.replaces.push((range.start..range.start+marker.prefix,if checked{"☑  "}else{"☐  "}.into()));
                    }else if marker.ordered(){
                        // Keep the author's start number, zero padding and delimiter.
                        view.replaces.push((range.start..range.start+marker.prefix,format!("{}  ",marker.symbol)));
                    }else{
                        view.hidden.push(range.start..range.start+marker.prefix);
                        view.blocks[index]=Block::Bullet(level);
                    }
                }
                _=>(),
            }
        }
        view
    }

    pub fn fence(&self,at:usize)->Option<&Fence>{
        self.fences.iter().find(|f| f.whole.start<=at && at<=f.whole.end)
    }

    pub fn active(&self,edit:&TextEdit,action:Action)->bool{
        let mark=match action{
            Action::Bold=>Mark::Bold,Action::Italic=>Mark::Italic,Action::Strike=>Mark::Strike,Action::Inline=>Mark::Code,
            Action::Fence=>return self.fence(edit.focus).is_some(),
            _=>{
                let range=lists::lines(&edit.text,edit.focus..edit.focus);
                let text=edit.text[range].trim_start();
                let marker=lists::Marker::parse(text);
                return match action{
                    Action::Heading=>text.starts_with("## "),
                    Action::Bullet=>marker.is_some_and(|m|!m.ordered() && m.task.is_none()),
                    Action::Numbered=>marker.is_some_and(|m|m.ordered()),
                    Action::Task=>marker.is_some_and(|m|m.task.is_some()),
                    Action::Quote=>text.starts_with('>'),
                    _=>false,
                };
            }
        };
        self.marks.iter().any(|m|m.mark==mark && m.start<=edit.focus.min(edit.anchor) && m.end>=edit.focus.max(edit.anchor))
    }

    pub fn input(&self,edit:&TextEdit,style:TextStyle,t:&Appearance)->El{
        let mut model=edit.view_snapshot();
        model.set_blocks(self.blocks.clone());
        model.set_marks(self.marks.clone());
        let colors=rune_ui::RichStyle{
            code_block_bg:c(t.code),code_bg:c(t.button),code_fg:Some(c(t.accent)),quote_bar:c(t.accent),
            marker:Some(c(t.muted)),link:c(t.working),
        };
        text_input(&model,style).rich_style(colors)
            .conceal(self.hidden.clone()).replace_ranges(self.replaces.clone())
    }
}

#[cfg(test)]
mod tests{
    use super::*;
    #[test]
    fn native_projection_hides_only_formatting_and_never_mutates_source(){
        let text="## Møde **tirsdag**\n\n- [x] _Færdig_\n- Start ~~later~~\n\n> \x60let n\x60\n\n~~~rust extra\nfn example() {}\n~~~";
        let edit=TextEdit::new(text);
        let style=Projection::parse(&edit);
        let mut view=edit.view_snapshot();
        assert_eq!(style.marks.len(),4);
        assert!(style.marks.iter().any(|m|m.mark==Mark::Bold));
        view.set_marks(style.marks);
        view.set_blocks(style.blocks);
        view.set_concealed(style.hidden);
        view.set_replacements(style.replaces);
        let (shown,_)=view.display();
        assert_eq!(shown,"Møde tirsdag\n\n☑  Færdig\nStart later\n\nlet n\n\nfn example() {}");
        // Rune treats headings as inherently bold and drops the redundant mark.
        for mark in [Mark::Italic,Mark::Strike,Mark::Code]{
            assert!(view.marks().iter().any(|m|m.mark==mark));
        }
        assert!(view.blocks().contains(&Block::Code));
        assert!(view.blocks().contains(&Block::Heading(2)));
        assert!(view.blocks().contains(&Block::Quote));
        assert_eq!(view.text,text);
        assert_eq!(edit.text,text);
        assert!(!edit.has_history());
    }
}
