use super::*;

const TOOLS:[(Option<Tool>,Icon,&str);7]=[
    (Some(Tool::Warp),Icon::Move,"移动"),
    (Some(Tool::Pucker),Icon::Minimize2,"收缩"),
    (Some(Tool::Bloat),Icon::Maximize2,"膨胀"),
    (Some(Tool::Cw),Icon::RotateCw,"顺时针"),
    (Some(Tool::Ccw),Icon::RotateCcw,"逆时针"),
    (Some(Tool::Rebuild),Icon::Eraser,"局部恢复"),
    (None,Icon::History,"倒带"),
];
fn hit(ui:&Ui,r:Rect,id:&str)->Response{
    ui.interact(r,ui.id().with(id),Sense::click())
}
fn tint(ui:&Ui,r:Rect,selected:bool,hover:bool,enabled:bool)->C{
    if !enabled{return C::from_gray(118)}
    if selected||hover{
        let c=if selected{C::from_rgb(49,75,99)}else{C::from_white_alpha(16)};
        ui.painter().rect_filled(r.shrink(2.),7.,c);
    }
    if selected{ACTIVE}else{TEXT}
}
fn gradient_size(radius:f32,limit:f32)->f32{
    ((radius.clamp(1.,limit).sqrt()-1.)/(limit.sqrt()-1.)).clamp(0.,1.)
}
pub(super) fn from_fraction(v:f32,limit:f32)->f32{
    (1.+v.clamp(0.,1.)*(limit.sqrt()-1.)).powi(2).round().clamp(1.,limit)
}
impl Panel{
    pub(super) fn compare(&self,ui:&Ui,l:&Layout)->bool{
        let h=hit(ui,l.top(3),"compare-liquid").on_hover_text("按住查看原图");
        self.capture.is_none()&&h.is_pointer_button_down_on()
    }
    fn diameter(&mut self,ui:&Ui,l:&Layout,limit:f32){
        let r=l.top(2);
        let p=ui.painter();
        let h=ui.interact(r,ui.id().with("liquify-size"),Sense::click_and_drag());
        self.strip.sizing=h.is_pointer_button_down_on()||h.dragged();
        let track=r.shrink2(vec2(5.*l.scale,0.));
        if (self.strip.sizing||h.clicked())&&let Some(at)=h.interact_pointer_pos(){
            self.brush.size=from_fraction((at.x-track.left())/track.width(),limit);
        }
        let t=gradient_size(self.brush.size,limit);
        let a=track.left_center();let b=track.right_center();let c=a.lerp(b,t);
        p.line_segment([a,b],Stroke::new(2.*l.scale,C::from_gray(102)));
        p.line_segment([a,c],Stroke::new(2.*l.scale,TEXT));
        p.circle_filled(c,l.scale*5.,TEXT);
        if self.strip.sizing{
            let r=Rect::from_center_size(pos2(c.x,l.dock.top()-22.*l.scale),vec2(84.,28.)*l.scale);
            p.rect_filled(r,7.,C::from_black_alpha(175));
            p.text(r.center(),Align2::CENTER_CENTER,format!("尺寸 {:.0}",self.brush.size),FontId::proportional(12.*l.scale),TEXT);
        }
        h.on_hover_text("液化笔径");
    }
    fn rewind(&mut self,d:&Desk,h:&Response,model:&mut Liquify){
        let redo=h.secondary_clicked()||h.ctx.input(|i|i.modifiers.shift);
        let mut advance=false;
        if h.is_pointer_button_down_on()&&!redo{
            let idle=!self.busy();
            let (next,started)=self.strip.hold.get_or_insert((d.now+0.39,false));
            if d.now>=*next&&idle{
                advance=true;
                *started=true;
                *next=d.now+0.135;
            }
            h.ctx.request_repaint_after(Duration::from_secs_f64((*next-d.now).clamp(0.016,0.4)));
        }else{
            let repeat=self.strip.hold.take().is_some_and(|(_,f)|f);
            advance=h.secondary_clicked()||h.clicked()&&!repeat;
        }
        if advance{self.undo(model,redo);}
    }
    pub(super) fn toolbar(&mut self,d:&Desk,ui:&Ui,l:&Layout,model:&mut Liquify,before:bool,available:bool)->bool{
        let k=l.scale;
        let p=ui.painter();
        let enabled=!self.strip.confirm&&self.capture.is_none();
        for i in [2.,4.,6.]{
            p.rect_filled(l.dock.expand(i).translate(vec2(0.,2.)),8.*k+i,C::from_black_alpha(17));
        }
        p.rect_filled(l.dock,7.*k,BASE);
        let h=hit(ui,l.settings,"liquid-advanced").on_hover_text("打开完整液化设置");
        p.circle_filled(l.settings.center(),l.settings.width()*0.5,C::from_black_alpha(80));
        glyph(ui,l.settings,Icon::Settings,17.*k,if enabled{TEXT}else{C::from_gray(128)});
        if enabled&&h.clicked(){self.strip.advanced=true;}
        let mut close=false;
        for (i,symbol,label,on,valid)in [
            (0,Icon::X,"取消液化",false,true),
            (1,Icon::Grid2X2,"变形网格",self.guide.grid,enabled),
            (4,Icon::Check,"应用液化",false,enabled&&available)
        ]{
            let r=l.top(i);
            let h=hit(ui,r,label);
            let color=tint(ui,r,on,h.hovered(),valid);
            glyph(ui,r,symbol,16.*k,color);
            if valid&&h.clicked(){
                match i{
                    0=>close=true,
                    1=>{self.guide.grid=!self.guide.grid;self.dirty=true;}
                    _=>self.strip.confirm=true,
                }
            }
            h.on_hover_text(label);
        }
        let eye=tint(ui,l.top(3),before,false,true);
        glyph(ui,l.top(3),Icon::Eye,16.*k,eye);
        self.diameter(ui,l,Self::maximum(d));
        for (i,(tool,symbol,label))in TOOLS.into_iter().enumerate(){
            let r=l.tool(i);
            let h=hit(ui,r,label);
            let rewind=tool.is_none();
            let valid=enabled&&(!rewind||self.history.can(false)||self.history.can(true));
            let color=tint(ui,r,tool==Some(self.tool),h.hovered(),valid);
            glyph(ui,Rect::from_center_size(r.center_top()+vec2(0.,16.*k),Vec2::splat(25.*k)),symbol,17.*k,color);
            p.text(r.center_bottom()-vec2(0.,10.*k),Align2::CENTER_CENTER,label,FontId::proportional(10.*k),color);
            if let Some(tool)=tool{
                if valid&&h.clicked(){self.select(tool);}
            }else if valid{
                self.rewind(d,&h,model);
                h.on_hover_text("点按撤销，长按连续撤销，右键或 Shift 点按重做");
            }
        }
        close
    }
}
