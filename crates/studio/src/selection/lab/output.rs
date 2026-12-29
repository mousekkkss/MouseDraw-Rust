use super::*;
use mousedraw_selection::lab;
use mousedraw_canvas::Tiles;

#[derive(Debug,Clone,Copy,PartialEq,Eq,Default)]
pub(super) enum Output{
    #[default] Selection,Mask,GroupMask,Masked,Isolated,Channel,Project,MaskedProject,Groups,Copies,Channels,
}
impl Output{
    pub fn title(self)->&'static str{
        match self{
            Self::Selection=>"选区",Self::Mask=>"图层蒙版",Self::GroupMask=>"图层组蒙版",
            Self::Masked=>"新建带蒙版图层",Self::Isolated=>"新建抠图图层",Self::Channel=>"新建选区通道",
            Self::Project=>"新建抠图工程",Self::MaskedProject=>"新建带蒙版工程",Self::Groups=>"每个对象一个蒙版组",
            Self::Copies=>"蒙版组与源图副本",Self::Channels=>"分别存为选区通道",
        }
    }
    pub fn splits(self)->bool{matches!(self,Self::Groups|Self::Copies|Self::Channels)}
    pub fn image(self)->bool{matches!(self,Self::Masked|Self::Isolated|Self::Project|Self::MaskedProject)}
}
#[derive(Clone,Copy,PartialEq,Eq)]
pub(super) enum Scope{Visible,Active,Selected,Group}
pub(super) fn source(d:&Document,kind:Scope,selected:&[u64],options:&mut Analysis)->Document{
    let mut src=d.clone();
    options.source=if kind==Scope::Active&&!d.active_layer().group{Source::Layer(d.active)}else{Source::Merged};
    if matches!(kind,Scope::Selected|Scope::Group){
        let group=if d.active_layer().group{Some(d.active)}else{d.active_layer().parent};
        for layer in &mut src.layers{
            if layer.group{continue;}
            let ancestors=d.ancestors(layer.id).map(|p|p.id);
            let keep=if kind==Scope::Selected{
                selected.contains(&layer.id)||ancestors.into_iter().any(|id|selected.contains(&id))
            }else{group.is_none_or(|a|ancestors.into_iter().any(|id|id==a))};
            layer.visible&=keep;
        }
    }
    src
}
fn attach(d:&mut Document,pixels:Tiles,name:&str,sel:Option<&Selection>,parent:Option<u64>,w:Work<'_>)->Result<(),String>{
    let mut row=Layer::empty(d.next_id(),name);
    row.parent=parent;row.pixels=pixels;
    if let Some(m)=sel{w.reserve(m.bytes()*4)?;m.install_mask(&mut row);}
    d.active=row.id;d.edit_mask=false;d.layers.push(row);
    Ok(())
}
pub(super) fn apply(d:&Document,mut o:Analysis,scope:Scope,selected:&[u64],output:Output,w:Work<'_>)->Result<Answer,String>{
    let src=source(d,scope,selected,&mut o);
    let mut result=lab::analyze(&src,&o,w)?;
    if result.bounds().is_none(){return Err("尚未选中像素，请调整参数或添加笔迹".into());}
    let mut next=d.clone();
    let w=w.reserve(result.bytes())?;
    if o.kind==Kind::Objects{
        let items=mask::objects(&result,o.minimum,o.cutoff,o.diagonal,o.largest,w)?;
        if items.is_empty(){return Err("没有找到符合条件的对象".into());}
        let mut local=w.reserve(items.iter().map(|m|m.mask.bytes()).sum())?;
        if output.splits(){
            let pixels=if output==Output::Copies{
                let pixels=lab::cutout(&src,&o,&result,false,local)?;
                local=local.reserve(pixels.len()*tiles::BYTES)?;
                Some(pixels)
            }else{None};
            for (i,obj) in items.iter().enumerate(){
                w.check()?;
                let name=format!("对象 {}",i+1);
                if output==Output::Channels{
                    let data=mask::channel_tiles(&obj.mask,local)?;
                    local=local.reserve(data.len()*tiles::BYTES)?;
                    mask::add_channel(&mut next,Channel::new(name),data)?;
                }else{
                    let id=next.next_id();
                    let mut group=Layer::empty(id,&name);
                    group.group=true;group.passthrough=true;
                    local=local.reserve(obj.mask.bytes()*4)?;
                    obj.mask.install_mask(&mut group);
                    next.layers.push(group);
                    if let Some(data)=pixels.as_ref(){attach(&mut next,data.clone(),&name,None,Some(id),local)?;}
                    next.active=id;next.edit_mask=false;
                }
            }
            next.canonicalize()?;next.validate()?;
            return Ok(Answer::Document(Box::new(next),None));
        }
        let mut merged=Selection::new(d.dimensions(),0);
        for part in items{
            merged=mask::combine(Some(&merged),&part.mask,Mode::Add,local.reserve(merged.bytes())?)?;
        }
        result=merged;
    }
    let label=title(o.kind);
    match output{
        Output::Selection=>return Ok(Answer::Selection(Some(result))),
        Output::Mask|Output::GroupMask=>{
            let target=if output==Output::Mask||d.active_layer().group{d.active}
                else{d.active_layer().parent.ok_or("当前图层没有所属组")?};
            if !d.editable(target){return Err("请先解除图层或组锁定".into());}
            let layer=next.layers.iter_mut().find(|l|l.id==target).ok_or("找不到目标图层")?;
            w.reserve(result.bytes()*4)?;
            result.install_mask(layer);
        }
        Output::Channel=>{
            mask::add_channel(&mut next,Channel::new(label),mask::channel_tiles(&result,w)?)?;
        }
        Output::Masked|Output::Isolated|Output::Project|Output::MaskedProject=>{
            let project=matches!(output,Output::Project|Output::MaskedProject);
            let layer_mask=matches!(output,Output::Masked|Output::MaskedProject);
            let pixels=lab::cutout(&src,&o,&result,!layer_mask,w)?;
            let w=w.reserve(pixels.len()*tiles::BYTES)?;
            if project{
                next=Document::new(d.width,d.height,d.depth)?;
                next.layers.clear();next.dpi=d.dpi;next.paper=None;
            }
            attach(&mut next,pixels,label,layer_mask.then_some(&result),None,w)?;
            if project{
                next.validate()?;
                return Ok(Answer::Open(Box::new(next),format!("{label} · 抠图")));
            }
        }
        _=>return Err("此操作需要使用对象选择".into()),
    }
    next.validate()?;
    Ok(Answer::Document(Box::new(next),None))
}
