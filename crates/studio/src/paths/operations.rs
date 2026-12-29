use super::*;
use mousedraw_canvas::effect;
mod paint;
pub(super) use paint::Paint;

fn insert(d:&mut Document,name:&str)->Result<u64,String>{
    if d.layers.len()>=mousedraw_canvas::MAX_LAYERS{return Err("图层数已达上限".into());}
    let i=d.active_index().ok_or("找不到活动图层")?;
    let old=d.active_layer();let group=old.group;
    let id=d.next_id();
    let mut layer=Layer::empty(id,name);
    layer.parent=if group{Some(old.id)}else{old.parent};
    if layer.parent.is_some_and(|id|!d.editable(id)){return Err("目标图层组已锁定或隐藏".into());}
    d.layers.insert(i+usize::from(!group),layer);
    d.active=id;d.edit_mask=false;
    d.canonicalize()?;Ok(id)
}
fn get(d:&Document,t:&Target)->Result<Option<Vector>,String>{
    let layer=|id|d.layer(id).ok_or("未找到原图层");
    match t{
        Target::Work=>path::work_path(d),
        Target::Named(id)=>Ok(path::book(d)?.items.into_iter().find(|p|&p.id==id).map(|p|p.vector)),
        Target::Mask(id)=>Ok(path::layer_mask(layer(*id)?)?.map(|v|v.vector)),
        Target::Layer(id)=>path::layer_vector(layer(*id)?),
        _=>Ok(None),
    }
}
pub(super) fn source(d:&Document,t:&Target)->Result<Vector,String>{
    get(d,t)?.ok_or_else(||"请选择工作路径、已存储的路径或矢量图层".into())
}
fn editable(d:&Document,id:u64)->Result<&Layer,String>{
    let row=d.layer(id).ok_or("原图层已移除")?;
    if !d.editable(id)||row.lock_pixels{return Err("请先解锁并显示目标图层".into());}
    Ok(row)
}
fn install_layer(d:&mut Document,id:u64,vector:&Vector,w:Work<'_>)->Result<(),String>{
    let row=editable(d,id)?;
    if row.group||row.alpha_lock||effect::has_stack(row)||effect::adjustment(row)||effect::text(row){
        return Err("目标图层带有蒙版以外的可编辑内容或透明度锁定，请先处理该图层".into());
    }
    if !effect::vector(row)&&!row.pixels.is_empty(){return Err("无法将普通像素层替换为矢量图层".into());}
    if vector.items.iter().any(|c|c.rest.get("trace").is_some_and(|v|!v.is_null())){
        return Err("此旧矢量图层含嵌入式笔迹，保留原始内容。可复制路径至新图层后编辑".into());
    }
    let mut pixels=path::project(vector,d.dimensions(),w)?;
    if d.depth==Depth::Eight{paint::quantize(&mut pixels,w)?;}
    let row=d.layer_mut(id).ok_or("未找到目标图层")?;
    path::put_layer_vector(row,Some(vector))?;
    row.forget_exterior(false);row.pixels=pixels;
    Ok(())
}
pub(super) fn install(d:&mut Document,target:Target,mut data:Vector,w:Work<'_>)->Result<Option<Target>,String>{
    let mut focus=target;
    match &focus{
        Target::Work=>path::set_work(d,(!data.items.is_empty()).then_some(&data))?,
        Target::Named(id)=>{
            let mut book=path::book(d)?;
            if data.items.is_empty(){book.remove(id);}
            else{book.items.iter_mut().find(|v|&v.id==id).ok_or("原路径已删除")?.vector=data;}
            path::set_book(d,&book)?;
        }
        Target::Layer(id)=>install_layer(d,*id,&data,w)?,
        Target::Mask(id)=>{
            let row=editable(d,*id)?;
            let mut settings=path::layer_mask(row)?.ok_or("原矢量蒙版已删除")?;
            settings.vector=data;
            path::set_mask(d,*id,Some(&settings),w)?;
        }
        Target::New(ink)=>{
            data.ink=*ink;
            let new_id=insert(d,if *ink{"矢量图层"}else{"形状"})?;
            install_layer(d,new_id,&data,w)?;
            focus=Target::Layer(new_id);
        }
        Target::Pixels=>{
            let pixels=path::project(&data,d.dimensions(),w)?;
            paint::write_pixels(d,&pixels,w)?;
            return Ok(None);
        }
    }
    Ok(Some(focus))
}
impl Preferences{
    pub(super) fn color_curve(&self,c:&mut Curve,fg:[u16;3],pen:bool){
        let line=pen||c.shape.as_ref().is_some_and(|g|matches!(g.kind,Kind::Line|Kind::Arrow));
        let first=if self.use_foreground{fg}else{self.color.map(|v|v as u16*257)};
        let stroke=if self.use_foreground&&line{fg}else{self.ink.map(|v|v as u16*257)};
        c.fill=path::hex(first);c.color=path::hex(stroke);
        c.width=self.width;c.opacity=self.opacity;c.filled=!line&&self.fill;
        c.stroked=line||self.stroke||!c.filled;
        c.style.fill16=Some(first);c.style.stroke16=Some(stroke);c.style.second16=None;
        c.style.ink=self.paint;c.style.second=path::hex(self.second.map(|v|v as u16*257));
        c.style.scale=self.scale;c.style.angle=self.angle;
        c.style.align=if line{Align::Center}else{self.align};
        c.style.cap=if pen{Cap::Round}else{self.cap};
        c.style.join=if pen{Join::Round}else{self.join};
        c.style.length=self.length;c.style.gap=self.gap;c.style.dash=self.dash;c.style.offset=self.offset;
        c.style.arrow=if !pen&&(self.heads&&line||c.shape.as_ref().is_some_and(|v|v.kind==Kind::Arrow)){Some(self.arrow.clone())}else{None};
    }
}
impl Desk{
    pub(super) fn path_rgb(&self)->[u16;3]{
        let [r,g,b,_]=self.color16();[r,g,b]
    }
    pub(super) fn append_path(&mut self,target:Target,delta:Vector,operation:Option<Op>,title:&'static str){
        self.path_job(title,move|d,w|{
            let mut target=target;
            let mut data=match &target{
                Target::New(_)|Target::Pixels=>Vector::default(),
                Target::Work if operation.is_none()=>Vector::default(),
                Target::Work=>get(d,&target)?.unwrap_or_default(),
                Target::Layer(id)=>{
                    let existing=path::layer_vector(d.layer(*id).ok_or("图层已删除")?)?;
                    if let Some(existing)=existing{existing}else{
                        target=Target::New(delta.ink);Vector::default()
                    }
                }
                _=>source(d,&target)?,
            };
            for (i,mut curve) in delta.items.into_iter().enumerate(){
                if i==0&&!data.items.is_empty(){curve.style.op=operation;}
                data.push(curve)?;
            }
            install(d,target,data,w)
        });
    }
    pub(super) fn new_ink_layer(&mut self){
        self.path_job("新建矢量图层",|d,w|install(d,Target::New(true),Vector{ink:true,..Default::default()},w));
    }
    pub(super) fn path_selection(&mut self,target:Target,mode:Mode,feather:f32,aa:bool){
        self.path_job("从路径建立选区",move|d,w|{
            let path=source(d,&target)?;
            let mut selection=path::coverage(&path,d.dimensions(),aa,w)?;
            if feather>0.{
                selection=mask::modify(&selection,mask::Modify::Feather,feather,false,mask::Corner::Sharp,w.reserve(selection.bytes())?)?;
            }
            d.selection=Some(mask::combine(d.selection.as_ref(),&selection,mode,w.reserve(selection.bytes())?)?);
            Ok(None)
        });
    }
    pub(super) fn trace_path(&mut self,tolerance:f64,threshold:u16){
        self.path_job("从选区建立工作路径",move|d,w|{
            let current=d.selection.as_ref().ok_or("请先建立选区")?;
            let data=path::trace(current,threshold,tolerance,w)?;
            install(d,Target::Work,data,w)
        });
    }
    pub(super) fn mask_from_path(&mut self,mode:u8){
        let current=self.paths.current.clone();
        self.path_job("添加矢量蒙版",move|d,w|{
            let id=d.active;
            let row=editable(d,id)?;
            if row.group{return Err("请先选择普通图层".into());}
            if path::layer_mask(row)?.is_some(){return Err("当前图层已有矢量蒙版，请编辑蒙版属性".into());}
            let mut vector=if mode==0||mode==3{source(d,&current)?}else{Vector::default()};
            if mode!=0{
                let [width,height]=d.dimensions();
                let mut c=Primitive::new(Kind::Rect,Point::ZERO,Point::new(width as f64,height as f64)).build("border")?;
                c.opacity=if mode==2{0.}else{1.};
                if mode==3{c.style.op=Some(Op::Xor);}
                vector.push(c)?;
            }
            path::set_mask(d,id,Some(&Mask::new(vector)),w)?;
            Ok(Some(Target::Mask(id)))
        });
    }
    pub(super) fn open_vector_mask(&mut self){
        let id=self.editor.doc().active;
        self.paths.show_dialog(Dialog::Mask{id,draft:None});
    }
    pub(super) fn commit_vector_mask(&mut self,id:u64,m:Option<Mask>){
        self.path_job("矢量蒙版属性",move|d,w|{
            editable(d,id)?;
            path::set_mask(d,id,m.as_ref(),w)?;
            Ok(Some(if m.is_some(){Target::Mask(id)}else{Target::Work}))
        });
    }
    pub(super) fn flatten_path(&mut self,id:u64){
        self.path_job("栅格化矢量图层",move|d,_|{
            let old=editable(d,id)?;
            if !effect::vector(old){return Err("该图层没有矢量内容".into());}
            path::put_layer_vector(d.layer_mut(id).ok_or("原图层已删除")?,None)?;
            Ok(Some(Target::Work))
        });
    }
    pub(super) fn mask_to_pixels(&mut self,id:u64,m:Mask){
        self.path_job("转换为像素蒙版",move|d,w|{
            let row=editable(d,id)?;
            if row.mask.is_some(){return Err("目标图层已有像素蒙版，转换已取消".into());}
            let selection=m.rasterize(d.dimensions(),w)?;
            w.reserve(selection.bytes()*5)?;
            path::set_mask(d,id,None,w)?;
            let row=d.layer_mut(id).ok_or("原图层已删除")?;
            selection.install_mask(row);
            row.mask_enabled=m.enabled;row.mask_linked=m.linked;
            Ok(Some(Target::Work))
        });
    }
    pub(super) fn merge_shapes(&mut self,op:Op,tol:f64,hide:bool){
        let layers=self.selected_layers();
        let target=self.paths.current.clone();
        self.path_job("合并形状",move|d,w|{
            let mut parts=Vec::new();
            let mut ids=Vec::new();
            if layers.len()>1{
                for l in d.layers.iter().filter(|l|layers.contains(&l.id)){
                    if hide{editable(d,l.id)?;}
                    let p=path::layer_vector(l)?.ok_or("多层合并只接受形状图层")?;
                    parts.push(p);ids.push(l.id);
                }
            }else{
                let vector=source(d,&target)?;
                for c in vector.items{parts.push(Vector::single(c));}
            }
            if parts.len()<2{return Err("请选择至少两个形状".into());}
            let merged=path::merge(&parts,op,tol,w)?;
            let result=if ids.is_empty(){install(d,target,merged,w)?}
            else{
                let result=install(d,Target::New(false),merged,w)?;
                if hide{for id in ids{if let Some(l)=d.layer_mut(id){l.visible=false;}}}
                result
            };
            Ok(result)
        });
    }
    pub(super) fn store_named(&mut self,src:Target,name:String){
        self.path_job("存储路径",move|d,_|{
            let v=source(d,&src)?;let mut book=path::book(d)?;
            let id=book.add(&name,v)?;
            path::set_book(d,&book)?;Ok(Some(Target::Named(id)))
        });
    }
    pub(super) fn replace_book(&mut self,book:Book,target:Target){
        self.path_job("整理路径",move|d,_|{
            path::set_book(d,&book)?;Ok(Some(target))
        });
    }
    pub(super) fn duplicate_path_to(&mut self,source_target:Target,target:Target){
        let prefs=self.paths.prefs.clone();let fg=self.path_rgb();
        self.path_job("复制路径",move|d,w|{
            let mut v=source(d,&source_target)?;
            if matches!(target,Target::New(false)){
                v.ink=false;v.rest.clear();
                for c in &mut v.items{
                    c.rest.clear();
                    prefs.color_curve(c,fg,!c.closed);
                }
            }
            install(d,target,v,w)
        });
    }
}
