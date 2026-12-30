use super::*;
use crate::clean;
use edits::{Merge,Paste,geometry::{Basis,Layout}};
use mousedraw_selection as sel;

fn patch(d:&mut Document,id:u64,p:&Value)->Result<()>{
    let map=p.as_object().ok_or("图层属性需要对象")?;
    let restricted=map.keys().any(|k|!matches!(k.as_str(),"name"|"visible"|"locked"|"colorTag"|"tag"|"collapsed"));
    if restricted&&d.ancestors(id).any(|l|l.locked){return Err("图层组已锁定".into());}
    let l=d.layer_mut(id).ok_or("找不到图层")?;
    if restricted&&l.locked{return Err("图层已锁定".into());}
    for (k,value) in map{
        let yes=||value.as_bool().ok_or("图层开关无效");
        match k.as_str(){
            "name"=>l.name=clean(field(p,"name"),"图层",120),
            "opacity"=>l.opacity=unit(p,k)?,
            "fillOpacity"=>l.fill_opacity=unit(p,k)?,
            "maskDensity"=>l.mask_density=unit(p,k)?,
            "maskFeather"=>{
                if l.mask.is_none(){return Err("此图层没有蒙版".into());}
                l.set_mask_feather(value.as_f64().ok_or("蒙版羽化半径无效")?)?;
            }
            "visible"=>l.visible=yes()?,
            "locked"=>l.locked=yes()?,
            "positionLock"=>l.lock_position=yes()?,
            "pixelLock"=>l.lock_pixels=yes()?,
            "alphaLock"=>l.alpha_lock=yes()?,
            "maskEnabled"=>l.mask_enabled=yes()?,
            "maskLinked"=>l.mask_linked=yes()?,
            "clip"=>l.clip=yes()?,
            "collapsed"=>l.expanded=!yes()?,
            "blend"=>{
                l.passthrough=l.group&&value=="pass";
                if !l.passthrough{l.blend=blend(p)?;}
            }
            "adjustment"=>{
                if !mousedraw_canvas::effect::adjustment(l){return Err("仅调整图层允许修改色调参数".into());}
                mousedraw_canvas::effect::set_adjustment(l,&mousedraw_tone::legacy(value)?)?;
            }
            "tag"=>l.tag=value.as_u64().and_then(|n|u8::try_from(n).ok()).ok_or("图层颜色标记无效")?,
            "colorTag"=>{
                let rgb=value.as_str().unwrap_or_default();
                l.tag=if rgb.is_empty(){0}else{
                    let c=hex(rgb)?;
                    mousedraw_canvas::LAYER_TAGS.iter().enumerate().min_by_key(|(_,tag)|{
                        let t=hex(tag).unwrap_or([0;4]);
                        (0..3).map(|i|u32::from(c[i].abs_diff(t[i]))).sum::<u32>()
                    }).map_or(0,|(n,_)|n as u8+1)
                };
            }
            _=>return Err("没有可用的图层属性".into()),
        }
    }
    if d.layer(id).is_some_and(|l|l.clip)&&!can_clip(d,id){return Err("剪贴蒙版需要下方的基底图层".into());}
    Ok(())
}
fn can_clip(d:&Document,id:u64)->bool{
    let parent=d.layer(id).and_then(|l|l.parent);
    d.layers.iter().take_while(|l|l.id!=id).any(|l|l.parent==parent&&!l.clip)
}
impl Playback{
    pub(super) fn layers(&mut self,op:&Value,w:&mut Work<'_>)->Result<()>{
        let d=&mut self.doc;
        match field(op,"kind"){
            "choose"=>{
                let names=op["names"].as_array().filter(|a|!a.is_empty()&&a.len()<=512).ok_or("没有指定图层名称")?;
                let mut rows=vec![];
                for name in names{
                    let id=d.layers.iter().rev().find(|l|l.name==name.as_str().unwrap_or("")&&l.group==flag(op,"group",false))
                        .ok_or("指定图层不存在")?.id;
                    if !rows.contains(&id){rows.push(id);}
                }
                d.active=*rows.last().ok_or("没有选中图层")?;
                d.edit_mask=flag(op,"mask",false);
                if d.edit_mask&&d.active_layer().mask.is_none(){return Err("此图层没有蒙版".into());}
                self.rows=rows;
            }
            "layer"=>{
                if !op["target"].is_null(){
                    let id=target(d,&op["target"])?;
                    patch(d,id,&op["patch"])?;
                }else{for &id in &self.rows{patch(d,id,&op["patch"])?;}}
            }
            "new"=>{
                let old=d.active;
                let mut layer=Layer::empty(0,"图层");
                if !op["patch"]["adjustment"].is_null(){
                    mousedraw_canvas::effect::set_adjustment(&mut layer,&mousedraw_tone::legacy(&op["patch"]["adjustment"])?)?;
                }
                let id=edits::insert_layer(d,layer)?;
                if flag(op,"below",false){
                    editor(d,|e|e.place_layer(id,old,mousedraw_canvas::Placement::Below))?;
                }
                if flag(op,"neutral",false){
                    let tone=match blend(&op["patch"])?{
                        Blend::Multiply|Blend::Darken|Blend::ColorBurn|Blend::LinearBurn|Blend::Divide=>65535,
                        Blend::Lighten|Blend::Screen|Blend::ColorDodge|Blend::Add|Blend::Difference|Blend::Exclusion|Blend::Subtract=>0,
                        _=>32768,
                    };
                    let sel=d.selection.take();
                    edits::fill(d,Pass::solid([tone,tone,tone,65535]),w)?;
                    d.selection=sel;
                }
                if flag(op,"mask",false){editor(d,|e|e.add_mask(true))?;}
                patch(d,id,&op["patch"])?;
            }
            "group"=>{
                editor(d,|e|e.group_layers(&self.rows))?;
                d.active_mut().name=clean(field(op,"name"),"组",120);
            }
            _=>return Err("图层操作无效".into()),
        }
        d.canonicalize()
    }
    pub(super) fn simple(&mut self,id:&str,ctx:&Context,w:&mut Work<'_>)->Result<()>{
        let d=&mut self.doc;
        let size=d.dimensions();
        let i=d.active_index().ok_or("没有活动图层")?;
        match id{
            "duplicate"=>{
                let mut copies=Vec::new();
                editor(d,|e|{copies=e.duplicate_layers(&self.rows)?;Ok(())})?;
                self.rows=copies;
            }
            "viaCopy"|"viaCut"=>{edits::extract(d,id=="viaCut",w)?;}
            "remove"=>editor(d,|e|e.remove_layers(&self.rows))?,
            "merge" if self.rows.len()==1=>{
                w.reserve(d.active_layer().pixels.len().saturating_mul(BYTES))?;
                editor(d,Editor::merge_down)?;
            }
            "mergeVisible"|"stamp"|"stampSelected"|"merge"|"flatten"|"mergeStack"=>{
                let how=match id{
                    "merge"=>Merge::Selected,"mergeVisible"=>Merge::Visible,"stamp"=>Merge::StampVisible,
                    "stampSelected"=>Merge::StampSelection,"mergeStack"=>Merge::Clipping,_=>Merge::Flatten,
                };
                edits::combine(d,how,&self.rows,w)?;
            }
            "link"=>{
                let link=d.active_layer().link;
                let enable=link.is_none()||self.rows.iter().any(|&id|d.layer(id).is_some_and(|l|l.link!=link));
                editor(d,|e|e.link_layers(&self.rows,enable))?;
            }
            "linked"=>{
                let key=d.active_layer().link.ok_or("当前图层没有链接")?;
                self.rows=d.layers.iter().filter(|l|l.link==Some(key)).map(|l|l.id).collect();
            }
            "ungroup"=>editor(d,Editor::ungroup)?,
            "allLayers"=>self.rows=d.layers.iter().map(|l|l.id).collect(),
            "higher"|"lower"|"top"|"bottom"=>{
                let index=match id{"higher"=>i+1,"lower"=>i.checked_sub(1).ok_or("已在底层")?,"top"=>d.layers.len()-1,_=>0};
                d.active=d.layers.get(index).ok_or("已在顶层")?.id;
                d.edit_mask=false;
                self.rows=vec![d.active];
            }
            "moveUp"|"moveDown"|"front"|"back"=>{
                let delta=match id{"moveUp"=>1,"moveDown"=> -1,"front"=>i32::MAX,_=>i32::MIN};
                editor(d,|e|e.move_layers(&self.rows,delta))?;
            }
            "clip"|"release"=>{
                if d.active_layer().locked{return Err("图层已锁定".into());}
                if id=="clip"&&!can_clip(d,d.active){return Err("没有下方图层可供剪贴".into());}
                d.active_mut().clip=id=="clip";
            }
            "releaseStack"=>{
                let parent=d.active_layer().parent;
                let base=d.layers[..=i].iter().rposition(|l|l.parent==parent&&!l.clip).ok_or("剪贴组无基底")?;
                for l in d.layers.iter_mut().skip(base+1).filter(|l|l.parent==parent){
                    if !l.clip{break;}
                    if l.locked{return Err("剪贴组包含锁定的图层".into());}
                    l.clip=false;
                }
            }
            "bake"=>mousedraw_filters::bake(d)?,
            "maskAdd"|"maskHide"=>{
                w.reserve(d.selection.as_ref().map_or(0,|s|s.bytes().saturating_mul(5)))?;
                editor(d,|e|e.add_mask(id=="maskAdd"))?;
            }
            "maskApply"|"maskDelete"=>{
                if id=="maskApply"{w.reserve(d.active_layer().pixels.len().saturating_mul(BYTES))?;}
                editor(d,|e|e.remove_mask(id=="maskApply"))?;
            }
            "maskToggle"|"maskInvert"|"maskLuma"=>{
                let l=d.active_layer();
                if l.locked{return Err("图层已锁定".into());}
                if id=="maskLuma"{
                    if l.mask.is_some(){return Err("图层已有蒙版".into());}
                    let mask=sel::extract(d,sel::Input::new(sel::Source::Layer(d.active),sel::Component::Luma),true,sel::Work::new(ctx,w.remaining()/5))?;
                    mask.install_mask(d.active_mut());
                }else{
                    let tiles=l.mask.as_ref().ok_or("此图层没有蒙版")?;
                    if id=="maskToggle"{d.active_mut().mask_enabled=!l.mask_enabled;}
                    else{
                        w.reserve(tiles.len().saturating_mul(BYTES*2))?;
                        let mut mask=Selection::from_alpha(size,tiles,l.mask_default);
                        let (density,enabled)=(l.mask_density,l.mask_enabled);
                        mask.invert();mask.install_mask(d.active_mut());
                        d.active_mut().mask_density=density;
                        d.active_mut().mask_enabled=enabled;
                    }
                }
            }
            "useMask"|"useLayer"=>{
                if id=="useMask"&&d.active_layer().mask.is_none(){return Err("此图层没有蒙版".into());}
                d.edit_mask=id=="useMask";
            }
            "all"=>d.selection=Some(Selection::new(size,65535)),
            "none"=>d.selection=None,
            "inverse"=>{
                let mask=d.selection.as_mut().ok_or("请先建立选区")?;
                w.reserve(mask.bytes())?;mask.invert();
            }
            "reselect"=>d.selection=Some(self.previous.clone().filter(|s|s.size()==size).ok_or("没有上一个选区")?),
            "clearLayer"=>edits::clear::content(d,w)?,
            "clear"|"clearOutside"=>{
                if id=="clearOutside"&&d.selection.is_none(){return Err("请先建立选区".into());}
                edits::fill(d,Pass::clear(id=="clearOutside"),w)?;
            }
            "foreground"|"background"=>edits::fill(d,Pass::solid(if id=="foreground"{self.colors.fg}else{self.colors.bg}),w)?,
            "collapseGroups"|"expandGroups"=>for l in &mut d.layers{if l.group{l.expanded=id=="expandGroups";}},
            "cropSelection"=>{
                let rect=d.selection.as_ref().and_then(Selection::bounds).ok_or("请先建立选区")?;
                Layout::crop(size,rect.map(|v|v as i32))?.apply(d,w)?;
            }
            "flipX"|"flipY"|"left"|"right"|"half"=>{
                let basis=match id{
                    "flipX"=>Basis::FlipX,"flipY"=>Basis::FlipY,"left"=>Basis::Counterclockwise,"right"=>Basis::Clockwise,_=>Basis::Half,
                };
                Layout::turn(size,basis).apply(d,w)?;
            }
            "copy"|"copyAll"|"cut"=>{
                self.clip=Some(edits::copy(d,id=="copyAll",w)?);
                if id=="cut"{edits::fill(d,Pass::clear(false),w)?;}
            }
            "paste"|"pasteInside"|"pasteOutside"=>{
                let mode=match id{"pasteInside"=>Paste::Inside,"pasteOutside"=>Paste::Outside,_=>Paste::Place};
                edits::paste(d,self.clip.as_ref().ok_or("请先在当前动作中复制像素")?,mode,w)?;
            }
            _=>return Err("未知动作命令".into())
        }
        Ok(())
    }
}
