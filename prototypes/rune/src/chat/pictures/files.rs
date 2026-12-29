//! File references belong to an individual reply. A later turn may write
//! different bytes at the same path. Never send these references to the web.
use super::*;
use std::path::{Component,Path};

#[derive(Default)]
pub(super) struct Previews{
    restricted:HashSet<String>,
    images:VecDeque<(Source,Option<Image>)>,
    pending:HashSet<Source>,
}

#[derive(Clone,Hash,Eq,PartialEq)]
struct Source{
    session:String,
    message:String,
    path:String,
    workspace:bool,
}

impl Previews{
    pub(super) fn clear(&mut self){
        self.images.clear();
        self.pending.clear();
    }
}

pub(crate) fn capabilities(s:&mut State,machine:&str,hello:&Value){
    let machines=&mut s.chat.pictures.files.restricted;
    if hello["capabilities"]["images.workspace"]==1 {machines.insert(machine.into());}
    else{machines.remove(machine);}
}

fn parse(dest:&str)->Option<(String,bool)>{
    if dest.len()>4096 || dest.starts_with("//"){return None;}
    let path=if dest.get(..7).is_some_and(|p|p.eq_ignore_ascii_case("file://")){
        url::Url::parse(dest).ok()?.to_file_path().ok()?.into_os_string().into_string().ok()?
    }else{
        percent_encoding::percent_decode_str(dest).decode_utf8().ok()?.into_owned()
    };
    if path.contains(char::is_control) || path.contains(':') || path.contains('\\') || path.starts_with("//"){return None;}
    let p=Path::new(&path);
    if !matches!(p.extension()?.to_str()?.to_ascii_lowercase().as_str(),"png"|"gif"|"webp"|"jpeg"|"jpg"){return None;}
    let workspace=!path.starts_with("~/") && p.components().all(|c|match c{
        Component::Normal(name)=>name!=".git",
        Component::CurDir=>true,
        _=>false,
    });
    Some((path,workspace))
}

fn fetch(s:&mut State,source:Source,explicit:bool,tx:&mut Tx){
    if s.sample || s.active.as_ref()!=Some(&source.session) {return;}
    let Some(thread)=current(s) else{return};
    if !thread.items.iter().any(|i|matches!(i,Item::Assistant{id,..} if id==&source.message)){return;}
    let machine=thread.machine.clone();
    let gallery=&mut s.chat.pictures.files;
    let restricted=source.workspace && gallery.restricted.contains(&machine);
    if !explicit && (!restricted || gallery.images.iter().any(|(k,_)|k==&source)){return;}
    if gallery.pending.len()>=4 || !gallery.pending.insert(source.clone()){return;}
    let generation=s.chat.generation;
    s.request(&machine,"images.file",json!({"id":source.session,"path":source.path,"workspaceOnly":restricted}),move|s,result,_|{
        if generation!=s.chat.generation || s.active.as_ref()!=Some(&source.session){return;}
        let gallery=&mut s.chat.pictures;
        gallery.files.pending.remove(&source);
        let img=result.ok().and_then(|value|gallery.decode(value,1200.));
        let images=&mut gallery.files.images;
        images.retain(|(saved,_)|*saved!=source);
        if images.len()>=16 {images.pop_front();}
        images.push_back((source,img));
    });
    tx.request_poll();
}

// Markdown's image callback can outlive a render. Capture only the active
// reply's preview handles and re-check the live session in fetch().
pub(in crate::chat) fn file(s:&State,message:&str)->impl Fn(&str,&str)->Option<El> + use<> {
    let gallery=&s.chat.pictures.files;
    let session=s.active.clone().filter(|_|!s.sample && current(s).is_some());
    let permitted=current(s).is_some_and(|thread|gallery.restricted.contains(&thread.machine));
    let belongs=|src:&Source|Some(&src.session)==session.as_ref() && src.message==message;
    let images=gallery.images.iter().filter(|(src,_)|belongs(src)).cloned().collect::<Vec<_>>();
    let loading=gallery.pending.iter().filter(|src|belongs(src)).cloned().collect::<HashSet<_>>();
    let message=message.to_owned();
    let t=s.theme.clone();
    let next=std::cell::Cell::new(0);
    move|dest,alt|{
    let index=next.get();
    if index>=8{return None;}
    let (path,workspace)=parse(dest)?;
    let source=Source{session:session.clone()?,message:message.clone(),path,workspace};
    next.set(index+1);
    let auto=workspace && permitted;
    let key=format!("chat-picture-{message}-{index}");
    let title=if alt.is_empty(){&source.path}else{alt};
    let display=images.iter().find(|(k,_)|k==&source);
    let tile=col().key(key).w_full().max_w(480.).gap(6.).padding(8.).radius(10.)
        .fill(c(t.elevated)).border(1.,c(t.divider)).hover(c(t.hover)).role("button").focusable(true);
    if let Some((_,Some(image)))=display && image.error().is_none(){
        let picture=image.clone();
        return Some(tile.label(format!("Open image {title}"))
            .child(el().w_full().h(210.).radius(6.).fill(c(t.background)).pixels_fit(image.pixels(),SurfaceFit::Fit))
            .child(label(title,12.,430.,t.muted).truncate())
            .on_press(move|s:&mut State,tx:&mut Tx|s.chat.pictures.show(picture.clone(),tx)));
    }
    let pending=loading.contains(&source);
    let status=if pending{"Loading image…"}else if display.is_some(){"Image unavailable · Retry"}else{"Load image"};
    let target=source.clone();
    let mut tile=tile.label(format!("{status} {}",source.path))
        .child(row().w_full().center_y().gap(7.).child(icon("image",14.,t.accent))
            .child(label(status,13.,530.,t.accent))
            .child(label(&source.path,12.,420.,t.muted).wrap_anywhere().grow(1.).min_w(0.)))
        .on_press(move|s:&mut State,tx:&mut Tx|fetch(s,target.clone(),true,tx));
    if auto && !pending && display.is_none(){
        tile=tile.on_visible(move|s:&mut State,visible,tx|if visible{fetch(s,source.clone(),false,tx)});
    }
    Some(tile)
    }
}

#[cfg(test)]
mod tests{
    use super::*;
    #[test]
    fn only_workspace_images_can_load_passively(){
        assert_eq!(parse("./media/bl%C3%A5%20billede.JPG"),Some(("./media/blå billede.JPG".into(),true)));
        for reference in ["../outside.png","%2e%2e/secret.png","file:///tmp/file.jpg","~/shot.png","/root.png","a/.git/x.gif"]{
            assert!(!parse(reference).unwrap().1,"{reference}");
        }
        for reference in ["https://example.test/x.jpg","//example.test/x.png","data:image/png;base64,abc",
            "file://elsewhere/file.jpg","smb://host/share.png","script.svg","photo%00.jpg","%2f%2fserver/img.png"]{
            assert!(parse(reference).is_none(),"{reference}");
        }
    }
}
