//! Independent checker fixtures. This example does not accept user artwork.
use std::{fs,io::BufWriter};
use mousedraw_canvas::{Depth,Document,Layer,Tiles};
use mousedraw_psd::{CHANNELS_KEY,Format,Mode,read,write};
use mousedraw_workset::Context;
fn main()->Result<(),String>{
    let ctx=Context::standalone();
    let io=|e:std::io::Error|e.to_string();
    let mut doc=Document::new(17,9,Depth::Sixteen)?;
    doc.paper=None;
    let mut base=Layer::empty(9,"蓝色 / 光");
    let mut mask=Tiles::default();
    let mut extra=Tiles::default();
    for y in 0..doc.height{
        for x in 0..doc.width{
            let n=(x+y*doc.width) as u16;
            base.pixels.row_mut(x,y,doc.width)[0]=[n*371,1+n,65535-n,n*19];
            mask.row_mut(x,y,doc.width)[0][3]=65535-n*11;
            extra.row_mut(x,y,doc.width)[0][3]=n*191;
        }
    }
    base.mask=Some(mask);
    let mut folder=Layer::empty(18,"文件夹");
    folder.group=true;folder.passthrough=true;
    let mut child=Layer::empty(23,"透明画层");
    child.parent=Some(18);
    doc.layers=vec![base,child,folder];
    doc.active=9;
    doc.planes.insert("spot".into(),extra);
    doc.metadata.insert(CHANNELS_KEY.into(),r#"[{"plane":"spot","name":"保护轮廓"}]"#.into());
    for (ext,format) in [("psd",Format::Psd),("psb",Format::Psb)]{
        let path=format!("synthetic-rgba16.{ext}");
        let f=fs::File::options().write(true).create_new(true).open(&path).map_err(io)?;
        write(BufWriter::new(f),&doc,format,32<<20,&ctx)?;
        let check=read(fs::File::open(&path).map_err(io)?,Mode::Layers,32<<20,&ctx)?;
        assert_eq!(check.doc.layers.len(),3);
        assert_eq!(check.doc.active_layer().pixels.pixel(16,8),doc.active_layer().pixels.pixel(16,8));
        println!("written {path}");
    }
    Ok(())
}
