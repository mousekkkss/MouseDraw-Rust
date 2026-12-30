use super::*;
use tx::{Quad,Bounds,Pt,add,sub,scale,center,rectangle};
use frame::{axis,len};
pub const MAX:f64=canvas::MAX_SIDE as f64;
pub const RATIOS:[&str;12]=["自由比例","原始比例","1 ∶ 1","3 ∶ 2","4 ∶ 3","4 ∶ 5","5 ∶ 7","16 ∶ 9","9 ∶ 16","2 ∶ 3","黄金比例","自定比例"];
pub const GRIDS:[&str;7]=["三分法","黄金比例","三角形","对角线","黄金螺旋","网格","无"];
pub const UNITS:[&str;5]=["像素","毫米","厘米","英寸","百分比"];
pub const FILLS:[&str;6]=["透明","白色","黑色","前景色","背景色","自定颜色"];
pub fn dimensions([x,y,r,b]:Bounds)->Pt{[r-x,b-y]}
pub fn from_center(o:Pt,n:Pt)->Bounds{
    let [l,t]=sub(o,scale(n,0.5));
    [l,t,l+n[0],t+n[1]]
}
#[derive(PartialEq,Clone,Copy,Debug,Eq)]
pub enum Kind{Resize,Canvas,Crop,Perspective,Level,Trim}
impl Kind{
    pub fn get(code:u16)->Self{
        match code{60=>Self::Resize,61=>Self::Canvas,63=>Self::Perspective,64=>Self::Level,65=>Self::Trim,_=>Self::Crop}
    }
    pub fn label(self)->&'static str{
        match self{Self::Resize=>"图像大小",Self::Canvas=>"画布大小",Self::Crop=>"裁剪",Self::Perspective=>"透视裁剪",Self::Level=>"拉直",Self::Trim=>"修边"}
    }
    pub fn frame(self)->bool{matches!(self,Self::Crop|Self::Level|Self::Perspective)}
}
#[derive(Clone,Copy,PartialEq,Debug)]
pub struct Model{
    pub kind:Kind,pub size:Pt,pub rect:Bounds,pub quad:Quad,pub angle:f64,
    pub flip:[bool;2],
    pub line:Option<[Pt;2]>,pub ratio:usize,pub aspect:Pt,pub dpi:f32,
    pub output:Option<Pt>,pub grid:usize,pub variant:u8,pub shade:f32,pub outside:bool,
    pub relative:bool,pub unit:usize,pub anchor:Option<Pt>,pub tint:usize,pub custom:[u8;3],
    pub remove:bool,pub kernel:Kernel,pub trim:crop::Trim,
}
impl Model{
    pub fn new(kind:Kind,d:&Document)->Self{
        let size=d.dimensions().map(f64::from);
        let rect=tx::canvas(d.dimensions());
        let mut state=Self{
            kind,size,rect,quad:rectangle(rect),angle:0.,flip:[false;2],line:None,ratio:usize::from(kind==Kind::Resize),
            aspect:size,dpi:d.dpi.clamp(1.,2400.),output:None,grid:if kind==Kind::Perspective{5}else{0},
            variant:0,shade:0.35,outside:kind==Kind::Canvas,relative:false,unit:0,anchor:Some([0.5;2]),
            tint:0,custom:[250,247,238],remove:false,trim:Default::default(),
            kernel:if kind==Kind::Resize{Kernel::Lanczos}else{Kernel::Cubic},
        };
        if kind.frame(){state.to_selection(d);}
        state
    }
    pub fn to_selection(&mut self,d:&Document){
        if let Some(b)=d.selection.as_ref().and_then(|v|v.bounds()){
            self.rect=b.map(f64::from);self.quad=rectangle(self.rect);self.angle=0.;self.line=None;self.ratio=0;
        }
    }
    pub fn crop_quad(self)->Quad{
        if self.kind==Kind::Perspective{return self.quad;}
        let q=rectangle(self.rect);
        if self.angle==0.{return q;}
        let m=tx::Matrix::rotation(self.angle.to_radians()).about(center(self.rect));
        q.map(|p|m.map(p))
    }
    pub fn natural(self)->Pt{
        if self.kind!=Kind::Perspective{return dimensions(self.rect);}
        let [a,b,c,d]=self.quad;
        let w=(len(sub(b,a))+len(sub(c,d)))*0.5;
        let h=(len(sub(d,a))+len(sub(c,b)))*0.5;
        if self.ratio!=0{
            let r=self.ratio_value();
            let x=(w*h*r).sqrt();[x,x/r]
        }else{[w,h]}
    }
    pub fn result(self)->[u32;2]{self.output.unwrap_or_else(||self.natural()).map(|n|n.round().clamp(1.,MAX) as u32)}
    pub fn ratio_value(self)->f64{
        if self.ratio==0{0.}else{(self.aspect[0]/self.aspect[1].max(0.01)).clamp(1./MAX,MAX)}
    }
    pub fn select_ratio(&mut self,i:usize){
        self.ratio=i;
        self.aspect=match i{1=>self.size,2=>[1.,1.],3=>[3.,2.],4=>[4.,3.],5=>[4.,5.],6=>[5.,7.],
            7=>[16.,9.],8=>[9.,16.],9=>[2.,3.],10=>[1.61803398875,1.],_=>dimensions(self.rect)};
        self.constrain();
    }
    pub fn constrain(&mut self){
        let r=self.ratio_value();
        if r==0.{return;}
        let adjust=|[w,h]:Pt|if w/h>r{[h*r,h]}else{[w,w/r]};
        if self.kind!=Kind::Perspective{
            let n=adjust(dimensions(self.rect));
            self.rect=from_center(center(self.rect),n);
        }
        if let Some(target)=&mut self.output{*target=adjust(*target);}
        self.normalize();
    }
    pub fn swap(&mut self){
        let [w,h]=dimensions(self.rect);
        if self.kind!=Kind::Perspective{self.rect=from_center(center(self.rect),[h,w]);}
        else if self.ratio==0{self.aspect=self.natural();self.ratio=11;}
        self.aspect.swap(0,1);
        if self.ratio!=0{self.ratio=11;}
        if let Some(out)=&mut self.output{out.swap(0,1);}
        self.normalize();
    }
    pub fn set_dimensions(&mut self,i:usize,n:f64,output:bool){
        let mut size=if output{self.output.unwrap_or_else(||self.natural())}else{dimensions(self.rect)};
        let r=self.ratio_value();
        size[i]=n.clamp(1.,MAX);
        if r>0.{
            size[1-i]=if i==0{size[i]/r}else{size[i]*r};
            let factor=1f64.min(MAX/size[0].max(size[1]));
            size=scale(size,factor);
        }
        if output{self.output=Some(size.map(|n|n.clamp(1.,MAX)));}
        else{
            let [x,y,_,_]=self.rect;
            self.rect=[x,y,x+size[0],y+size[1]];
            self.normalize();
        }
    }
    pub fn unit_scale(self,i:usize)->f64{
        let dpi=self.dpi as f64;
        match self.unit{1=>dpi/25.4,2=>dpi/2.54,3=>dpi,4=>self.size[i]/100.,_=>1.}
    }
    pub fn bound(self,[x,y]:Pt)->Pt{
        if self.outside{[x,y].map(|n|n.clamp(-MAX,MAX*2.))}
        else{[x.clamp(0.,self.size[0]),y.clamp(0.,self.size[1])]}
    }
    pub fn normalize(&mut self){
        if self.kind==Kind::Perspective{
            self.quad=self.quad.map(|p|self.bound(p));return;
        }
        self.angle=(self.angle+180.).rem_euclid(360.)-180.;
        let [w,h]=dimensions(self.rect).map(|v|v.clamp(1.,MAX));
        if self.kind==Kind::Resize{
            self.rect=[0.,0.,w.round(),h.round()];return;
        }
        if self.kind==Kind::Canvas{
            let [w,h]=[w.round(),h.round()];
            let [x,y]=self.anchor.map_or([self.rect[0],self.rect[1]],|[u,v]|[(self.size[0]-w)*u,(self.size[1]-h)*v])
                .map(|v|v.round().clamp(-MAX,MAX));
            self.rect=[x,y,x+w,y+h];return;
        }
        let mut c=center(self.rect);
        let mut dims=[w,h];
        if !self.outside{
            let (s,co)=self.angle.to_radians().sin_cos();
            let bx=w*co.abs()+h*s.abs();
            let by=h*co.abs()+w*s.abs();
            let shrink=1f64.min(self.size[0]/bx).min(self.size[1]/by);
            dims=scale(dims,shrink);
            for (i,span) in [bx,by].into_iter().enumerate(){
                let half=(span*shrink*0.5).min(self.size[i]*0.5);
                c[i]=c[i].max(half).min(self.size[i]-half);
            }
        }
        self.rect=from_center(c,dims);
        if self.angle==0.{
            let [w,h]=dims.map(|n|n.round().clamp(1.,MAX));
            let [x,y]=self.bound([self.rect[0].round(),self.rect[1].round()]);
            let x=if self.outside{x}else{x.min(self.size[0]-w)};
            let y=if self.outside{y}else{y.min(self.size[1]-h)};
            self.rect=[x,y,x+w,y+h];
        }
    }
    pub fn translate(&mut self,delta:Pt){
        self.anchor=None;
        if self.kind==Kind::Perspective{
            let [l,t,r,b]=tx::bbox(self.quad);
            let mut d=delta;
            if !self.outside{d=[d[0].max(-l).min(self.size[0]-r),d[1].max(-t).min(self.size[1]-b)];}
            self.quad=self.quad.map(|p|add(p,d));
        }else{
            self.rect=from_center(add(center(self.rect),delta),dimensions(self.rect));
        }
        self.normalize();
    }
    pub fn resize_handle(&mut self,index:usize,delta:Pt,lock:bool,around:bool){
        let uv=frame::HANDLES[index];
        let pivot=if around{[0.5,0.5]}else{uv.map(|x|1.-x)};
        let angle=self.angle.to_radians();
        let old=dimensions(self.rect);
        let offset=axis(delta,-angle);
        let mut n=old;
        for i in 0..2{
            if uv[i]!=0.5{n[i]=(old[i]+offset[i]/(uv[i]-pivot[i])).clamp(1.,MAX);}
        }
        let mut ratio=self.ratio_value();
        if lock{ratio=if ratio==0.{old[0]/old[1]}else{0.};}
        if ratio>0.{
            if uv[1]==0.5||uv[0]!=0.5&&((n[0]-old[0]).abs()>(n[1]-old[1]).abs()*ratio){n[1]=n[0]/ratio;}
            else{n[0]=n[1]*ratio;}
            n=scale(n,1f64.min(MAX/n[0].max(n[1])));
        }
        let adjustment=axis([(0.5-pivot[0])*(n[0]-old[0]),(0.5-pivot[1])*(n[1]-old[1])],angle);
        self.rect=from_center(add(center(self.rect),adjustment),n);
        self.anchor=None;self.normalize();
    }
    pub fn fill(self,fg:[u8;3],bg:[u8;3])->Option<canvas::Color>{
        let [r,g,b]=match self.tint{1=>[255;3],2=>[0;3],3=>fg,4=>bg,5=>self.custom,_=>return None};
        Some(canvas::rgba16([r,g,b,255]))
    }
    pub fn plan(self,fg:[u8;3],bg:[u8;3])->crop::Frame{
        let resize=self.kind==Kind::Resize;
        let source=if resize{rectangle([0.,0.,self.size[0],self.size[1]])}else{self.crop_quad()};
        crop::Frame{source,output:self.result(),dpi:self.dpi,kernel:self.kernel,retain:!self.remove,
            extension:if self.outside{self.fill(fg,bg)}else{None},flatten_text:self.kind==Kind::Perspective}
    }
}
