//! Snapshot only the visible leaves. A small viewport probes the tile map
//! directly, whereas a full-page overview visits sparse entries instead.
use egui::{Pos2,Rect,Vec2,pos2,vec2};
use mousedraw_canvas::{Coord,Document,EDGE,Layer,Tile,mul};
use std::{collections::BTreeMap,sync::{Arc,Weak,atomic::AtomicUsize}};

pub(crate) const PAGE:u32=512;
pub(crate) const RAW_PER_PAGE:u32=(PAGE/EDGE)*(PAGE/EDGE);
pub(crate) const MAX_PAGES:u32=64;
pub(crate) const RAW_CAPACITY:u32=RAW_PER_PAGE*MAX_PAGES;
const MAX_SCENE_ENTRIES:usize=256*1024;

#[derive(Clone,Copy,PartialEq,Eq)]
pub(crate) struct Style {
    pub mode:u32,
    pub clipped:bool,
    pub opacity:u16,
    pub default:u16,
    pub density:u16,
}

pub(crate) struct Leaf {
    pub color:Arc<Tile>,
    pub mask:Option<Arc<Tile>>,
    pub style:Style,
}

pub(crate) struct Identity {
    color:Weak<Tile>,
    mask:Option<Weak<Tile>>,
    style:Style,
}

impl Identity {
    pub fn matches(&self,leaf:&Leaf)->bool {
        self.style==leaf.style && self.color.as_ptr()==Arc::as_ptr(&leaf.color)
            && self.mask.as_ref().map(Weak::as_ptr)==leaf.mask.as_ref().map(Arc::as_ptr)
    }
}

impl Leaf {
    fn capture(layer:&Layer,coord:Coord,tile:&Arc<Tile>,opacity:u16)->Self {
        let mask=layer.mask.as_ref().filter(|_|layer.mask_enabled && layer.mask_density>0);
        let style=Style {
            mode:layer.blend as u32,clipped:layer.clip,opacity,
            default:if mask.is_some(){layer.mask_default}else{u16::MAX},
            density:if mask.is_some(){layer.mask_density}else{0},
        };
        Self {
            color:tile.clone(),
            mask:mask.and_then(|plane|plane.tile(coord)).cloned(),
            style,
        }
    }
    pub fn identity(&self)->Identity {
        Identity {
            color:Arc::downgrade(&self.color),mask:self.mask.as_ref().map(Arc::downgrade),style:self.style,
        }
    }
}

pub(crate) struct Stack {
    pub coord:Coord,
    pub leaves:Vec<Leaf>,
    // A missing or invisible base must break the previous clipping chain.
    base:usize,
}

impl Stack {
    pub fn cost(&self)->u32 {
        self.leaves.iter().map(|leaf|1+u32::from(leaf.mask.is_some())).sum()
    }
    pub fn matches(&self,old:&[Identity])->bool {
        self.leaves.len()==old.len() && old.iter().zip(&self.leaves).all(|(id,l)|id.matches(l))
    }
}

#[derive(Clone,Copy)]
pub(crate) struct View {
    pub origin:Pos2,
    pub dx:Vec2,
    pub dy:Vec2,
}

impl View {
    pub fn document(self,p:Pos2)->Pos2 {
        let delta=p-self.origin;
        let det=self.dx.x*self.dy.y-self.dx.y*self.dy.x;
        pos2((delta.x*self.dy.y-delta.y*self.dy.x)/det,(delta.y*self.dx.x-delta.x*self.dx.y)/det)
    }

    fn screen(self,r:Rect)->Rect {
        let center=self.origin+self.dx*r.center().x+self.dy*r.center().y;
        let rx=self.dx*r.width()*0.5;
        let ry=self.dy*r.height()*0.5;
        let half=vec2(rx.x.abs()+ry.x.abs(),rx.y.abs()+ry.y.abs());
        Rect::from_min_max(center-half,center+half)
    }
}

pub(crate) struct Scene {
    pub budget:u64,
    pub focus:Option<Pos2>,
    pub area:Rect,
    pub view:View,
    pub size:Coord,
    pub grid:Coord,
    pub paper:[f32;4],
    pub tiles:Vec<Stack>,
    pub level:u32,
    pub index:AtomicUsize,
}

impl Scene {
    pub fn plan(doc:&Document,corners:[Pos2;4],clip:Rect,ppp:f32)->Result<Option<Self>,()> {
        let size=doc.dimensions();
        if size.contains(&0) || doc.layers.iter().any(|l|l.group || l.parent.is_some())
            || !ppp.is_finite() || ppp<=0. || corners.iter().any(|p|!p.is_finite()) {return Err(());}
        let grid=size.map(|n|n.div_ceil(EDGE));
        if grid.iter().any(|&n|n>PAGE) {return Err(());}
        let view=View {
            origin:corners[0],
            dx:(corners[1]-corners[0])/size[0] as f32,
            dy:(corners[3]-corners[0])/size[1] as f32,
        };
        let det=view.dx.x*view.dy.y-view.dy.x*view.dx.y;
        let scale=view.dx.length().max(view.dy.length())*ppp;
        if !det.is_finite() || det==0. || !scale.is_finite() || scale<=0. {return Err(());}
        let level=(-scale.log2()).floor().clamp(0.,7.) as u32;
        let side=EDGE>>level;
        let max_tiles=MAX_PAGES*(PAGE/side)*(PAGE/side);
        let half_texel=(1u32<<level) as f32*0.5;
        let visible=clip.intersect(Rect::from_points(&corners).expand(1./ppp));
        if !visible.is_positive() {return Ok(None);}
        let view_box=Rect::from_points(&[
            visible.left_top(),visible.right_top(),visible.right_bottom(),visible.left_bottom(),
        ].map(|p|view.document(p))).expand(half_texel+1./scale);
        let low=[view_box.left(),view_box.top()].map(|v|(v.floor() as u32)/EDGE);
        let high=[
            (view_box.right().ceil() as u32).div_ceil(EDGE).min(grid[0]),
            (view_box.bottom().ceil() as u32).div_ceil(EDGE).min(grid[1]),
        ];
        if low[0]>=high[0] || low[1]>=high[1] {return Ok(None);}
        let probes=(high[0]-low[0])*(high[1]-low[1]);
        let mut area=Rect::NOTHING;
        let mut stacks=BTreeMap::<Coord,Stack>::new();
        let mut total=0;
        let mut base=0;
        for (order,layer) in doc.layers.iter().enumerate() {
            if !layer.clip {base=order+1;}
            let opacity=mul(layer.opacity,layer.fill_opacity);
            if !layer.visible || opacity==0 || layer.pixels.is_empty() {continue;}
            let mut visit=|coord:Coord,tile:&Arc<Tile>|->Result<(),()> {
                if coord[0]<low[0] || coord[0]>=high[0] || coord[1]<low[1] || coord[1]>=high[1] {
                    return Ok(());
                }
                if layer.clip && stacks.get(&coord).is_none_or(|stack|stack.base!=base) {
                    return Ok(());
                }
                if !stacks.contains_key(&coord) {
                    let origin=pos2((coord[0]*EDGE) as f32,(coord[1]*EDGE) as f32);
                    let [width,height]=doc.tile_size(coord);
                    let r=Rect::from_min_size(origin,vec2(width as f32,height as f32));
                    // The half-texel halo includes neighbouring tiles needed
                    // for fractional zoom, including rotated screen edges.
                    let bounds=view.screen(r.expand(half_texel)).expand(1./ppp).intersect(visible);
                    if !bounds.is_positive(){return Ok(());}
                    if stacks.len() as u32>=max_tiles {return Err(());}
                    area=area.union(bounds);
                }
                total+=1;
                if total>MAX_SCENE_ENTRIES {return Err(());}
                let stack=stacks.entry(coord).or_insert_with(||Stack {
                    coord,leaves:Vec::new(),base,
                });
                stack.base=base;
                stack.leaves.push(Leaf::capture(layer,coord,tile,opacity));
                Ok(())
            };
            if probes<=1024 && probes as usize<=layer.pixels.len()*3 {
                for y in low[1]..high[1] {
                    for x in low[0]..high[0] {
                        if let Some(tile)=layer.pixels.tile([x,y]) {visit([x,y],tile)?;}
                    }
                }
            } else {
                for (coord,tile) in layer.pixels.iter() {visit(coord,tile)?;}
            }
        }
        if stacks.is_empty() {return Ok(None);}
        let mut tiles:Vec<_>=stacks.into_values().collect();
        if tiles.iter().any(|s|s.cost()>RAW_CAPACITY) {return Err(());}
        tiles.sort_unstable_by_key(|s|(s.coord[1],s.coord[0]));
        let paper=doc.paper.unwrap_or([0;4]).map(|v|f32::from(v)/65535.);
        Ok(Some(Self {
            area,view,size,grid,paper,tiles,level,budget:u64::MAX,focus:None,index:AtomicUsize::new(usize::MAX),
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use mousedraw_canvas::{Depth,Layer};

    fn plan(d:&Document,clip:Rect)->Result<Option<Scene>,()> {
        let r=Rect::from_min_size(Pos2::ZERO,vec2(d.width as f32,d.height as f32));
        Scene::plan(d,[r.left_top(),r.right_top(),r.right_bottom(),r.left_bottom()],clip,1.)
    }

    #[test]
    fn sparse_visibility_and_clipping_chain_breaks() {
        let mut d=Document::new(65536,65536,Depth::Sixteen).unwrap();
        for x in [0,128,260,65000] {
            d.active_mut().pixels.row_mut(x,0,65536)[0]=[65535;4];
        }
        let mut spacer=Layer::empty(2,"sparse");
        spacer.pixels.row_mut(0,0,65536)[0]=[1;4];
        d.layers.push(spacer);
        let mut clipped=Layer::empty(3,"clip");
        clipped.clip=true;
        for x in [0,128] {clipped.pixels.row_mut(x,0,65536)[0]=[2;4];}
        d.layers.push(clipped);
        let clip=Rect::from_min_max(pos2(0.,0.),pos2(128.,64.));
        let scene=plan(&d,clip).unwrap().unwrap();
        assert_eq!(scene.tiles.len(),2);
        assert_eq!(scene.tiles[0].leaves.len(),3);
        assert_eq!(scene.tiles[1].leaves.len(),1);
        d.layers[1].visible=false;
        let scene=plan(&d,clip).unwrap().unwrap();
        assert_eq!(scene.tiles[0].leaves.len(),1);
        d.layers[1].group=true;
        assert!(plan(&d,clip).is_err());
    }
}
