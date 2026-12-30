//! Project effect footprints into the same sparse coordinate set used
//! by the viewport, thumbnails, export and merge. Group effects add to
//! child extents, including completely empty neighbouring source tiles.
use crate::{Document,Layer,Coord,EDGE,style};
use std::collections::BTreeSet;

impl Document{
    pub fn style_reach(&self)->(u32,bool){
        let mut max=0;let mut global=false;
        for layer in self.layers.iter().filter(|l|l.visible&&l.opacity>0){
            let halo = layer.mask_halo();
            let program = style::compiled(layer);
            if halo==0 && program.is_none(){continue;}
            let mut padding=program.as_ref().map_or(0,|p|p.padding()).saturating_add(halo);
            for p in self.ancestors(layer.id){padding=padding.saturating_add(style::padding(p));}
            max=max.max(padding);
            global|=program.is_some_and(|p|p.needs_bounds()||p.full_surface());
        }
        (max,global)
    }
    fn margin(&self,l:&Layer)->Option<(u32,bool)>{
        let mut reach=0u32;
        let mut full=false;
        for row in std::iter::once(l).chain(self.ancestors(l.id)){
            if !row.visible||row.opacity==0{return None;}
            if let Some(p)=style::compiled(row){
                reach=reach.saturating_add(p.extension());
                full|=p.full_surface();
            }else if row.fill_opacity==0{return None;}
        }
        Some((reach.div_ceil(EDGE),full))
    }
    pub(crate)fn styled_coords(&self,[x0,y0]:Coord,[x1,y1]:Coord)->BTreeSet<Coord>{
        let x1=x1.min(self.width.saturating_sub(1)/EDGE);
        let y1=y1.min(self.height.saturating_sub(1)/EDGE);
        let mut out=BTreeSet::new();
        if x1<x0||y1<y0{return out;}
        let mut spans=vec![Vec::<(u32,u32)>::new();(y1-y0+1)as usize];
        for layer in &self.layers{
            let Some((pad,full))=self.margin(layer)else{continue;};
            if full{
                return (y0..=y1).flat_map(|y|(x0..=x1).map(move|x|[x,y])).collect()
            }
            if layer.group{continue;}
            let lo=[x0.saturating_sub(pad),y0.saturating_sub(pad)];
            let hi=[x1.saturating_add(pad),y1.saturating_add(pad)];
            // Adjacent source tiles are coalesced before projection. A
            // completely filled layer emits a single run per tile row.
            let mut last:Option<(u32,u32,u32)>=None;
            let mut emit=|(a,b,y):(u32,u32,u32)|{
                let top=y.saturating_sub(pad).max(y0)-y0;
                let bottom=y.saturating_add(pad).min(y1)-y0;
                for spans in &mut spans[top as usize..=bottom as usize]{
                    spans.push((a.saturating_sub(pad).max(x0),b.saturating_add(pad).min(x1)));
                }
            };
            for ([x,y],_)in layer.pixels.window(lo,hi){
                if let Some((a,b,row))=last{
                    if row==y&&x<=b.saturating_add(2*pad+1){
                        last=Some((a,x,y));continue;
                    }
                    emit((a,b,row));
                }
                last=Some((x,x,y));
            }
            if let Some(run)=last{emit(run);}
        }
        for (offset,mut row)in spans.into_iter().enumerate(){
            row.sort_unstable();
            let mut next=x0;
            for (start,end)in row{
                if end<next{continue;}
                out.extend((start.max(next)..=end).map(|x|[x,y0+offset as u32]));
                next=end+1;
                if next>x1{break;}
            }
        }
        out
    }
}
#[cfg(test)]
mod tests{
    use super::*;
    use crate::{Depth,flatten_tile,SIDE};
    use mousedraw_style::{Style,Kind};
    #[test]
    fn empty_neighbour_is_visible_with_fill_at_zero_and_source_beyond_clip(){
        let mut d=Document::new(768,384,Depth::Sixteen).unwrap();
        let l=d.active_mut();l.fill_opacity=0;
        l.pixels.row_mut(127,33,768)[0]=[332,45,7,65535];
        let mut a=Style::default();a.add(Kind::Stroke).unwrap();
        style::write(l,&a).unwrap();
        assert!(d.content_in([1,0],[1,0]).contains(&[1,0]));
        assert_ne!(flatten_tile(&d,[1,0],false)[33*SIDE][3],0);
        assert!(d.content_in([4,0],[10,10]).is_empty());
        assert!(d.content_in([42,99],[100,100]).is_empty());
        d.active_mut().visible=false;
        assert!(d.content_coords().is_empty());
    }
}
