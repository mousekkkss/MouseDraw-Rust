//! Local vector import. Image and font references cannot access the host.
use super::*;
use resvg::{tiny_skia,usvg};

const SVG:&str="SVG 结构无效或含不支持的外部对象";
const KEY:&str="interchange.svg";
fn validate(bytes:&[u8],budget:usize)->Result<()>{
    if bytes.len()>8<<20||bytes.len().saturating_mul(8)>budget{return Err(LIMIT.into());}
    let xml=std::str::from_utf8(bytes).map_err(|_|SVG)?.trim_start_matches('\u{feff}');
    let tree=roxmltree::Document::parse_with_options(xml,roxmltree::ParsingOptions{allow_dtd:false,nodes_limit:65536}).map_err(|_|SVG)?;
    if !tree.root_element().has_tag_name("svg"){return Err(SVG.into());}
    let mut count=0usize;
    for item in tree.descendants().filter(roxmltree::Node::is_element){
        count+=1;
        if count.saturating_mul(1024)>budget/2||item.ancestors().take(66).count()>64{return Err(LIMIT.into());}
        if matches!(item.tag_name().name(),"script"|"foreignObject"|"image"|"filter"|"iframe"|"font-face-uri"|
            "audio"|"video"|"animate"|"animateTransform"|"set"){
            return Err(SVG.into());
        }
        if item.has_tag_name("text"){return Err("这份 SVG 含文本，请先转为轮廓再导入，避免字形丢失".into());}
        for a in item.attributes(){
            if a.name().starts_with("on")||a.name()=="href"&&!a.value().starts_with('#'){
                return Err(SVG.into());
            }
            if a.value().contains("url(")&&a.value().split("url(").skip(1).any(|s|!s.trim_start().starts_with('#')){
                return Err(SVG.into());
            }
        }
        if item.has_tag_name("style")&&item.text().is_some_and(|v|v.contains("@import")||v.contains("url(")){return Err(SVG.into());}
    }
    Ok(())
}
pub(super) fn open(data:Vec<u8>,budget:usize,ctx:&Context)->Result<Imported>{
    ctx.checkpoint()?;
    validate(&data,budget)?;
    let options=usvg::Options{
        image_href_resolver:usvg::ImageHrefResolver{
            resolve_data:Box::new(|_,_,_|None),resolve_string:Box::new(|_,_|None),
        },
        ..Default::default()
    };
    let tree=usvg::Tree::from_data(&data,&options).map_err(|_|SVG)?;
    ctx.checkpoint()?;
    let size=tree.size().to_int_size();
    let [w,h]=[size.width(),size.height()];
    safe_size([w,h])?;
    let required=u64::from(w)*u64::from(h)*12+data.len() as u64*5;
    let mut free=budget.checked_sub(usize::try_from(required).map_err(|_|LIMIT)?).ok_or(LIMIT)?;
    let mut pix=tiny_skia::Pixmap::new(w,h).ok_or(LIMIT)?;
    resvg::render(&tree,tiny_skia::Transform::identity(),&mut pix.as_mut());
    ctx.checkpoint()?;
    let mut d=Document::new(w,h,Depth::Eight)?;
    d.dpi=96.;d.paper=None;
    let mut l=Layer::empty(1,"SVG");
    for y in 0..h{
        if y%16==0{ctx.checkpoint()?;}
        let start=y as usize*w as usize;
        bitmap::row(&mut l,w,[0,y as i32],[w,h],&mut free,|x|{
            let p=pix.pixels()[start+x].demultiply();
            mousedraw_canvas::rgba16([p.red(),p.green(),p.blue(),p.alpha()])
        })?;
    }
    d.assets.insert(KEY.into(),data.into());
    l.metadata.insert("interchange.source".into(),serde_json::json!(KEY).to_string().into());
    d.layers=vec![l,Layer::empty(2,"图层 1")];
    d.active=2;
    Ok(Imported{doc:d,warnings:vec!["SVG 原始轮廓已保留在工程中，当前图层按像素编辑".into()]})
}
/// Re-export the source vector explicitly. Raster changes are not silently
/// substituted for paths, and the source is always validated when written.
pub fn write_svg<W:Write>(mut sink:W,doc:&Document,budget:usize,ctx:&Context)->Result<()>{
    let source=doc.assets.get(KEY).ok_or("当前工程不含 SVG 原件")?;
    validate(source,budget)?;
    for chunk in source.chunks(65536){ctx.checkpoint()?;sink.write_all(chunk).map_err(err)?;}
    sink.flush().map_err(err)
}
