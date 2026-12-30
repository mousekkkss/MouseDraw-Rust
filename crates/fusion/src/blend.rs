use super::*;

/// The frame rectangle never changes the candidate's stored image or crop.
/// Manual live controls and older automatic edges have distinct border rules.
#[derive(Debug,Clone,Copy,PartialEq)]
pub struct Blend {
    pub overlap:u32,
    pub feather:u32,
    pub inside:bool,
    pub natural:bool,
    pub live:bool,
    pub overlap_set:bool,
    pub feather_set:bool,
    pub opacity:f32,
}
impl Default for Blend {
    fn default()->Self{
        Self{overlap:32,feather:22,inside:true,natural:true,live:false,
            overlap_set:false,feather_set:true,opacity:1.}
    }
}
impl Blend {
    pub fn read(board:&Board,f:&Frame)->Self{
        let extra=&f.extra;
        let settings=&board.settings;
        Self{
            overlap:f.overlap.max(0) as u32,
            feather:f.feather.max(0) as u32,
            inside:extra["blendMode"].as_str().filter(|s|!s.is_empty())
                .or_else(||settings["blendMode"].as_str())!=Some("outside"),
            natural:extra["blendNatural"].as_bool().or_else(||settings["blendNatural"].as_bool()).unwrap_or(true),
            live:extra["liveFeather"]==true,
            overlap_set:extra["overlapSet"]==true,
            feather_set:extra["featherSet"]!=false,
            opacity:extra["resultOpacity"].as_f64().unwrap_or(1.).clamp(0.,1.) as f32,
        }
    }
    pub(crate) fn validate(self)->Result<()>{
        if self.overlap>65536||self.feather>65536||!(0.0..=1.).contains(&self.opacity) {
            return Err("重叠、羽化或候选透明度超出范围".into());
        }
        Ok(())
    }
}

#[derive(Debug,Copy,Clone)]
struct Axis {
    span:[i32;2],
    limit:i32,
    fade:[i32;2],
    band:[i32;2],
}
#[derive(Debug,Copy,Clone)]
pub(crate) struct Edge {
    axes:[Axis;2],
    stops:f64,
    tone_width:f64,
    natural:bool,
}
impl Edge {
    pub fn new(style:Blend,size:[u32;2],area:Area,frame:Area)->Self{
        let modern=style.live||style.overlap_set;
        let overlap=style.overlap as i32;
        let mut feather=style.feather as i32;
        if style.inside && !style.live {
            feather=if style.feather_set{feather.max(2)}else{
                let width=if style.natural{(0.06*frame[2].min(frame[3]) as f64).round()as i32}else{0};
                feather.max(8).max(width)
            };
        }
        let axes=[0usize,1].map(|k|{
            let start=area[k];
            let len=area[k+2];
            let limit=size[k]as i32;
            let room=[frame[k]-start,start+len-frame[k]-frame[k+2]];
            let trim=room.map(|n|(n-if style.inside{0}else{overlap}).clamp(0,len));
            let span=[start+trim[0],start+len-trim[1]];
            let half=((span[1]-span[0])/2).max(0);
            let border=[span[0]<=0,span[1]>=limit];
            let fade=[0usize,1].map(|j|{
                if border[j] && !style.live{return 0;}
                if style.inside||style.live{return feather.min(half);}
                let reach=if modern{half}else{(len-trim[j])/2};
                feather.max(room[j].clamp(0,overlap)).min(reach)
            });
            let band=room.map(|margin|{
                if style.overlap_set && (style.inside||margin<=0){overlap.min(half)}else{0}
            });
            Axis{span,limit,fade,band}
        });
        let [w,h]=axes.map(|a|a.span[1]-a.span[0]);
        Self{axes,stops:if modern{16.}else{12.},
            tone_width:(w.min(h)as f64*0.35).max(16.),natural:style.natural}
    }

    /// Low word is coverage, high word is field strength. Using the same
    /// small axis tables on CPU and GPU avoids vendor-dependent smoothstep
    /// and rounding differences without uploading a full image on a drag.
    pub fn word(&self,k:usize,x:i32)->u32 {
        let axis=self.axes[k];
        let [lo,hi]=axis.span;
        if x<lo||x>=hi{return 0;}
        let left=x-lo;
        let right=hi-x-1;
        let mut alpha=1.;
        for (j,at) in [left,right].into_iter().enumerate(){
            let dist=at as f64+0.5;
            let apply=|span:i32|{
                if span==0||dist>=span as f64{return 1.;}
                let index=dist*self.stops/span as f64;
                let a=index.floor();
                let start=smooth(a/self.stops);
                let end=smooth((a+1.)/self.stops);
                start+(end-start)*(index-a)
            };
            alpha*=apply(axis.fade[j])*(0.5+0.5*apply(axis.band[j]));
        }
        let tone=if self.natural {
            let p=if lo==0{i32::MAX}else{left};
            let q=if hi==axis.limit{i32::MAX}else{right};
            1.-0.85*smooth((p.min(q) as f64/self.tone_width).min(1.))
        }else{0.};
        (alpha*65535.).round()as u32|(((tone*65535.).round()as u32)<<16)
    }
}
fn smooth(t:f64)->f64{t*t*(3.-2.*t)}
