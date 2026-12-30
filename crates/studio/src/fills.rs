//! A material's full precision image is decoded on the shared worker pool.
//! Pattern stamps and fills share the same immutable, sparse surface.
use crate::desk::Desk;
use mousedraw_canvas::{EDGE,PIXELS,SIDE,Tile,Tiles,CLEAR};
use mousedraw_materials::{Material,Context};
#[derive(Clone)]
pub(crate) struct Pattern{
    pub width:u32,pub height:u32,pub pixels:Tiles,pub name:String,
}
#[derive(Default)]
pub(crate) struct Fills{
    pattern:Option<Pattern>,
    serial:u64,
}
impl Fills{
    pub fn set_pattern(&mut self,pattern:Pattern){self.pattern=Some(pattern);self.serial=self.serial.wrapping_add(1);}
}
pub(crate) fn decode(mat:&Material,name:String,budget:usize,ctx:&Context)->Result<Pattern,String>{
    let image=mat.image(budget/2)?;
    let (width,height)=(image.width(),image.height());
    let area=(width as usize).saturating_mul(height as usize);
    let squared_tiles=(width.div_ceil(EDGE) as usize).saturating_mul(height.div_ceil(EDGE) as usize);
    if width==0||height==0||area.saturating_mul(16).saturating_add(squared_tiles.saturating_mul(PIXELS*8+96))>budget{
        return Err("图案解码超出内存预算，请选择较小的素材".into());
    }
    ctx.checkpoint()?;
    let pix=image.into_rgba16();
    let mut pixels=Tiles::default();
    for ty in 0..height.div_ceil(EDGE){
        for tx in 0..width.div_ceil(EDGE){
            ctx.checkpoint()?;
            let mut values=vec![CLEAR;PIXELS];let mut visible=false;
            for y in 0..EDGE.min(height-ty*EDGE){
                for x in 0..EDGE.min(width-tx*EDGE){
                    let color=pix.get_pixel(tx*EDGE+x,ty*EDGE+y).0;
                    values[y as usize*SIDE+x as usize]=color;visible|=color[3]>0;
                }
            }
            if visible{pixels.set([tx,ty],Tile::from_pixels(values).map(std::sync::Arc::new));}
        }
    }
    if pixels.is_empty(){return Err("图案内容完全透明".into());}
    Ok(Pattern{width,height,pixels,name})
}
impl Desk{
    pub fn pattern_serial(&self)->u64{self.fills.serial}
    pub fn current_pattern(&self)->Option<Pattern>{self.fills.pattern.clone()}
    pub fn pick_pattern(&mut self){self.open_pattern_shelf(false);}
    pub fn fill_supports(code:u16)->bool{matches!(code,100..=105|269|270)}
    pub fn fill_command(&mut self,code:u16)->bool{
        if !Self::fill_supports(code){return false;}
        if code==269{return self.bucket_command();}
        if matches!(code,100|101|104|105|270){return self.gradient_command(code);}
        self.pattern_command(code)
    }
    pub(crate) fn can_leave_fill(&mut self)->bool{
        if self.creative_fill_dirty(){
            self.message="请先确认或取消当前填充".into();
            self.context.request_repaint();return false;
        }
        if self.creative_filling(){return self.creative_fill_close(false);}
        true
    }
    pub fn fill_windows(&mut self,ctx:&egui::Context){
        if self.creative_filling(){return;}
        if self.focus||self.gallery.open||self.shell.active_layout==crate::shell::Mode::Desktop||self.retouch.modal()
            ||self.bucket.modal()||self.gradient.modal()||!self.input.extra.is_some_and(|k|Self::retouch_tool(k)||matches!(k,269|270)){return;}
        let r=self.view.rect;
        if r.width()<196.||!r.is_positive(){return;}
        let offset=if matches!(self.shell.active_layout,crate::shell::Mode::Sketch|crate::shell::Mode::Float){
            if self.projects.tabs.is_empty(){59.}else{104.}
        }else{7.};
        let full=match self.input.extra{
            Some(275|346|279|280|281)=>1010.,
            Some(269)=>1090.,
            Some(270)=>1128.,
            Some(277|278)=>770.,
            _=>690.,
        };
        let width=(r.width()-32.).min(full);
        egui::Area::new("retouch-options".into()).movable(false).order(egui::Order::Middle)
            .fixed_pos(egui::pos2(r.center().x-width*0.5-6.,r.top()+offset)).show(ctx,|ui|{
                egui::Frame::popup(ui.style()).inner_margin(5).corner_radius(8.).show(ui,|ui|{
                    ui.set_width(width);
                    egui::ScrollArea::horizontal().max_width(width).show(ui,|ui|ui.horizontal(|ui|{
                        if self.input.extra==Some(269){self.bucket_options(ui);return;}
                        if self.input.extra==Some(270){self.gradient_options(ui);return;}
                        self.retouch_options(ui);
                    }));
                });
            });
    }
}
