//! Crop in document coordinates, then wrap and soften in tile coordinates.
//! Transparent pixels retain their stored RGB unless a visible neighbour
//! contributes to the premultiplied edge blend.
use super::*;

#[derive(Clone,Copy,Debug,PartialEq,Eq)]
pub(super) struct Definition{
    pub area:[u32;4],pub visible:bool,pub selection:bool,pub offset:[i32;2],pub edge:u32,
}
impl Definition{
    pub fn new(size:[u32;2],selection:Option<[u32;4]>)->Self{
        let [w,h]=size;
        Self{area:selection.unwrap_or([0,0,w,h]),visible:true,selection:selection.is_some(),offset:[0,0],edge:0}
    }
    pub fn size(self)->[u32;2]{[self.area[2],self.area[3]]}
    pub fn limit(self)->u32{128.min(self.area[2].min(self.area[3])/2)}
    pub fn bounds(&mut self,[x,y,width,height]:[u32;4],[w,h]:[u32;2]){
        let x=x.min(w-1);let y=y.min(h-1);
        self.area=[x,y,width.clamp(1,w-x),height.clamp(1,h-y)];
        self.offset=[0;2];self.edge=self.edge.min(self.limit());
    }
}
pub(super) fn selected(doc:&Document)->Option<[u32;4]>{
    let [l,t,r,b]=doc.selection.as_ref()?.bounds()?;
    Some([l,t,r-l,b-t])
}
fn pair(a:Color,b:Color,t:f64)->(Color,Color){
    let mix=|p:Color,q:Color|{
        let x=p[3]as f64*(1.-t);let y=q[3]as f64*t;let n=x+y;
        if n<=0.{return p}
        let mut v=[0;4];v[3]=n.round()as u16;
        for c in 0..3{v[c]=((p[c]as f64*x+q[c]as f64*y)/n).round()as u16}
        v
    };
    (mix(a,b),mix(b,a))
}
fn soften(out:&mut Tiles,[w,h]:[u32;2],radius:u32,ctx:&Worker)->Result<(),String>{
    let n=radius.min(w.min(h)/2);
    let mut fuse=|x:u32,y:u32,u:u32,v:u32,t:f64|{
        let left=out.pixel(x,y);let right=out.pixel(u,v);
        if left==right{return}
        let (a,b)=pair(left,right,t);
        if a!=left{out.row_mut(x,y,w)[0]=a}
        if b!=right{out.row_mut(u,v,w)[0]=b}
    };
    for k in 0..n{
        ctx.checkpoint()?;
        let mix=0.25*(1.+(std::f64::consts::PI*k as f64/n as f64).cos());
        for y in 0..h{fuse(k,y,w-1-k,y,mix)}
        for x in 0..w{fuse(x,k,x,h-1-k,mix)}
    }
    Ok(())
}
/// Bucket proxy samples by their source page. A source tile is composited at
/// most once, even when cropping off-grid or wrapping both axes.
fn spans(origin:u32,extent:u32,count:u32,shift:i32)->Vec<Vec<(u32,u32)>>{
    let end=(origin+extent).div_ceil(EDGE);
    let mut rows=vec![vec![];end as usize];
    for n in 0..count{
        let src=origin+((n*2+1)as u64*extent as u64/(2*count)as u64)as u32;
        let dest=(n as i32+shift).rem_euclid(count as i32)as u32;
        rows[(src/EDGE)as usize].push((src,dest))
    }
    rows
}
pub(super) fn extract(doc:&Document,def:Definition,name:String,side:u32,budget:usize,ctx:&Worker)->Result<Pattern,String>{
    let [left,top,w,h]=def.area;
    store::valid([w,h])?;
    if left>doc.width.saturating_sub(w)||top>doc.height.saturating_sub(h)||w>doc.width||h>doc.height{
        return Err("取样范围必须在画布内".into())
    }
    if !def.visible&&doc.active_layer().group{return Err("图层组请使用合并可见图层".into())}
    let mask=if def.selection{Some(doc.selection.as_ref().ok_or("当前没有选区")?)}else{None};
    let k=(side.max(1)as f64/w.max(h)as f64).min(1.);
    let [width,height]=[w,h].map(|n|(n as f64*k).round().max(1.)as u32);
    if store::cost([width,height]).saturating_add(4<<20)>budget{return Err(store::LIMIT.into())}
    let [dx,dy]=def.offset.map(|v|(v as f64*k).round()as i32);
    let rows=spans(top,h,height,dy);let columns=spans(left,w,width,dx);
    let coords=if def.visible{Some(doc.content_in(canvas::tiles::coord(left,top),canvas::tiles::coord(left+w-1,top+h-1)))}else{None};
    let mut output=Tiles::default();let mut visible=false;
    for (ty,ys)in rows.iter().enumerate().filter(|(_,r)|!r.is_empty()){
        for (tx,xs)in columns.iter().enumerate().filter(|(_,v)|!v.is_empty()){
            ctx.checkpoint()?;
            let key=[tx as u32,ty as u32];
            let buffer;
            let data=if let Some(set)=&coords{
                if !set.contains(&key){continue}
                buffer=canvas::flatten_tile(doc,key,false);buffer.as_slice()
            }else if let Some(page)=doc.active_layer().pixels.tile(key){page.pixels()}else{continue};
            for &(source_y,dest_y)in ys{
                let mut pos=0;
                while pos<xs.len(){
                    let (source_x,dest_x)=xs[pos];
                    let n=canvas::tiles::span(dest_x,width).min(xs.len()-pos);
                    let row=&mut output.row_mut(dest_x,dest_y,width)[..n];
                    if k==1.&&mask.is_none(){
                        let at=canvas::tiles::offset(source_x,source_y);
                        row.copy_from_slice(&data[at..at+n]);
                    }else{
                        for (p,&(x,_))in row.iter_mut().zip(&xs[pos..pos+n]){
                            *p=data[canvas::tiles::offset(x,source_y)];
                            if let Some(mask)=mask{p[3]=canvas::mul(p[3],mask.value(x,source_y));}
                        }
                    }
                    visible|=row.iter().any(|p|p[3]!=0);pos+=n;
                }
            }
        }
    }
    if !visible&&side==u32::MAX{return Err("选定范围完全透明，请更换图案来源或范围".into())}
    soften(&mut output,[width,height],(def.edge.min(def.limit())as f64*k).round()as u32,ctx)?;
    let keys=output.iter().map(|(key,_)|key).collect();output.prune(&keys);
    Ok(Pattern{name,width,height,pixels:output})
}
pub(super) fn image(pattern:&Pattern)->egui::ColorImage{
    let mut rgba=Vec::with_capacity(pattern.width as usize*pattern.height as usize*4);
    for y in 0..pattern.height{for x in (0..pattern.width).step_by(SIDE){
        for &p in pattern.pixels.row(x,y,pattern.width){rgba.extend_from_slice(&canvas::rgba8(p))}
    }}
    egui::ColorImage::from_rgba_unmultiplied([pattern.width as usize,pattern.height as usize],&rgba)
}
/// Filter in premultiplied space so transparent RGB does not create a dark
/// edge around a light design. The small repeating period is intentional.
pub(super) fn icon(p:&Pattern)->egui::ColorImage{
    const N:usize=80;
    let period=p.width.max(p.height).max(32)as f64;
    let step=period/N as f64;
    let count=if step>1.5{2}else{1};
    let axis=|extent:u32|{
        let n=extent as f64;
        (0..N*count).map(|i|{
            let x=((i as f64+0.5)*step/count as f64-0.5).rem_euclid(n);
            let left=(x.floor()as u32).min(extent-1);let right=(left+1)%extent;
            let t=(x-x.floor())as f32;
            [(left,1.-t),(right,t)]
        }).collect::<Vec<_>>()
    };
    let u=axis(p.width);let v=axis(p.height);
    let mut image=egui::ColorImage::new([N,N],C::TRANSPARENT);
    let normalization=1./(257.*(count*count)as f32);
    for (j,row)in v.chunks_exact(count).enumerate(){
        for (i,col)in u.chunks_exact(count).enumerate(){
            let mut mix=[0f32;4];
            for ys in row{for xs in col{
                for &(y,wy)in ys{for &(x,wx)in xs{
                    let source=p.pixels.pixel(x,y);
                    let a=source[3]as f32*wx*wy;
                    for c in 0..3{mix[c]+=source[c]as f32*a;}
                    mix[3]+=a;
                }}
            }}
            if mix[3]>0.{
                let channel=|c:usize|(mix[c]/(257.*mix[3])).round()as u8;
                image.pixels[j*N+i]=C::from_rgba_unmultiplied(channel(0),channel(1),channel(2),(mix[3]*normalization).round()as u8);
            }
        }
    }
    image
}
