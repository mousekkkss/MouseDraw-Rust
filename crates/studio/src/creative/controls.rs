use super::*;
use egui::{Button,RichText,Slider};
use mousedraw_rulers::Guide;

fn pair(ui:&mut Ui,a:&str,b:&str)->(bool,bool){
    let width=(ui.available_width()-ui.spacing().item_spacing.x)*0.5;
    ui.horizontal(|row|{
        let left=row.add_sized([width,36.],Button::new(a)).clicked();
        let right=row.add_sized([width,36.],Button::new(b)).clicked();
        (left,right)
    }).inner
}
fn dial(ui:&mut Ui,label:&str,n:&mut f32,range:std::ops::RangeInclusive<f32>,suffix:&str)->bool{
    ui.label(label);
    ui.add(Slider::new(n,range).suffix(suffix).max_decimals(1)).changed()
}
fn axis_controls(ui:&mut Ui,d:&mut Desk,kind:Aux){
    let st=d.tracing.settings();
    match kind{
        Aux::Line|Aux::Ellipse=>{
            let mut snap=st.snap;
            if ui.checkbox(&mut snap,"每 45° 吸附").changed(){d.tracing.set_snap(snap);}
            if let Some(g)=st.guide(){
                let mut deg=g.angle().to_degrees().rem_euclid(360.);
                if dial(ui,"方向",&mut deg,0.0..=360.,"°"){d.tracing.set_angle(deg.to_radians());}
                if let Guide::Ellipse(mut e)=g{
                    let mut percent=e.minor/e.major*100.;
                    if dial(ui,"短轴比例",&mut percent,2.0..=100.,"%"){
                        e.minor=(e.major*percent/100.).clamp(e.major*0.02,e.major);
                        d.tracing.set_guide(Guide::Ellipse(e));
                    }
                }
                if ui.button("重新定轴").clicked(){d.tracing.reset();}
            }else{
                ui.label("在画布上拖动，第一笔设定方向。");
            }
        }
        Aux::Hatch=>{
            let mut value=st.hatching;
            ui.label("排线间距");
            ui.add(Slider::new(&mut value.spacing,0.0..=2048.).logarithmic(true).suffix(" px").max_decimals(2));
            if value.spacing==0.{ui.label("间距为零时保留自然间距。");}
            if st.tool==Axis::Off&&d.creative.space.is_none(){
                let mut fixed=value.angle.is_some();
                ui.checkbox(&mut fixed,"锁定方向");
                if fixed{
                    let mut deg=value.angle.unwrap_or(0.).to_degrees().rem_euclid(360.);
                    if dial(ui,"排线角度",&mut deg,0.0..=360.,"°")||value.angle.is_none(){
                        value.angle=Some(deg.to_radians());
                    }
                }else{value.angle=None;}
            }else{ui.label("排线跟随当前尺规方向。");}
            if value!=st.hatching{d.tracing.set_hatching(value);}
        }
        Aux::Lazy=>{
            let mut lazy=st.lazy;
            ui.label("跟随半径");
            ui.add(Slider::new(&mut lazy.radius,1.0..=2048.).logarithmic(true).suffix(" px").max_decimals(1));
            ui.checkbox(&mut lazy.rubber_band,"橡皮筋跟随");
            if ui.button("恢复默认半径").clicked(){lazy.radius=50.;}
            if lazy!=st.lazy{d.tracing.set_lazy(lazy);}
        }
        _=>return,
    }
    ui.separator();
    let mut paused=d.tracing.suspended();
    if ui.checkbox(&mut paused,"暂时解除尺规和跟随").changed(){d.tracing.suspend(paused);}
    ui.horizontal(|row|{
        if row.add_enabled(d.tracing.can_undo(),Button::new("上一步")).clicked(){d.tracing.undo();}
        if row.add_enabled(d.tracing.can_redo(),Button::new("下一步")).clicked(){d.tracing.redo();}
    });
    if d.tracing.settings().tool!=Axis::Off{d.dismiss_space();}
}
fn symmetry_controls(ui:&mut Ui,d:&mut Desk){
    let mut prefs=d.aids.preferences().clone();
    let sym=d.shell.options.symmetry;
    let (mut count,span,mirror,mut clip)=sym.detail();
    let mut percent=span*100.;
    ui.horizontal_wrapped(|u|{
        u.checkbox(&mut d.creative.axis_lock,"锁定");
        u.checkbox(&mut prefs.symmetry_axis,"预览轴");
        u.checkbox(&mut clip,"裁切");
    });
    let radial=matches!(sym.base(),Symmetry::Radial(_));
    ui.add_enabled_ui(!d.creative.axis_lock,|u|{
        dial(u,"轴角度",&mut prefs.angle,0.0..=360.,"°");
        if radial{
            u.label(if mirror{"镜像扇区数量"}else{"径向数量"});
            u.add(Slider::new(&mut count,2..=if mirror{12}else{24}));
            dial(u,"扇形比例",&mut percent,1.0..=100.,"%");
        }
    });
    let (center,reset)=pair(ui,"轴心居中","复位");
    if center||reset{prefs.symmetry_origin=None;}
    if reset{
        prefs.angle=0.;
        prefs.symmetry_axis=true;
        d.creative.axis_lock=false;
        clip=false;
        count=6;
        percent=100.;
    }
    d.shell.options.symmetry=if radial{Symmetry::fan(count,percent*0.01,mirror,clip)}else{sym.clipped(clip)};
    if &prefs!=d.aids.preferences(){d.aids.restore_preferences(prefs);}
}
fn optics(ui:&mut Ui,space:&mut Space,size:[u32;2]){
    let kind=space.kind();
    if !kind.perspective()&&kind!=Kind::Fisheye{return}
    let mut camera=space.rule().camera.clone().unwrap_or_else(||guides::Camera{fov:72.,..Default::default()});
    ui.collapsing("相机参数",|ui|{
        let mut changed=false;
        if kind!=Kind::Perspective1{
            ui.label("水平视角");
            changed|=ui.add(Slider::new(&mut camera.fov,8.0..=if kind==Kind::Fisheye{312.}else{170.}).suffix("°")).changed();
            ui.label("偏航");
            changed|=ui.add(Slider::new(&mut camera.yaw,-89.0..=89.).suffix("°")).changed();
        }
        if matches!(kind,Kind::Perspective3|Kind::Fisheye){
            ui.label("俯仰");
            changed|=ui.add(Slider::new(&mut camera.pitch,-89.0..=89.).suffix("°")).changed();
        }
        ui.label("倾斜");
        changed|=ui.add(Slider::new(&mut camera.roll,-180.0..=180.).suffix("°")).changed();
        ui.label("垂直偏移");
        changed|=ui.add(Slider::new(&mut camera.shift_y,-100.0..=100.).suffix("%")).changed();
        if kind==Kind::Fisheye{
            ui.horizontal_wrapped(|u|{
                for (style,label) in [(guides::Projection::Equidistant,"等距"),(guides::Projection::Equisolid,"等立体角"),(guides::Projection::Stereo,"立体")]{
                    changed|=u.selectable_value(&mut camera.projection,style,label).clicked();
                }
            });
        }
        if changed&&let Err(message)=space.camera(camera,size){ui.colored_label(RED,message);}
    });
}
fn grid_controls(ui:&mut Ui,d:&mut Desk){
    let size=d.editor.doc().dimensions();
    let Some(space)=&mut d.creative.space else{return};
    let kind=space.kind();
    ui.label(RichText::new(kind.title()).color(FOCUS));
    let mut lock=space.rule().locked;
    ui.horizontal_wrapped(|row|{
        if row.checkbox(&mut lock,"锁定").changed(){space.rule_mut().locked=lock;}
        row.checkbox(&mut space.rules.snap,"吸附");
        row.checkbox(&mut space.grid,"网格");
    });
    let mut dense=space.dense;
    if ui.checkbox(&mut dense,"稠密区淡出").changed(){space.dense=dense;space.release();}
    ui.add_enabled_ui(!lock,|u|{
        u.horizontal_wrapped(|row|{
            let mut align=space.align;
            if row.checkbox(&mut align,"对齐").changed(){space.set_align(align);}
            row.checkbox(&mut space.fine,"放大定位");
        });
        u.label("间距");
        let mut pitch=space.rule().spacing;
        let mut changed=u.add(Slider::new(&mut pitch,1.0..=8192.).logarithmic(true).max_decimals(2).suffix(" px")).changed();
        let (down,up)=pair(u,"− 0.5 px","+ 0.5 px");
        if down{pitch-=0.5;changed=true}
        if up{pitch+=0.5;changed=true}
        if changed{space.set_spacing(pitch);}
        optics(u,space,size);
    });
    let restore=space.restore.is_some();
    let (locate,reset)=ui.horizontal(|row|{
        let w=(row.available_width()-row.spacing().item_spacing.x)*0.5;
        let label=if restore{"恢复视野"}else if d.view.locked{"相机已锁定"}else{"查看控制点"};
        let locate=row.add_enabled(restore||!d.view.locked,Button::new(label).min_size(vec2(w,36.))).clicked();
        let reset=row.add_sized([w,36.],Button::new("复位")).clicked();
        (locate,reset)
    }).inner;
    if locate{space.locate(&mut d.view);}
    if reset{
        space.restore_camera(&mut d.view);
        *space=Space::new(kind,size);
    }
}
impl Desk{
    pub(super) fn creative_controls(&mut self,ui:&mut Ui){
        let Some(mut kind)=self.current_aux()else{self.creative.pane=None;return};
        ui.horizontal_wrapped(|row|{
            for k in Aux::ALL{
                if self.creative_enabled(k)&&row.selectable_label(kind==k,k.title()).clicked(){
                    self.creative.active=Some(k);
                    kind=k;
                }
            }
        });
        ui.separator();
        match kind{
            Aux::Symmetry=>symmetry_controls(ui,self),
            Aux::Space=>grid_controls(ui,self),
            Aux::Clone=>{if self.clone_parameters(ui){self.creative.pane=None;return}}
            _=>axis_controls(ui,self,kind),
        }
        ui.separator();
        if ui.button(format!("关闭{}",kind.title())).clicked(){self.close_aux(kind);}
    }
}
