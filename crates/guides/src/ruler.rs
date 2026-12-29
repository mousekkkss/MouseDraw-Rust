use super::*;
mod camera;
mod track;
mod drawing;
pub use camera::{Camera,Projection};
pub use track::{Constraint,Track};
pub use drawing::Drawing;

#[derive(Clone,Copy,Debug,Default,PartialEq,Eq,Serialize,Deserialize)]
#[serde(rename_all="camelCase")]
pub enum Kind{
    #[default] Line,Ellipse,Curve,ProjectedEllipse,Parallel,Isometric,Radial,Concentric,ParallelCurve,RadialCurve,
    Grid,Perspective1,Perspective2,Perspective3,Fisheye,
}
#[derive(Clone,Copy,Debug,PartialEq,Eq)]
pub enum Class{Ordinary,Special,Grid}
impl Kind{
    pub const ALL:[Kind;15]=[Self::Perspective1,Self::Perspective2,Self::Perspective3,Self::Fisheye,Self::ProjectedEllipse,
        Self::Parallel,Self::Isometric,Self::Radial,Self::Concentric,Self::ParallelCurve,Self::RadialCurve,
        Self::Line,Self::Ellipse,Self::Curve,Self::Grid];
    pub fn title(self)->&'static str{
        match self{
            Self::Line=>"直尺",Self::Ellipse=>"椭圆尺",Self::Curve=>"曲线尺",Self::ProjectedEllipse=>"透视椭圆",
            Self::Parallel=>"平行线",Self::Isometric=>"等距绘图尺",Self::Radial=>"放射线",Self::Concentric=>"同心椭圆",
            Self::ParallelCurve=>"平行曲线",Self::RadialCurve=>"放射曲线",Self::Grid=>"辅助网格",
            Self::Perspective1=>"一点透视",Self::Perspective2=>"两点透视",Self::Perspective3=>"三点透视",Self::Fisheye=>"鱼眼透视",
        }
    }
    pub fn class(self)->Class{
        match self{Self::Line|Self::Curve|Self::Ellipse|Self::ProjectedEllipse=>Class::Ordinary,Self::Grid=>Class::Grid,_=>Class::Special}
    }
    pub fn perspective(self)->bool{matches!(self,Self::Perspective1|Self::Perspective2|Self::Perspective3)}
    pub fn labels(self)->&'static [&'static str]{
        match self{
            Self::Line=>&["起点","终点"],Self::Parallel=>&["原点","方向"],Self::Grid=>&["网格原点","网格方向"],
            Self::Radial=>&["放射中心","方向"],
            Self::Ellipse|Self::Concentric=>&["圆心","横轴","纵轴"],
            Self::Curve|Self::ParallelCurve=>&["起点","第一控制点","第二控制点","终点"],
            Self::RadialCurve=>&["放射中心","第一控制点","第二控制点","终点"],
            Self::ProjectedEllipse=>&["左上","右上","右下","左下"],
            Self::Perspective1=>&["消失点","视平线方向","网格原点"],
            Self::Perspective2=>&["左消失点","右消失点","网格原点"],
            Self::Perspective3=>&["左消失点","右消失点","第三消失点","网格原点"],
            Self::Fisheye=>&["镜头中心","横轴","纵轴","网格原点"],
            Self::Isometric=>&["中心","斜轴 A","斜轴 B","竖轴","A 参考一","A 参考二","B 参考一","B 参考二","竖轴参考一","竖轴参考二","网格原点"],
        }
    }
}

#[derive(Clone,Debug,PartialEq,Serialize,Deserialize)]
#[serde(default,rename_all="camelCase")]
pub struct Ruler{
    pub id:String,pub name:String,pub kind:Kind,pub points:Vec<Point>,pub color:String,
    #[serde(skip_serializing_if="Option::is_none")]
    pub layer:Option<String>,
    pub visible:bool,pub snap:bool,pub locked:bool,pub fixed:Vec<usize>,pub extend:bool,
    pub axes:[bool;3],pub planes:[bool;3],pub spacing:f64,pub rays:usize,pub divisions:usize,
    pub horizon_lock:bool,pub grid_snap:bool,
    #[serde(skip_serializing_if="Option::is_none")]
    pub camera:Option<Camera>,
    #[serde(flatten)]
    pub extra:Extras,
}
impl Default for Ruler{
    fn default()->Self{
        Self{id:"ruler".into(),name:"直尺".into(),kind:Kind::Line,points:vec![],color:"#7950ac".into(),layer:None,
            visible:true,snap:true,locked:false,fixed:vec![],extend:true,axes:[true;3],planes:[false,false,true],
            spacing:48.,rays:12,divisions:1,horizon_lock:true,grid_snap:false,camera:None,extra:Extras::new()}
    }
}
impl Ruler{
    pub fn new(kind:Kind,size:[u32;2])->Self{
        let [w,h]=size.map(f64::from);
        let p=|x:f64,y:f64|Point::new(x*w,y*h);
        let c=p(0.5,0.5);let span=w.min(h).max(1.);
        let points=match kind{
            Kind::Line|Kind::Parallel=>vec![p(0.15,0.5),p(0.85,0.5)],
            Kind::Radial|Kind::Grid=>vec![c,p(0.87,0.5)],
            Kind::Ellipse|Kind::Concentric=>vec![c,p(0.84,0.5),p(0.5,0.78)],
            Kind::ProjectedEllipse=>vec![p(0.19,0.35),p(0.72,0.19),p(0.87,0.64),p(0.24,0.86)],
            Kind::Curve|Kind::ParallelCurve=>vec![p(0.1,0.78),p(0.28,0.07),p(0.67,0.92),p(0.9,0.25)],
            Kind::RadialCurve=>vec![c,p(0.61,0.21),p(0.84,0.71),p(1.09,0.17)],
            Kind::Perspective1=>vec![p(0.5,0.38),p(0.85,0.38),p(0.50,0.8)],
            Kind::Perspective2=>vec![p(-0.2,0.38),p(1.2,0.38),p(0.5,0.8)],
            Kind::Perspective3=>vec![p(-0.2,0.38),p(1.2,0.38),p(0.5,-1.04),p(0.5,0.8)],
            Kind::Fisheye=>{
                let r=w.hypot(h)*0.51;vec![c,c+Point::new(r,0.),c+Point::new(0.,r),p(0.5,0.76)]
            }
            Kind::Isometric=>{
                let directions=[Point::from_angle(PI/6.),Point::from_angle(5.*PI/6.),Point::new(0.,-1.)];
                let mut pts=vec![c];
                pts.extend(directions.map(|u|c+u*(span*0.38)));
                for u in directions{pts.extend([c+u.perp()*(span*0.2),c-u.perp()*(span*0.2)]);}
                pts.push(c);pts
            }
        };
        let perspective=kind.perspective()||kind==Kind::Fisheye;
        Self{kind,name:kind.title().into(),points,spacing:(span*if kind==Kind::Isometric{0.035}else{0.09}).clamp(1.,2048.),
            color:if perspective{"#6254be".into()}else if kind.class()==Class::Ordinary{"#397d9a".into()}else{"#7950ac".into()},
            camera:(kind==Kind::Fisheye).then(Camera::default),grid_snap:kind==Kind::Grid,
            rays:if perspective{5}else{12},..Default::default()}
    }
    pub fn valid(&self)->bool{
        self.points.len()==self.kind.labels().len()&&self.points.iter().all(|p|p.valid())&&
            self.fixed.len()<=self.points.len()&&self.fixed.iter().all(|&i|i<self.points.len())&&
            valid_id(&self.id)&&!self.name.trim().is_empty()&&self.name.chars().count()<=80&&!self.name.chars().any(char::is_control)
            &&rgb(&self.color).is_some()&&self.layer.as_ref().is_none_or(|s|valid_id(s))
            &&(1.0..=8192.).contains(&self.spacing)&&(2..=64).contains(&self.rays)&&(1..=10).contains(&self.divisions)
            &&self.camera.as_ref().is_none_or(Camera::valid)
    }
    pub fn grid_origin(&self)->Point{
        if self.kind==Kind::Grid{self.points[0]}else{self.points.last().copied().unwrap_or(Point::ZERO)}
    }
    pub fn belongs_to(&self,layer:&str)->bool{self.layer.as_ref().is_none_or(|name|name==layer)}
    pub fn change(&mut self,index:usize,mut target:Point,shift:bool)->Result<()>{
        if !self.valid()||!target.valid()||index>=self.points.len(){return Err(BAD.into());}
        if self.locked||self.fixed.contains(&index){return Err("该尺规或控制点已锁定".into());}
        let center=self.points[0];
        let diff=target-center;
        if shift&&index!=0{
            let step=PI/12.;
            target=center+Point::from_angle((diff.y.atan2(diff.x)/step).round()*step)*diff.norm();
        }
        let translate=matches!(self.kind,Kind::Radial|Kind::Grid|Kind::Concentric|Kind::Ellipse|Kind::Fisheye|Kind::Isometric);
        if translate&&index==0{
            for (i,p) in self.points.iter_mut().enumerate(){
                if !self.fixed.contains(&i){*p=*p+(target-center);}
            }
        }else{
            if self.kind.perspective()&&self.horizon_lock&&index<=1{
                let other=1-index;
                if self.fixed.contains(&other){target.y=self.points[other].y;}
                else{self.points[other].y=target.y;}
            }
            if matches!(self.kind,Kind::Ellipse|Kind::Concentric|Kind::Fisheye)&&matches!(index,1|2){
                let other=3-index;
                if !self.fixed.contains(&other){
                    let u=(target-center).perp().unit();
                    let d=self.points[other]-center;
                    let length=if shift{(target-center).norm()}else{d.norm()};
                    self.points[other]=center+u*length*if d.dot(u)<0.{-1.}else{1.};
                }
            }
            self.points[index]=target;
        }
        if self.valid(){Ok(())}else{Err(BAD.into())}
    }
}
#[derive(Clone,Debug,PartialEq,Serialize,Deserialize)]
#[serde(default,rename_all="camelCase")]
pub struct Rulers{
    pub items:Vec<Ruler>,pub active:String,pub visible:bool,pub snap:bool,pub ordinary:bool,pub special:bool,pub grid:bool,
    pub radius:f64,pub opacity:f64,pub reset_direction:bool,
    #[serde(flatten)]
    pub extra:Extras,
}
impl Default for Rulers{
    fn default()->Self{
        Self{items:vec![],active:String::new(),visible:true,snap:true,ordinary:true,special:true,grid:true,
            radius:12.,opacity:0.74,reset_direction:true,extra:Extras::new()}
    }
}
impl Rulers{
    pub fn validate(&self)->Result<()>{
        if self.items.len()>MAX_RULES{return Err(BIG.into());}
        let mut ids=BTreeSet::new();
        if self.items.iter().any(|r|!ids.insert(&r.id)||!r.valid())||
            !(0.04..=1.).contains(&self.opacity)||!(1.0..=80.).contains(&self.radius){return Err(BAD.into());}
        Ok(())
    }
    pub fn add(&mut self,mut ruler:Ruler)->Result<()>{
        if self.items.len()>=MAX_RULES{return Err("每个工程最多可以添加 48 个尺规".into());}
        ruler.id=named(self.items.iter().map(|r|r.id.as_str()),"ruler");
        if !ruler.valid(){return Err(BAD.into());}
        self.active.clone_from(&ruler.id);self.items.push(ruler);self.visible=true;Ok(())
    }
    pub fn current(&self)->Option<usize>{
        self.items.iter().position(|v|v.id==self.active).or(self.items.len().checked_sub(1))
    }
}
