//! List edits operate on Markdown bytes, whether formatting is visible or
//! hidden. A tab counts to the next four-column stop. A single insert keeps
//! selection changes and renumbering together in the native undo history.
use super::{TextEdit,token};
use rune_ui::{Key,KeyEvent};
use std::ops::Range;

#[derive(Clone,Copy,Debug,PartialEq,Eq)]
pub(super) struct Marker<'a>{
    pub indent:&'a str,
    pub symbol:&'a str,
    pub task:Option<bool>,
    pub prefix:usize,
    pub content:usize,
}

fn columns(s:&str)->usize{
    s.bytes().fold(0,|x,b|if b==b'\t'{x+4-x%4}else{x+1})
}

fn whitespace(s:&str)->usize{s.len()-s.trim_start_matches([' ','\t']).len()}

impl<'a> Marker<'a>{
    pub fn parse(line:&'a str)->Option<Self>{
        let n=whitespace(line);
        let rest=&line[n..];
        let digits=rest.bytes().take_while(u8::is_ascii_digit).count();
        let symbol=match (digits,rest.as_bytes().get(digits)){
            (0,Some(b'-'|b'+'|b'*'))=>&rest[..1],
            (1..=9,Some(b'.'|b')'))=>&rest[..digits+1],
            _=>return None,
        };
        let bare=n+symbol.len();
        let space=whitespace(&line[bare..]);
        if space==0 && bare<line.len(){return None;}
        let mut prefix=bare+space;
        let width=columns(&line[..prefix]);
        let base=columns(&line[..bare]);
        let content=if width>base && width-base<=4{width}else{base+1};
        let check=&line[prefix..];
        let mut task=None;
        if matches!(check.get(..3),Some("[ ]"|"[x]"|"[X]")) &&
            (check.len()==3 || check[3..].starts_with([' ','\t'])) && width-base<=4{
            task=Some(check.as_bytes()[1]!=b' ');
            prefix+=3+whitespace(&check[3..]);
        }
        Some(Self{indent:&line[..n],symbol,task,prefix,content})
    }
    pub fn ordered(self)->bool{self.symbol.len()>1}
    fn width(self)->usize{columns(self.indent)}
    fn delimiter(self)->char{self.symbol.as_bytes()[self.symbol.len()-1] as char}
    fn number(self)->usize{self.symbol[..self.symbol.len()-1].parse().unwrap_or(0)}
    fn ordinal(self,n:usize)->String{
        let width=if self.symbol.starts_with('0'){self.symbol.len()-1}else{0};
        format!("{:0width$}{}",if n>999_999_999{self.number()}else{n},self.delimiter())
    }
    fn next(self)->String{
        let symbol=if self.ordered(){self.ordinal(self.number()+1)}else{self.symbol.into()};
        format!("{}{symbol} {}",self.indent,if self.task.is_some(){"[ ] "}else{""})
    }
}

pub(super) fn lines(text:&str,range:Range<usize>)->Range<usize>{
    let a=text[..range.start].rfind('\n').map_or(0,|p|p+1);
    let b=if range.start<range.end && text[..range.end].ends_with('\n'){
        range.end-1
    }else{text[range.end..].find('\n').map_or(text.len(),|p|p+range.end)};
    a..b
}

fn above(text:&str,start:usize)->impl Iterator<Item=Marker<'_>>{
    text[..start].strip_suffix('\n').unwrap_or_default().rsplit('\n')
        .take_while(|line|!line.trim().is_empty())
        .filter_map(Marker::parse)
}

fn parent<'a>(text:&'a str,start:usize,child:Marker)->Option<Marker<'a>>{
    above(text,start).find(|m|m.width()<child.width() && m.content<=child.width())
}

fn renumber(text:&str,at:usize,base:Marker,mut number:usize)->(usize,String){
    let mut end=at;
    let mut out=String::new();
    if base.ordered(){
        let mut shift=0isize;
        for line in text[at..].split('\n').skip(1){
            if line.trim().is_empty() || number>999_999_999{break;}
            let n=whitespace(line);
            let width=columns(&line[..n]);
            if width<base.width(){break;}
            if width==base.width(){
                let Some(next)=Marker::parse(line).filter(|m|m.ordered() && m.delimiter()==base.delimiter())else{break;};
                let ordinal=next.ordinal(number);
                let changed=format!("{}{ordinal}{}",next.indent,&line[n+next.symbol.len()..]);
                shift=Marker::parse(&changed).map_or(0,|v|v.content as isize-next.content as isize);
                out.push('\n');out.push_str(&changed);
                number+=1;
            }else{
                out.push('\n');
                if shift==0{out.push_str(line);}
                else{
                    out.push_str(&" ".repeat(width.saturating_add_signed(shift)));
                    out.push_str(&line[n..]);
                }
            }
            end+=1+line.len();
        }
    }
    (end,out)
}

struct Change{
    range:Range<usize>,
    replacement:String,
    selection:Range<usize>,
}

fn continuation(text:&str,cursor:usize)->Option<Change>{
    let line=lines(text,cursor..cursor);
    let item=Marker::parse(&text[line.clone()])?;
    if item.prefix<=item.indent.len()+item.symbol.len() || cursor<line.start+item.prefix ||
        token::fenced(&text[..line.start]){return None;}
    if text[line.start+item.prefix..line.end].trim().is_empty(){
        let parent=parent(text,line.start,item);
        let prefix=parent.map(Marker::next).unwrap_or_default();
        let pos=line.start+prefix.len();
        let (end,suffix)=parent.map(|m|renumber(text,line.end,m,m.number()+2)).unwrap_or((line.end,String::new()));
        Some(Change{range:line.start..end,replacement:prefix+&suffix,selection:pos..pos})
    }else{
        let mut value=format!("\n{}",item.next());
        let pos=cursor+value.len();
        let (end,suffix)=renumber(text,line.end,item,item.number()+2);
        value.push_str(&text[cursor..line.end]);
        value.push_str(&suffix);
        Some(Change{range:cursor..end,replacement:value,selection:pos..pos})
    }
}

fn indent(text:&str,selection:Range<usize>,lift:bool)->Option<Change>{
    let range=lines(text,selection.clone());
    if token::fenced(&text[..range.start]){return None;}
    let first=Marker::parse(text[range.clone()].split('\n').next()?)?;
    let width=first.width();
    let mut before=None;
    let mut sibling=None;
    let new_indent=if lift{
        if first.indent.is_empty(){return None;}
        before=parent(text,range.start,first);
        before.map(|p|p.indent).unwrap_or_else(||{
            let trimmed=if first.indent.ends_with("  "){2}else{1};
            &first.indent[..first.indent.len()-trimmed]
        }).to_owned()
    }else{
        for marker in above(text,range.start){
            if marker.width()<=width{
                if marker.width()==width{before=Some(marker);}
                break;
            }
            if sibling.is_none_or(|m:Marker|m.width()>marker.width()){sibling=Some(marker);}
        }
        if let Some(marker)=before{
            sibling.map(|v|v.indent.to_string()).unwrap_or_else(||format!("{}{}",marker.indent," ".repeat(marker.content-width)))
        }else{format!("{}  ",first.indent)}
    };
    let mut start_number=if lift{before}else{sibling}
        .filter(|m|m.delimiter()==first.delimiter() && first.ordered()).map(|m|m.number()+1);
    if !lift && first.ordered() && before.is_some(){start_number.get_or_insert(1);}
    let mut output=String::new();
    let mut selection_offset=[selection.start,selection.end];
    let mut from=range.start;
    let mut count=0;
    for (i,line) in text[range.clone()].split('\n').enumerate(){
        if i>0{output.push('\n');}
        let mut prefix=first.indent.len();
        if !line.starts_with(first.indent){return None;}
        let offset=range.start+output.len();
        output.push_str(&new_indent);
        if let Some(m)=Marker::parse(line) && m.width()==width && m.delimiter()==first.delimiter(){
            if let Some(number)=start_number{
                output.push_str(&m.ordinal(number+count));
                prefix+=m.symbol.len();
            }
            count+=1;
        }
        for (cursor,source) in selection_offset.iter_mut().zip([selection.start,selection.end]){
            if (from..=from+line.len()).contains(&source){
                *cursor=if source<=from{offset}else if source<from+prefix{offset+new_indent.len()}
                    else{range.start+output.len()+(source-from-prefix)};
            }
        }
        output.push_str(&line[prefix..]);
        from+=line.len()+1;
    }
    let (end,tail)=if !lift && first.ordered(){renumber(text,range.end,first,first.number())}
        else if let Some(p)=before.filter(|m| lift && m.ordered() && start_number.is_some()){
            renumber(text,range.end,p,p.number()+1+count)
        }else{(range.end,String::new())};
    output.push_str(&tail);
    if selection.end>range.end{selection_offset[1]=range.start+output.len()-tail.len()+1;}
    Some(Change{range:range.start..end,replacement:output,selection:selection_offset[0]..selection_offset[1]})
}

pub(super) fn key(edit:&mut TextEdit,key:&KeyEvent,newline:bool)->bool{
    if edit.is_composing() || key.mods.cmd || key.mods.ctrl || key.mods.alt || key.mods.logo{return false;}
    let reversed=edit.focus<edit.anchor;
    let start=edit.anchor.min(edit.focus);
    let end=edit.anchor.max(edit.focus);
    let result=match key.key{
        Key::Enter if newline && start==end=>continuation(&edit.text,start),
        Key::Tab=>indent(&edit.text,start..end,key.mods.shift),
        _=>None,
    };
    let Some(change)=result else{return false;};
    edit.set_selection(change.range.start,change.range.end);
    edit.insert(&change.replacement);
    let Range{start,end}=change.selection;
    if reversed{edit.set_selection(end,start);}else{edit.set_selection(start,end);}
    true
}

#[cfg(test)]
mod tests{
    use super::*;
    fn apply(text:&str,edit:Change)->String{
        let mut result=text.to_owned();
        result.replace_range(edit.range,&edit.replacement);
        assert!(result.get(edit.selection).is_some());
        result
    }
    #[test]
    fn list_enter_continues_numbers_unchecks_tasks_and_lifts_empty_items(){
        for (s,expected) in [
            ("- [x] first","- [x] first\n- [ ] "),
            ("\t* 🍏","\t* 🍏\n\t* "),
            ("007) Hello","007) Hello\n008) "),
            ("1. test\n   - ","1. test\n2. "),
            ("+ ",""),
            ("999999999. max","999999999. max\n999999999. "),
        ]{assert_eq!(apply(s,continuation(s,s.len()).unwrap()),expected);}
        for s in ["1.hello","~","~~~js\n- test","1234567890. too many"]{assert!(continuation(s,s.len()).is_none());}
        let text="8. a\n9. b\n   - c\n10. d\n\n1. End";
        assert_eq!(apply(text,continuation(text,4).unwrap()),"8. a\n9. \n10. b\n    - c\n11. d\n\n1. End");
    }
    #[test]
    fn indent_and_outdent_follow_parent_width_and_preserve_utf8_selection(){
        let text="8. æ\n9. 🪐\n10. c";
        let a=text.find('🪐').unwrap();
        let b=a+'🪐'.len_utf8();
        let edit=indent(text,a..b,false).unwrap();
        let range=edit.selection.clone();
        let moved=apply(text,edit);
        assert_eq!(moved,"8. æ\n   1. 🪐\n9. c");
        assert_eq!(&moved[range.clone()],"🪐");
        let back=indent(&moved,range,true).unwrap();
        assert_eq!(apply(&moved,back),text);
        let text="* a\n* b\n* c";
        let edit=indent(text,4..text.len(),false).unwrap();
        assert_eq!(apply(text,edit),"* a\n  * b\n  * c");
    }
}
