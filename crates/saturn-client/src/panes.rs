//! Platform-independent pane layout, compatible with the original
//! saturn.workspace.v1 format. This is data only. Callers must also check
//! machine, project and session ownership before mounting any pane.
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeSet;

pub const MAIN: &str = "main";
pub const EDITOR: &str = "editor";
pub const MAX_PANES: usize = 128;

#[derive(Default, Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all="lowercase")]
pub enum Mode {
    #[default]
    Columns,
    Rows,
    Grid,
    Tabs,
}

impl Mode {
    pub fn next(self) -> Self {
        match self {
            Self::Columns=>Self::Rows,
            Self::Rows=>Self::Grid,
            Self::Grid=>Self::Tabs,
            Self::Tabs=>Self::Columns,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Split {
    pub panes: Vec<String>,
    pub mode: Mode,
    pub ratio: f32,
}

impl Split {
    pub fn columns(&self)->usize{
        match self.mode {
            Mode::Rows=>1,
            Mode::Grid=>(self.panes.len() as f32).sqrt().ceil() as usize,
            Mode::Columns|Mode::Tabs=>self.panes.len(),
        }.max(1)
    }

    pub fn neighbor(&self, active:&str, direction:&str)->Option<&str>{
        let i=self.panes.iter().position(|p|p==active)?;
        let n=self.columns();
        let other=match direction{
            "Left" if i%n>0=>i-1,
            "Right" if i%n<n-1=>i+1,
            "Up"=>i.checked_sub(n)?,
            "Down" if (i/n+1)*n<self.panes.len()=>(i+n).min(self.panes.len()-1),
            _=>return None,
        };
        self.panes.get(other).map(String::as_str)
    }
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Layout {
    pub panes: Vec<String>,
    #[serde(skip_serializing_if="Vec::is_empty")]
    pub hidden: Vec<String>,
    #[serde(skip_serializing_if="Vec::is_empty")]
    pub splits: Vec<Split>,
    pub active: String,
    pub mode: Mode,
    pub ratio: f32,
    pub zoom: bool,
}

impl Default for Layout{
    fn default()->Self{
        Self{panes:vec![MAIN.into()],hidden:vec![],splits:vec![],active:MAIN.into(),mode:Mode::Columns,ratio:50.,zoom:false}
    }
}

pub fn session_key(id:&str)->bool{
    let valid=|v:&str|!v.is_empty() && v.len()<=192 && v.bytes().all(|b|b.is_ascii_alphanumeric() || matches!(b,b'-'|b'_'));
    valid(id) || id.strip_prefix('@').and_then(|id|id.rsplit_once(':'))
        .is_some_and(|(host,local)| !host.is_empty() && host.len()<=256 && !host.contains(['/', '\\']) && !host.chars().any(char::is_control) && valid(local))
}

fn valid_key(key:&str)->bool {
    session_key(key) || key.strip_prefix("plugin:").and_then(|id|id.split_once('/')).is_some_and(|(owner,view)|
        !owner.is_empty() && !owner.contains("..") && owner.len()<=160 &&
        owner.bytes().all(|b|b.is_ascii_alphanumeric() || b"-_.".contains(&b)) &&
        !view.is_empty() && view.len()<=160 && !view.contains("..") &&
        view.bytes().all(|b|b.is_ascii_alphanumeric() || b"-_.".contains(&b)))
}

fn ratio(value:&Value)->f32{
    value.as_f64().filter(|v|v.is_finite()).unwrap_or(50.).clamp(20.,80.) as f32
}

fn strings(value:&Value)->impl Iterator<Item=&str> {
    value.as_array().into_iter().flatten().filter_map(Value::as_str)
}

impl Layout {
    pub fn restore(value:&Value)->Self{
        let mut panes=Vec::new();
        let mut used=BTreeSet::new();
        for p in strings(&value["panes"]).filter(|p|valid_key(p)).take(MAX_PANES-1) {
            if used.insert(p){panes.push(p.to_owned());}
        }
        if used.insert(MAIN){panes.insert(0,MAIN.to_owned());}
        let mut free=used.clone();
        let mut hidden=Vec::new();
        for p in strings(&value["hidden"]).filter(|p|session_key(p) && *p!=EDITOR).take(MAX_PANES) {
            if used.insert(p){hidden.push(p.to_owned());}
        }
        let active=value["active"].as_str().filter(|a|free.contains(a)).unwrap_or(MAIN).to_owned();
        let mut splits=vec![];
        for group in value["splits"].as_array().into_iter().flatten().take(MAX_PANES){
            let Ok(mode)=serde_json::from_value::<Mode>(group["mode"].clone()) else{continue};
            if mode==Mode::Tabs{continue;}
            let mut members=vec![];
            for id in strings(&group["panes"]).take(MAX_PANES){
                if free.remove(id){members.push(id.to_owned());}
            }
            if members.len()>1{
                splits.push(Split{panes:members, mode,ratio:ratio(&group["ratio"])});
            }
        }
        Self{zoom:value["zoom"]==true && panes.len()>1,
            mode:serde_json::from_value(value["mode"].clone()).unwrap_or_default(),
            ratio:ratio(&value["ratio"]),panes,hidden,splits,active}
    }

    /// Retain the saved layout separately. Unavailable sessions or disabled
    /// plugins can reappear when a peer reconnects or a provider is restored.
    pub fn visible(&self,mut allowed:impl FnMut(&str)->bool)->Self {
        let mut next=self.clone();
        next.panes.retain(|p|p==MAIN || allowed(p));
        if !next.panes.contains(&next.active) {next.active=MAIN.into();}
        next.zoom &=next.panes.len()>1;
        next
    }

    pub fn windows(&self)->Vec<Split>{
        let mut output=vec![];
        let mut remaining=self.panes.iter().collect::<BTreeSet<_>>();
        for pane in &self.panes {
            if !remaining.contains(pane){continue;}
            let split=self.splits.iter().find(|g|g.panes.contains(pane));
            let members=self.panes.iter().filter(|k|
                (*k==pane || split.is_some_and(|s|s.panes.contains(k))) && remaining.remove(*k))
                .cloned().collect();
            output.push(Split{
                panes:members,
                mode:split.map_or(Mode::Columns,|g|g.mode),
                ratio:split.map_or(50.,|g|g.ratio),
            });
        }
        output
    }

    pub fn window(&self)->Split{
        if self.mode!=Mode::Tabs {
            return Split{panes:self.panes.clone(),mode:self.mode,ratio:self.ratio};
        }
        self.windows().into_iter().find(|g|g.panes.contains(&self.active) && g.panes.len()>1)
            .unwrap_or_else(||Split{panes:vec![self.active.clone()],mode:Mode::Tabs,ratio:self.ratio})
    }

    pub fn focus(&mut self, key:&str)->bool{
        if !self.panes.iter().any(|k|k==key){return false;}
        if self.active!=key {self.active=key.to_owned();self.zoom=false;}
        true
    }

    pub fn swap(&mut self, a:&str,b:&str)->bool{
        let (Some(i), Some(j))=(self.panes.iter().position(|p|p==a), self.panes.iter().position(|p|p==b)) else{return false;};
        self.panes.swap(i,j);
        self.active=a.to_owned();
        true
    }

    pub fn navigate(&self, direction:&str,moving:bool)->Option<String>{
        let window=if self.mode==Mode::Tabs && self.splits.is_empty(){
            Split{panes:self.panes.clone(),mode:Mode::Columns,ratio:self.ratio}
        }else{self.window()};
        if let Some(id)=window.neighbor(&self.active,direction){return Some(id.to_owned());}
        if moving || self.mode!=Mode::Tabs{return None;}
        let groups=self.windows();
        let i=groups.iter().position(|g|g.panes.contains(&self.active))?;
        match direction{
            "Left"=>groups.get(i.checked_sub(1)?)?.panes.last().cloned(),
            "Right"=>groups.get(i+1)?.panes.first().cloned(),
            _=>None,
        }
    }

    pub fn place(&mut self,key:&str,direction:Option<Mode>)->bool{
        if !valid_key(key) || (key==self.active && direction.is_some()) ||
            direction==Some(Mode::Tabs) {return false;}
        let groups=if self.mode==Mode::Tabs {self.windows()}else{vec![self.window()]};
        if !self.panes.iter().any(|p|p==key) {
            if self.panes.len()>=MAX_PANES{return false;}
            self.panes.push(key.to_owned());
        }
        self.hidden.retain(|p|p!=key);
        self.splits=groups.into_iter().filter_map(|mut g|{
            g.panes.retain(|p|p!=key);
            if let Some(mode)=direction && g.panes.contains(&self.active) {
                g.mode=mode;
                g.panes.push(key.to_owned());
            }
            (g.panes.len()>1).then_some(g)
        }).collect();
        self.active=key.to_owned();
        self.mode=Mode::Tabs;
        self.zoom=false;
        true
    }

    pub fn remove(&mut self,key:&str,hide:bool)->bool{
        if key==MAIN || !self.panes.iter().any(|p|p==key){return false;}
        let sibling=self.window().panes.into_iter().find(|k|k!=key);
        self.panes.retain(|p|p!=key);
        for group in &mut self.splits{group.panes.retain(|p|p!=key);}
        self.splits.retain(|g|g.panes.len()>1);
        if self.active==key {self.active=sibling.unwrap_or_else(||MAIN.into());}
        if hide && key!=EDITOR && session_key(key) && self.hidden.len()<MAX_PANES && !self.hidden.iter().any(|id|id==key){
            self.hidden.push(key.into());
        }
        self.zoom=false;
        true
    }

    pub fn resize(&mut self,ratio:f32){
        if !ratio.is_finite(){return;}
        let ratio=ratio.clamp(20.,80.);
        if self.mode!=Mode::Tabs{self.ratio=ratio;}
        else if let Some(group)=self.splits.iter_mut().find(|g|g.panes.contains(&self.active)){group.ratio=ratio;}
    }
}

impl<'de> Deserialize<'de> for Layout{
    fn deserialize<D:serde::Deserializer<'de>>(d:D)->Result<Self,D::Error>{
        Ok(Self::restore(&Value::deserialize(d)?))
    }
}

#[cfg(test)]
mod tests{
    use super::*;
    use serde_json::json;
    #[test]
    fn restore_keeps_the_primary_reachable_and_limits_invalid_settings(){
        let l=Layout::restore(&json!({"panes":["editor","editor", null,"?"],"active":"gone","ratio":999,"mode":"bad"}));
        assert_eq!(l.panes,["main","editor"]);
        assert_eq!(l.active,MAIN);
        assert_eq!(l.ratio,80.);
        assert_eq!(l.mode,Mode::Columns);
        assert!(!l.zoom);
        assert_eq!(Layout::restore(&json!({"panes":[]})),Layout::default());
        let l=Layout::restore(&json!({"panes":["main","chat1"],"hidden":["main","editor","chat1","chat2","chat2","bad/key"]}));
        assert_eq!(l.hidden,["chat2"]);
    }
    #[test]
    fn owners_of_plugin_panes_are_distinct_and_cannot_escape(){
        let mut l=Layout::restore(&json!({"panes":["plugin:one/notes","plugin:two/notes","plugin:one/notes","plugin:/","plugin:one/../../x"],"active":"plugin:one/notes"}));
        assert_eq!(l.panes,["main","plugin:one/notes","plugin:two/notes"]);
        assert_eq!(l.active,"plugin:one/notes");
        let filtered=l.visible(|id|id.starts_with("plugin:two/"));
        assert_eq!(filtered.active,MAIN);
        assert_eq!(filtered.panes,["main","plugin:two/notes"]);
        l.remove("plugin:one/notes",true);
        assert!(l.hidden.is_empty());
        assert_eq!(l.panes,filtered.panes);
    }
    #[test]
    fn short_grid_row_spans_all_remaining_columns(){
        let mut l=Layout::restore(&json!({"mode":"grid","panes":["main","editor","shell"],"active":"editor"}));
        assert_eq!(l.navigate("Right",false),None);
        assert_eq!(l.navigate("Down",false).as_deref(),Some("shell"));
        l.swap(EDITOR,MAIN);
        assert_eq!(l.panes,["editor","main","shell"]);
        assert_eq!(l.active,EDITOR);
        assert_eq!(l.navigate("Down",false).as_deref(),Some("shell"));
        l.remove(EDITOR,true);
        assert_eq!(l.active,MAIN);
        assert!(!l.remove(MAIN,true));
    }
    #[test]
    fn split_groups_keep_separate_ratios_focus_and_history(){
        let mut l=Layout::default();
        l.place(EDITOR,Some(Mode::Columns));
        l.resize(33.);
        l.place("shell",None);
        l.place("review",Some(Mode::Rows));
        l.resize(61.);
        let mut l:Layout=serde_json::from_slice(&serde_json::to_vec(&l).unwrap()).unwrap();
        let windows=l.windows();
        assert_eq!(windows.len(),2);
        assert_eq!(windows[0].panes,["main","editor"]);
        assert_eq!(windows[1].panes,["shell","review"]);
        assert_eq!(l.window().mode,Mode::Rows);
        assert_eq!(l.window().ratio,61.);
        assert!(l.focus(MAIN));
        assert_eq!(l.window().ratio,33.);
        assert_eq!(l.window().mode,Mode::Columns);
        l.focus(EDITOR);
        assert_eq!(l.navigate("Right",false).as_deref(),Some("shell"));
        assert!(l.focus("review"));
        l.remove("review",true);
        assert_eq!(l.hidden,["review"]);
        assert_eq!(l.active,"shell");
        assert_eq!(l.window().panes,["shell"]);
        assert_eq!(l.visible(|id|id=="editor").active,MAIN);
        l.place("review",None);
        assert!(l.hidden.is_empty());
        assert!(l.focus("shell"));
    }
}
