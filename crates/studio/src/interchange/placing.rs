use super::*;
use mousedraw_interchange as io;

pub(super) struct Place{
    owner:Owner,
    layer:u64,
    path:PathBuf,
    fit:u8,
    merged:bool,
}
impl Place{
    pub fn new(owner:Owner,layer:u64,path:PathBuf)->Self{Self{owner,layer,path,fit:0,merged:false}}
    pub fn show(&mut self,ctx:&Context)->panel::Decision{
        let mut out=panel::Decision::Stay;
        let result=egui::Modal::new("image-placing".into()).show(ctx,|ui|{
            ui.set_width((ctx.screen_rect().width()-48.).clamp(180.,390.));
            panel::heading(ui,"置入图片为图层");
            ui.label(RichText::new(self.path.file_name().unwrap_or_default().to_string_lossy()).strong());
            ui.separator();
            for (i,title) in ["适应画布 · 小图保持原尺寸","实际像素 · 居中","适应画布 · 允许放大","填满画布","拉伸到画布"].into_iter().enumerate(){
                ui.radio_value(&mut self.fit,i as u8,title);
            }
            ui.checkbox(&mut self.merged,"PSD / PSB 使用文件自带的合成图");
            ui.small("置入生成独立像素层。原始文件不会被修改。");
            ui.separator();
            ui.horizontal(|ui|{
                if ui.button("取消").clicked(){out=panel::Decision::Close;}
                if panel::primary(ui,"置入",true){out=panel::Decision::Accept;}
            });
        });
        if result.should_close(){panel::Decision::Close}else{out}
    }
    pub fn begin(self,d:&mut Desk){
        if !self.owner.matches(d)||self.layer!=d.editor.doc().active{d.message=CHANGED.into();return;}
        d.submit_edit("置入图片为图层",move|mut doc,budget,ctx|{
            let name=self.path.file_stem().and_then(|s|s.to_str()).unwrap_or("图片").to_owned();
            let read=if self.merged{io::open_merged}else{io::open};
            let loaded=read(&self.path,budget.saturating_mul(2)/3,ctx)?;
            let target=doc.dimensions();
            let image=placement(loaded.doc.dimensions(),target,self.fit);
            let reserve=loaded.doc.stored_tiles().saturating_mul(mousedraw_canvas::tiles::BYTES+512)
                .saturating_add(loaded.doc.assets.values().map(|v|v.len()).sum::<usize>());
            let pixels=if image==target&&target==loaded.doc.dimensions()&&loaded.doc.depth==doc.depth{
                io::flatten(&loaded.doc,true,budget.saturating_sub(reserve),ctx)?
            }else{
                output::place(&loaded.doc,image,target,doc.depth,budget.saturating_sub(reserve),ctx)?
            };
            let id=doc.next_id();
            let mut layer=Layer::empty(id,name);
            layer.pixels=pixels;
            let row=doc.active_layer();
            layer.parent=if row.group{Some(row.id)}else{row.parent};
            if layer.parent.is_some_and(|p|!doc.editable(p)){return Err("目标图层组已锁定或隐藏".into());}
            let index=doc.active_index().ok_or(CHANGED)?+usize::from(!row.group);
            doc.layers.insert(index,layer);doc.active=id;doc.edit_mask=false;
            doc.canonicalize()?;
            let mut result=crate::edits::Outcome::update(doc);
            result.message=if loaded.warnings.is_empty(){format!("已置入 {} × {} 像素",image[0],image[1])}
                else{loaded.warnings.join(" · ")};
            Ok(result)
        });
    }
}
pub(super) fn placement(source:[u32;2],target:[u32;2],fit:u8)->[u32;2]{
    if fit==1{return source;}
    if fit==4{return target;}
    let x=f64::from(target[0])/f64::from(source[0]);
    let y=f64::from(target[1])/f64::from(source[1]);
    let scale=match fit{2=>x.min(y),3=>x.max(y),_=>x.min(y).min(1.)};
    source.map(|n|((n as f64*scale).round() as u32).max(1))
}
#[cfg(test)]
mod tests{
    use super::*;
    #[test]
    fn actual_contain_cover_and_stretch_have_distinct_extents(){
        let options=[0,1,2,3,4].map(|fit|placement([100,50],[300,400],fit));
        assert_eq!(options,[[100,50],[100,50],[300,150],[800,400],[300,400]]);
        assert_eq!(placement([2048,4096],[100,25],0),[13,25]);
    }
}
