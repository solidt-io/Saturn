//! An inline Markdown preview is a read initiated by an incoming message.
//! Keep it inside the session directory, even if a component is replaced.
use anyhow::{Result,bail,ensure};
use rustix::fs::{open,openat,Mode,OFlags};
use saturn_base::{images::read_picture_file,protocol::ImageUpload};
use std::path::{Component,Path};

pub(super) fn read_workspace(cwd:&str, name:&str)->Result<ImageUpload>{
    let path=Path::new(name);
    ensure!(name.len()<=4096 && !name.contains(char::is_control),"Invalid picture path");
    let flags=OFlags::RDONLY|OFlags::NOFOLLOW|OFlags::CLOEXEC|OFlags::NONBLOCK;
    let mut parent=open(cwd,flags|OFlags::DIRECTORY,Mode::empty())?;
    let mut parts=path.components().peekable();
    while let Some(part)=parts.next(){
        if part==Component::CurDir {continue;}
        let Component::Normal(segment)=part else{bail!("Choose a picture inside this workspace")};
        ensure!(segment!=".git","Not a workspace picture");
        if parts.peek().is_none(){
            let file=openat(parent,segment,flags,Mode::empty())?;
            return read_picture_file(file.into(),path);
        }
        parent=openat(parent,segment,flags|OFlags::DIRECTORY,Mode::empty())?;
    }
    bail!("Missing picture")
}

#[cfg(test)]
mod tests{
    use super::*;
    #[test]
    fn inline_images_are_relative_and_never_follow_links()->Result<()>{
        use std::{fs,os::unix::fs::symlink};
        let root=tempfile::tempdir()?;
        let work=root.path().join("repo");
        fs::create_dir_all(work.join("media"))?;
        let cwd=work.to_str().unwrap();
        fs::write(work.join("media/test.png"), b"picture")?;
        fs::write(root.path().join("private.jpg"), b"unrelated")?;
        symlink(root.path(),work.join("other"))?;
        symlink("../private.jpg",work.join("shortcut.png"))?;
        let result=read_workspace(cwd,"./media/test.png")?;
        assert_eq!(saturn_base::images::decode_b64(&result.data),b"picture");
        for name in ["../private.jpg","media/../../private.jpg","other/private.jpg","shortcut.png","/other.png",".",""]{
            assert!(read_workspace(cwd,name).is_err(),"{name}");
        }
        Ok(())
    }
}
