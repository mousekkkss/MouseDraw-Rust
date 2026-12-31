//! Use the native ink engine as an independent coverage mask. Each touched
//! span recombines the pre-stroke pixels with the history source exactly once,
//! even if input packets overlap or a final taper replays the whole stroke.
use super::*;
use crate::{Blend,PaintMode,mul,blend_at,interpolate,Tile,EDGE,SIDE,PIXELS,CLEAR};
use std::{collections::BTreeMap,sync::Arc};
mod art;
pub use art::ArtStyle;
const SIZE:&str="来源尺寸与当前画布不同，请选择相同尺寸的状态";
const LOCKED:&str="该图层不允许直接写入，请选择可编辑的像素图层或蒙版";

#[derive(Clone)]
pub struct HistoryInk{
    pub pixels:Tiles,
    pub size:Coord,
    pub blend:Blend,
    pub art:Option<ArtStyle>,
    pub area:u8,
    pub tolerance:u8,
}
impl HistoryInk{
    pub fn plain(pixels:Tiles,size:Coord)->Self{
        Self{pixels,size,blend:Blend::Normal,art:None,area:34,tolerance:0}
    }
    pub fn check(&self,doc:&Document)->Result<(),String>{
        if self.size!=doc.dimensions(){return Err(SIZE.into());}
        let layer=doc.active_layer();
        if !doc.editable(layer.id)||if doc.edit_mask{layer.mask.is_none()}else{
            layer.group||layer.lock_pixels||crate::effect::protected(layer)
        }{return Err(LOCKED.into());}
        Ok(())
    }
}
pub(super) fn label(mask:Option<&BrushMask>)->&'static str{
    match mask{
        Some(m) if m.options.art.is_some()=>"历史记录艺术画笔",
        Some(_)=>"历史记录画笔",
        None=>"笔迹",
    }
}
impl Editor{
    pub fn begin_history(&mut self,mut spec:StrokeSpec,source:HistoryInk)->bool{
        if self.drawing()||source.check(self.doc()).is_err(){return false;}
        let diameter=spec.brush.size;
        let seed=spec.seed;
        spec.color=[65535;4];spec.tool=Tool::Brush;
        spec.brush.paint_mode=PaintMode::default();
        spec.brush.controls.pigment=None;spec.brush.controls.contact_wash=false;
        spec.brush.dilution=0.;
        spec.brush.wetness=0.;spec.brush.wet_alpha=false;spec.brush.color_pickup=0.;
        spec.brush.bleed_spread=0.;spec.brush.bleed_glaze=0.;spec.brush.sample_lower=false;
        if !self.begin(spec){return false;}
        if let Some(live)=&mut self.live{
            let coverage=Coverage{size:source.size,pixels:Tiles::default(),spans:BTreeMap::new(),reset:false};
            live.restore=Some(Box::new(BrushMask{coverage,options:source,cache:art::Cache::new(seed,diameter)}));
        }
        true
    }
}
struct Coverage{
    size:Coord,
    pixels:Tiles,
    spans:BTreeMap<(u32,u32),u32>,
    reset:bool,
}
impl Surface for Coverage{
    fn size(&self)->Coord{self.size}
    fn row(&self,x:u32,y:u32)->&[Color]{self.pixels.row(x,y,self.size[0])}
    fn row_mut(&mut self,x:u32,y:u32)->&mut [Color]{
        let left=self.spans.entry((x/EDGE,y)).or_insert(x);
        *left=(*left).min(x);
        self.pixels.row_mut(x,y,self.size[0])
    }
    fn has_baseline(&self)->bool{true}
    fn reset_to_baseline(&mut self){
        self.spans.clear();
        self.pixels=Tiles::default();
        self.reset=true;
    }
}
#[derive(Clone,Copy)]
struct Rule{mask:bool,lock:bool,blend:Blend,paint:bool}
impl Rule{
    #[inline]
    fn apply(self,dst:Color,src:Color,amount:u16,x:u32,y:u32)->Color{
        if amount==0{return dst;}
        if self.mask{
            let gray=((u64::from(src[0])*30+u64::from(src[1])*59+u64::from(src[2])*11+50)/100) as u16;
            let weight=mul(amount,src[3]);
            return [0,0,0,mul(dst[3],65535-weight).saturating_add(mul(gray,weight))];
        }
        if self.lock{
            if dst[3]==0{return dst;}
            let mut opaque=dst;opaque[3]=65535;
            let mut result=blend_at(opaque,src,amount,self.blend,x,y);
            result[3]=dst[3];return result;
        }
        if !self.paint&&self.blend==Blend::Normal{return interpolate(dst,src,amount);}
        blend_at(dst,src,amount,self.blend,x,y)
    }
}
pub(super) struct BrushMask{
    coverage:Coverage,
    options:HistoryInk,
    cache:art::Cache,
}
impl BrushMask{
    pub(super) fn push(&mut self,stroke:&mut Stroke,p:InkPoint,out:&mut Vec<Dab>,target:&mut Target<'_>){
        stroke.push_into(p,&mut self.coverage,out);
        self.update(target);
    }
    pub(super) fn end(&mut self,stroke:Stroke,point:Option<InkPoint>,target:&mut Target<'_>){
        if let Some(p)=point{stroke.finish_at(p,&mut self.coverage);}
        else{stroke.finish(&mut self.coverage);}
        self.update(target);
    }
    fn update(&mut self,target:&mut Target<'_>){
        if std::mem::take(&mut self.coverage.reset){target.reset_to_baseline();}
        let width=target.size[0];
        let blank=target.mask_row;
        let baseline=target.baseline;
        let selection=target.selection;
        let rule=Rule{mask:blank.is_some(),lock:target.lock,paint:self.options.art.is_some(),blend:self.options.blend};
        for ((_,y),x) in std::mem::take(&mut self.coverage.spans){
            let coords=tiles::coord(x,y);
            let old=if let Some(default)=blank&&baseline.tile(coords).is_none(){
                &default[..tiles::span(x,width)]
            }else{baseline.row(x,y,width)};
            let coverage=self.coverage.pixels.row(x,y,width);
            let source=if let Some(style)=self.options.art{
                let row=self.cache.get(coords,baseline,&self.options,style);
                let start=tiles::offset(x,y);
                &row[start..start+old.len()]
            }else{self.options.pixels.row(x,y,width)};
            let mask=selection.map(|s|s.row(x,y));
            let out=target.row_mut(x,y);
            for i in 0..out.len(){
                let a=coverage[i][3];
                let amount=mask.map_or(a,|m|mul(a,m[i]));
                out[i]=rule.apply(old[i],source[i],amount,x+i as u32,y);
            }
        }
    }
}
/// Fill uses an atomic, bounded set of changed pages. A transparent source
/// can erase existing color pages, so include destination pages as well.
pub fn restore_area(doc:&mut Document,source:&HistoryInk,keep:bool,cap:usize,
    mut check:impl FnMut()->Result<(),String>)->Result<bool,String>{
    check()?;source.check(doc)?;
    let layer=doc.active_layer();
    let input=doc.current_plane();
    let rule=Rule{mask:doc.edit_mask,lock:!doc.edit_mask&&(keep||layer.alpha_lock),paint:false,blend:Blend::Normal};
    let blank=if rule.mask{[0,0,0,layer.mask_default]}else{CLEAR};
    let [width,height]=doc.dimensions();
    let mut output=input.clone();
    let mut keys=BTreeSet::new();
    const LIMIT:&str="历史填充超出工作内存，请缩小选区或增加预算";
    for (key,_) in source.pixels.iter().chain(input.iter()){
        if key[0]>=width.div_ceil(EDGE)||key[1]>=height.div_ceil(EDGE){continue;}
        keys.insert(key);
        if keys.len()>cap/128{return Err(LIMIT.into());}
    }
    let mut room=cap.saturating_sub(keys.len()*128);
    let mut changed=false;
    for coord in keys{
        check()?;
        let [x0,y0]=coord.map(|v|v*EDGE);
        if doc.selection.as_ref().is_some_and(|s|s.base()==0&&s.page(coord).is_none()){continue;}
        let from=source.pixels.tile(coord);
        let was=input.tile(coord);
        if (rule.mask||rule.lock)&&from.is_none(){continue;}
        if room<tiles::BYTES+512{return Err(LIMIT.into());}
        let mut page=was.map_or_else(||vec![blank;PIXELS],|v|v.read_pixels().into_owned());
        let mut touched=false;
        for j in 0..EDGE.min(height-y0){
            let y=y0+j;
            let source_row=from.map(|t|t.row(j as usize));
            let select=doc.selection.as_ref().map(|s|s.row(x0,y));
            for i in 0..EDGE.min(width-x0){
                let p=i as usize+SIDE*j as usize;
                let coverage=select.map_or(65535,|m|m[i as usize]);
                let mut color=rule.apply(page[p],source_row.map_or(CLEAR,|row|row[i as usize]),coverage,x0+i,y);
                if doc.depth==Depth::Eight{color=rgba16(rgba8(color));}
                touched|=color!=page[p];page[p]=color;
            }
        }
        if touched{
            changed=true;
            if page.iter().all(|&p|p==blank){output.set(coord,None);}
            else{
                room-=tiles::BYTES+512;
                output.set(coord,Tile::from_pixels(page).map(Arc::new));
            }
        }
    }
    check()?;
    if changed{
        let mask=doc.edit_mask;
        *doc.active_mut().plane_mut(mask)=output;
    }
    Ok(changed)
}

#[cfg(test)]
mod tests{
    use super::*;
    fn example()->(Document,HistoryInk){
        let mut d=Document::new(257,16,Depth::Sixteen).unwrap();
        let mut src=Tiles::default();
        for y in 0..16{
            for x in 104..148{
                d.active_mut().pixels.row_mut(x,y,257)[0]=[404,506,15,20346];
                src.row_mut(x,y,257)[0]=[x as u16*32,2002,13331,65535];
            }
        }
        (d,HistoryInk::plain(src,[257,16]))
    }
    fn spec()->StrokeSpec{
        StrokeSpec{
            tool:Tool::Brush,brush:Brush{size:24.,pressure_size:false,hardness:1.,..Default::default()},
            color:[109,22,77,65535],seed:133,
        }
    }
    #[test]
    fn history_coverage_ignores_colour_pickup_and_stored_pigment(){
        let (d,src)=example();
        let mut pen=spec();
        pen.brush.controls.pigment=Some(mousedraw_ink::Pigment {
            mode:Blend::Multiply,strength:0.77,..Default::default()
        });
        pen.brush.wetness=0.64;
        pen.brush.controls.contact_wash=true;
        pen.brush.dilution=0.41;
        pen.brush.wet_alpha=true;
        let mut e=Editor::new(d);
        assert!(e.begin_history(pen,src.clone()));
        e.push(InkPoint::new(127.5,7.5,1.,1));
        assert!(e.end());
        assert_eq!(e.doc().current_plane().pixel(127,7),src.pixels.pixel(127,7));
    }
    #[test]
    fn source_fill_retains_low_words_selection_and_alpha_lock(){
        let (mut d,src)=example();
        let mut selection=crate::Selection::new(d.dimensions(),0);
        selection.row_mut(127,6)[0]=65535;selection.row_mut(128,6)[0]=17333;
        d.selection=Some(selection);
        let old=d.current_plane().clone();
        assert!(restore_area(&mut d,&src,false,1,||Ok(())).is_err());
        assert!(old.same(d.current_plane()));
        assert!(restore_area(&mut d,&src,false,4<<20,||Ok(())).unwrap());
        assert_eq!(d.current_plane().pixel(127,6),src.pixels.pixel(127,6));
        assert_eq!(d.current_plane().pixel(128,6),interpolate(old.pixel(128,6),src.pixels.pixel(128,6),17333));
        assert_eq!(d.current_plane().pixel(126,6),old.pixel(126,6));
        d.active_mut().pixels=old;
        restore_area(&mut d,&src,true,4<<20,||Ok(())).unwrap();
        assert_eq!(d.current_plane().pixel(127,6),[127*32,2002,13331,20346]);
    }
    #[test]
    fn a_second_dab_never_applies_selection_twice_and_transparent_pixels_can_erase(){
        let (mut d,mut src)=example();
        src.pixels.row_mut(128,7,257)[0]=CLEAR;
        let mut s=crate::Selection::new(d.dimensions(),65535);
        s.row_mut(127,7)[0]=31611;d.selection=Some(s);
        let old=d.current_plane().pixel(127,7);
        let mut e=Editor::new(d);
        assert!(e.begin_history(spec(),src.clone()));
        for t in [0,4000,8000]{e.push(InkPoint::new(127.5,7.5,1.,t));}
        assert!(e.end());
        assert_eq!(e.doc().current_plane().pixel(128,7),CLEAR);
        assert_eq!(e.doc().current_plane().pixel(127,7),interpolate(old,src.pixels.pixel(127,7),31611));
        assert!(e.undo());assert_eq!(e.doc().current_plane().pixel(127,7),old);
    }
    #[test]
    fn restoration_rejects_stale_or_protected_layers_but_supports_a16_masks(){
        let (mut d,mut src)=example();
        let before=d.current_plane().clone();
        src.size[1]+=1;assert!(src.check(&d).is_err());src.size=d.dimensions();
        d.active_mut().metadata.insert(crate::effect::SMART.into(),"{}".into());
        assert!(src.check(&d).is_err());
        d.active_mut().mask_default=65000;
        d.active_mut().mask=Some(Tiles::default());d.edit_mask=true;
        restore_area(&mut d,&src,true,4<<20,||Ok(())).unwrap();
        assert!(before.same(&d.active_layer().pixels));
        assert_eq!(d.current_plane().pixel(0,0)[3],65000);
        assert!(d.current_plane().pixel(127,7)[3]<65000);
    }
    #[test]
    fn art_styles_are_stable_at_the_page_boundary_and_independent_of_request_order(){
        let (d,mut src)=example();
        for style in ArtStyle::ALL{
            src.art=Some(style);
            let mut a=art::Cache::new(27,17.);
            let mut b=art::Cache::new(27,17.);
            let left=a.get([0,0],d.current_plane(),&src,style).to_vec();
            let right=b.get([1,0],d.current_plane(),&src,style).to_vec();
            assert!(left.iter().chain(&right).any(|p|p[3]>0));
            assert_eq!(left,b.get([0,0],d.current_plane(),&src,style));
            assert_eq!(right,a.get([1,0],d.current_plane(),&src,style));
        }
    }
}
