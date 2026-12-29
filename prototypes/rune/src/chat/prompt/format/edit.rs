use super::*;
use std::ops::Range;

fn replace(edit:&mut TextEdit,range:Range<usize>,value:&str,selection:Range<usize>){
    let reverse=edit.anchor>edit.focus;
    edit.set_selection(range.start,range.end);
    edit.insert(value);
    if reverse{edit.set_selection(selection.end,selection.start);}else{edit.set_selection(selection.start,selection.end);}
}

fn selected(edit:&TextEdit)->Range<usize>{edit.anchor.min(edit.focus)..edit.focus.max(edit.anchor)}

fn delimiter(content:&str,min:usize)->String{
    let max=content.split(|c:char|c!='\x60').map(str::len).max().unwrap_or_default();
    "\x60".repeat(min.max(max+1))
}

fn inline(edit:&mut TextEdit,action:Action){
    let range=selected(edit);
    let slice=&edit.text[range.clone()];
    let marker=match action{
        Action::Bold=>"**".to_owned(),Action::Italic=>"*".into(),Action::Strike=>"~~".into(),
        Action::Inline=>delimiter(slice,1),_=>return,
    };
    let n=marker.len();
    let mut left=range.start;
    let mut right=range.end;
    let start=&edit.text[..left];
    let end=&edit.text[right..];
    let surrounds=start.ends_with(&marker) && end.starts_with(&marker) &&
        !(action==Action::Italic && start.ends_with("**") && end.starts_with("**") && !start.ends_with("***"));
    let (value,inside)=if surrounds{
        left-=n;
        right+=n;
        (slice.to_owned(),left..right-2*n)
    }else if slice.len()>=2*n && slice.starts_with(&marker) && slice.ends_with(&marker)
        && !(action==Action::Italic && slice.starts_with("**") && !slice.starts_with("***")){
        (slice[n..slice.len()-n].to_owned(),left..right-2*n)
    }else{
        let prefix=slice.len()-slice.trim_start().len();
        let body=slice.trim();
        let suffix=&slice[prefix+body.len()..];
        let value=format!("{}{marker}{body}{marker}{suffix}",&slice[..prefix]);
        let pos=left+prefix+n;
        (value,pos..pos+body.len())
    };
    replace(edit,left..right,&value,inside);
}

fn prefix(line:&str)->(Option<Action>,usize){
    if let Some(marker)=lists::Marker::parse(line){
        let action=if marker.task.is_some(){Action::Task}else if marker.ordered(){Action::Numbered}else{Action::Bullet};
        (Some(action),marker.prefix)
    }else if let Some(v)=line.strip_prefix('>'){
        (Some(Action::Quote),1+usize::from(v.starts_with(' ')))
    }else{
        let hashes=line.bytes().take_while(|c|*c==b'#').count();
        if (1..=6).contains(&hashes) && line[hashes..].starts_with(' '){
            (Some(Action::Heading),hashes+1)
        }else{(None,0)}
    }
}

fn line_tool(edit:&mut TextEdit,action:Action){
    let selection=selected(edit);
    let range=lists::lines(&edit.text,selection.clone());
    let text=&edit.text[range.clone()];
    let lines=||text.split('\n');
    let plain=lines().all(|l|prefix(l.trim_start()).0==Some(action));
    let mut value=String::new();
    let mut caret=range.start;
    let mut index=range.start;
    for (i,line) in lines().enumerate(){
        if i>0{value.push('\n');}
        let row=line.trim_start_matches([' ','\t']);
        let indent=line.len()-row.len();
        let (_,cut)=prefix(row);
        let token=if plain{String::new()}else{match action{
            Action::Heading=>"## ".into(),Action::Bullet=>"- ".into(),Action::Numbered=>format!("{}. ",i+1),
            Action::Task=>"- [ ] ".into(),Action::Quote=>"> ".into(),_=>return,
        }};
        value.push_str(&line[..indent]);
        value.push_str(&token);
        if (index..=index+line.len()).contains(&edit.focus){
            caret=range.start+value.len()+edit.focus.saturating_sub(index+indent+cut);
        }
        value.push_str(&row[cut..]);
        index+=line.len()+1;
    }
    let next=if selection.is_empty(){caret..caret}else{range.start..range.start+value.len()};
    replace(edit,range,&value,next);
}

pub(super) fn language(edit:&mut TextEdit,language:&str){
    let Some(fence)=Projection::parse(edit).fence(edit.focus).cloned()else{return;};
    if !language.chars().all(|c|c.is_ascii_alphanumeric() || matches!(c,'+'|'-'|'_'|'#'|'.')) || language.len()>64{return;}
    let offset=language.len() as isize-fence.language.len() as isize;
    let mut range=selected(edit);
    range.start=range.start.max(fence.code.start).saturating_add_signed(offset);
    range.end=range.end.max(fence.code.start).saturating_add_signed(offset);
    replace(edit,fence.language,language,range);
}

fn code(edit:&mut TextEdit){
    let selection=selected(edit);
    if let Some(fence)=Projection::parse(edit).fence(edit.focus).cloned(){
        let text=edit.text[fence.code.clone()].to_owned();
        let shift=|pos:usize|fence.whole.start+pos.saturating_sub(fence.code.start).min(text.len());
        let next=shift(selection.start)..shift(selection.end);
        replace(edit,fence.whole,&text,next);
    }else{
        let lines=lists::lines(&edit.text,selection.clone());
        let inside=&edit.text[lines.clone()];
        let delimiter=delimiter(inside,3);
        let wrapped=format!("{delimiter}\n{inside}\n{delimiter}");
        let offset=delimiter.len()+1;
        replace(edit,lines,&wrapped,selection.start+offset..selection.end+offset);
    }
}

pub(super) fn check(edit:&mut TextEdit){
    let line=lists::lines(&edit.text,edit.focus..edit.focus);
    let row=&edit.text[line.clone()];
    let Some(checked)=lists::Marker::parse(row).and_then(|m|m.task)else{return;};
    let Some(offset)=row.find('[')else{return;};
    let at=line.start+offset+1;
    replace(edit,at..at+1,if checked{" "}else{"x"},selected(edit));
}

pub(super) fn apply(edit:&mut TextEdit,action:Action){
    if edit.is_composing(){return;}
    match action{
        Action::Bold|Action::Italic|Action::Strike|Action::Inline=>inline(edit,action),
        Action::Bullet|Action::Numbered|Action::Heading|Action::Task|Action::Quote=>line_tool(edit,action),
        Action::Fence=>code(edit),
        Action::Undo=>edit.undo(),
        Action::Redo=>edit.redo(),
    }
}
