//! Prompt triggers are byte ranges in the current edit. They may only
//! replace the exact unselected token at the caret.
use rune_ui::TextEdit;
use unicode_normalization::{UnicodeNormalization,char::is_combining_mark};

#[derive(Debug,Clone,PartialEq,Eq)]
pub(super) enum Kind {
    File(String),
    Skill,
    Thread,
    Command,
}

#[derive(Debug,Clone,PartialEq,Eq)]
pub(super) struct Token{
    pub kind:Kind,
    pub start:usize,
    pub text:String,
    pub query:String,
}

pub(super) fn fenced(text:&str)->bool{
    let mut fence=None;
    for line in text.split('\n'){
        let line=line.trim_start();
        let Some(ch @ (b'\x60'|b'~'))=line.bytes().next() else{continue};
        let count=line.bytes().take_while(|c|*c==ch).count();
        if count<3{continue;}
        if let Some((marker,min))=fence{
            if marker==ch && count>=min && line[count..].trim().is_empty(){fence=None;}
        }else if ch==b'~' || !line[count..].contains('\x60'){
            fence=Some((ch,count));
        }
    }
    fence.is_some()
}

fn inline_code(line:&str)->bool{
    let mut marker=0;
    let mut bytes=line.bytes().peekable();
    while let Some(b)=bytes.next(){
        if b==b'\\' && marker==0 {bytes.next();continue;}
        if b!=b'\x60'{continue;}
        let mut n=1;
        while bytes.next_if_eq(&b).is_some(){n+=1;}
        if marker==0{marker=n;}else if marker==n{marker=0;}
    }
    marker!=0
}

pub(super) fn word(s:&str)->bool{
    s.chars().all(|c|c.is_alphanumeric() || matches!(c,'-'|'_'))
}

pub(super) fn safe_path(path:&str)->bool{
    !path.starts_with('/') && !path.contains(['\0','\r','\n','\\']) &&
        path.split('/').all(|segment|segment!=".." && segment!=".")
}

impl Token{
    pub fn from(edit:&TextEdit)->Option<Self>{
        if edit.is_composing() || edit.anchor!=edit.focus || edit.text.len()>512*1024{return None;}
        let left=edit.text.get(..edit.focus)?;
        if edit.text.get(edit.focus..)?.starts_with(|c:char|!c.is_whitespace()){return None;}
        let key=left.split_whitespace().next_back()?;
        if !left.ends_with(key) || key.len()>4096{return None;}
        let start=left.len()-key.len();
        let before=&left[..start];
        let (kind,query)=if let Some(value)=key.strip_prefix("@thread:"){
            (Kind::Thread,value)
        }else if let Some(value)=key.strip_prefix('@'){
            if value.contains('@') || !safe_path(value){return None;}
            let (dir,query)=value.rsplit_once('/').unwrap_or(("",value));
            (Kind::File(dir.into()),query)
        }else if let Some(name)=key.strip_prefix('$').filter(|v|word(v)){
            (Kind::Skill,name)
        }else if let Some(cmd)=key.strip_prefix('/').filter(|v|before.trim().is_empty() && word(v)){
            (Kind::Command,cmd)
        }else{return None;};
        if fenced(before) || inline_code(before.rsplit('\n').next().unwrap_or_default()){return None;}
        Some(Self{kind,query:normalize(query),text:key.into(),start})
    }

    pub fn matches(&self,edit:&TextEdit)->bool{
        !edit.is_composing() && edit.anchor==edit.focus && edit.focus==self.start+self.text.len() &&
            edit.text.get(self.start..edit.focus)==Some(&self.text)
    }
}

pub(super) fn normalize(text:&str)->String{
    text.nfkd().filter(|c|!is_combining_mark(*c)).flat_map(char::to_lowercase).collect()
}

pub(super) fn rank(word:&str,needle:&str)->Option<usize>{
    if needle.is_empty() || needle==word{return Some(0);}
    if word.starts_with(needle){return Some(1);}
    if let Some(i)=word.find(needle){
        return Some(if word[..i].ends_with(['/','-','_','.',' ']){2}else{3});
    }
    let mut distance=0;
    let mut chars=word.chars();
    for c in needle.chars(){distance+=chars.position(|x|x==c)?;}
    Some(100+distance)
}

#[cfg(test)]
mod tests{
    use super::*;
    fn token(text:&str)->Option<Token>{
        let mut edit=TextEdit::new(text);
        edit.set_selection(text.len(),text.len());
        Token::from(&edit)
    }
    #[test]
    fn only_a_complete_token_outside_code_may_be_replaced(){
        let file=token("🪐 æ @src/æ").unwrap();
        assert_eq!(file.start,"🪐 æ ".len());
        assert_eq!(file.kind,Kind::File("src".into()));
        assert_eq!(token(" \n /pla").unwrap().kind,Kind::Command);
        assert_eq!(token("@thread:review").unwrap().kind,Kind::Thread);
        assert_eq!(token("try $øvelse").unwrap().kind,Kind::Skill);
        for s in ["a@b", "foo $!", "go /plan","@@", "@../foo", "@src/../foo","@/private","@a\\b","@file ",
                  "~~~rs\n@candidate", "\x60\x60\x60\x60\n\x60\x60\x60\n$blocked","see \x60code @secret"]{
            assert!(token(s).is_none(),"{s:?}");
        }
        assert!(token("~~~rs\nabc\n~~~~\n$skill").is_some());
        assert!(token("see \x60code\x60 @yes").is_some());
        let mut edit=TextEdit::new("@saturn is good");
        edit.set_selection(1,2);
        assert!(Token::from(&edit).is_none());
        edit.set_selection(2,2);
        assert!(Token::from(&edit).is_none());
        edit.set_selection(7,7);
        let t=Token::from(&edit).unwrap();
        edit.insert("x");
        assert!(!t.matches(&edit));
    }
    #[test]
    fn normalized_rank_prefers_exact_prefix_boundary_then_fuzzy(){
        let ranks=["test","tests","my-test","untested","treeest"].map(|v|rank(v,"test").unwrap());
        assert!(ranks.windows(2).all(|p|p[0]<p[1]));
        assert_eq!(normalize("Décision"),"decision");
        assert!(rank("other","test").is_none());
    }
}
