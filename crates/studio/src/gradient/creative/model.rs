//! Store the two endpoints once. Neither material switching nor mirrored
//! sampling edits the original stops or rounds the geometry.
use super::*;

#[derive(Clone,Copy,Debug,PartialEq,Eq)]
pub(super) enum Style{Solid,Linear,Radial,Angle,Pattern}
impl Style{
    pub const ALL:[Self;5]=[Self::Solid,Self::Linear,Self::Radial,Self::Angle,Self::Pattern];
    pub fn label(self)->&'static str{
        match self{Self::Solid=>"纯色",Self::Linear=>"线性",Self::Radial=>"径向",Self::Angle=>"扫描",Self::Pattern=>"图案"}
    }
    pub fn gradient(self)->bool{matches!(self,Self::Linear|Self::Radial|Self::Angle)}
}

#[derive(Clone)]
pub(super) struct Model{
    pub style:Style,
    pub a:Point,
    pub b:Point,
    pub placed:bool,
    pub mirror:bool,
    pub reverse:bool,
    pub layer:bool,
    pub opacity:u16,
    pub ramp:Arc<Ramp>,
    pub solid:[u16;3],
    pub pattern:Option<Arc<Pattern>>,
    pub shifted:Vec2,
    pub flip:bool,
    pub dither:bool,
    pub blend:Blend,
}
impl PartialEq for Model{
    fn eq(&self,b:&Self)->bool{
        self.style==b.style&&self.a==b.a&&self.b==b.b&&self.placed==b.placed&&self.mirror==b.mirror&&
            self.reverse==b.reverse&&self.layer==b.layer&&self.opacity==b.opacity&&self.ramp==b.ramp&&
            self.solid==b.solid&&self.shifted==b.shifted&&self.flip==b.flip&&self.dither==b.dither&&
            self.blend==b.blend&&match (&self.pattern,&b.pattern){
                (None,None)=>true,(Some(p),Some(q))=>Arc::ptr_eq(p,q),_=>false,
            }
    }
}
impl Model{
    pub fn new(d:&Desk,style:Style)->Self{
        let s=&d.gradient.settings;
        let [w,h]=d.editor.doc().dimensions().map(f64::from);
        let a=Point{x:w*0.25,y:h*0.5};
        let b=Point{x:w*0.75,y:h*0.5};
        let ramp=if s.ramp.style==Type::Solid{resolve(d,(*s.ramp).clone())}
            else{Ramp::pair(wide(d.color),wide(d.background))};
        let mut model=Self{
            style,a,b,placed:false,mirror:false,reverse:false,layer:s.layer,opacity:s.opacity.max(1),
            ramp:Arc::new(ramp),solid:wide(d.color),pattern:None,shifted:Vec2::ZERO,
            flip:false,dither:s.dither,blend:s.blend,
        };
        model.select(style);
        model
    }
    pub fn select(&mut self,style:Style){
        self.style=style;
        if style==Style::Pattern&&self.pattern.is_none(){self.pattern=Some(super::cloud::cloud());}
        if !style.gradient(){self.placed=true;}
    }
    pub fn center(&self)->Pos2{
        display(self.a).lerp(display(self.b),0.5)+self.shifted
    }
    pub fn stops(&mut self)->&mut Ramp{Arc::make_mut(&mut self.ramp)}
    pub fn recipe(&self)->Result<(Recipe,Option<Pattern>)>{
        if !self.placed||self.a.distance(self.b)<1e-6{return Err("请先拖出填充方向".into());}
        let mut source=None;
        let spec=match self.style{
            Style::Solid=>Spec::solid(self.solid),
            Style::Pattern=>{
                let image=self.pattern.as_deref().ok_or("请选择图案")?;
                if image.width==0||image.height==0{return Err("无效的图案尺寸".into());}
                let mut q=Spec::swatch(Swatch::new(image.name.clone(),[image.width,image.height]));
                let ratio=image.height as f64/image.width as f64*if self.flip{-1.}else{1.};
                let x=self.b.x-self.a.x;
                let y=self.b.y-self.a.y;
                // The additional handle marks the centre of a full tile.
                let corner=self.a.translated(f64::from(self.shifted.x)+y*ratio*0.5,
                    f64::from(self.shifted.y)-x*ratio*0.5);
                q.set_line(corner,corner.translated(x,y),Some(ratio));
                source=Some(image.clone());
                q
            }
            _=>{
                let mut q=Spec::new([1,1],(*self.ramp).clone());
                q.kind=match self.style{
                    Style::Radial=>Kind::Radial,Style::Angle=>Kind::Angle,
                    _ if self.mirror=>Kind::Reflected,_=>Kind::Linear,
                };
                q.set_line(self.a,self.b,Some(1.));
                q.dither=self.dither;
                q.reverse=self.reverse;
                if self.mirror&&self.style==Style::Radial{q.spread=Spread::Reflect;}
                if self.mirror&&self.style==Style::Angle{
                    // Angular sampling wraps once. Fold the ramp explicitly
                    // so both half turns have matching end stops.
                    if self.reverse{stops::invert(&mut q.ramp);}
                    q.ramp=fold(&q.ramp)?;
                    q.reverse=false;
                }
                q
            }
        };
        let mut q=Recipe::new(spec);
        if !self.layer{q.destination=Destination::Pixels;}
        q.opacity=self.opacity;
        q.blend=self.blend;
        q.spec.validate()?;
        Ok((q,source))
    }
}

fn fold(r:&Ramp)->Result<Ramp>{
    if r.colors.len()>128||r.opacity.len()>128{return Err("镜像扫描每条色带最多支持 128 个色标".into());}
    let mut front=r.clone();
    let mut back=r.clone();
    stops::invert(&mut back);
    for c in &mut front.colors{c.stop.at*=0.5;}
    for c in &mut front.opacity{c.stop.at*=0.5;}
    for c in &mut back.colors{c.stop.at=0.5+c.stop.at*0.5;}
    for c in &mut back.opacity{c.stop.at=0.5+c.stop.at*0.5;}
    front.colors.extend(back.colors);
    front.opacity.extend(back.opacity);
    front.validate()?;
    Ok(front)
}
