//! A second display pass for independent editing. Its writable surface
//! consists of display textures only. A private list of presentation rows
//! borrows immutable sparse planes just while scheduling a frame.
use super::*;
use mousedraw_canvas::{Layer, Tiles, vector_mask};
use mousedraw_composite_gpu::LayerMatte;
use std::collections::HashSet;

#[derive(Clone,Copy)]
enum Source {
    Row,
    Silhouette,
    Mask,
}

struct Link {
    source: usize,
    id: u64,
    kind: Source,
    vector: Option<(String,String)>,
}

struct Target {
    selected: HashSet<u64>,
    doc: Document,
    links: Vec<Link>,
    blank: Tiles,
}

impl Target {
    fn build(original: &Document, selected: &HashSet<u64>) -> Self {
        // Descendants of a selected group belong to the proof. Ancestors
        // retain their mask, style and opacity without including siblings.
        let picked=|id| id==original.active || selected.contains(&id);
        let mut include=HashSet::new();
        for l in &original.layers {
            if picked(l.id) || original.ancestors(l.id).any(|a|picked(a.id)) {
                include.insert(l.id);
                include.extend(original.ancestors(l.id).map(|a|a.id));
            }
        }
        let mut next=0u64;
        let mut unique=||{
            loop {
                next+=1;
                if original.layer(next).is_none(){return next;}
            }
        };
        let mut target=Self {
            selected:selected.clone(),
            doc:Document{
                metadata:Default::default(),assets:Default::default(),planes:Default::default(),
                width:original.width,height:original.height,dpi:original.dpi,depth:original.depth,
                layers:Vec::with_capacity(include.len()),active:original.active,
                edit_mask:false,selection:None,paper:None,
            },
            links:Vec::with_capacity(include.len()),blank:Tiles::default(),
        };
        for (i,l) in original.layers.iter().enumerate().filter(|(_,l)|include.contains(&l.id)) {
            let mut row=l.clone();
            if l.clip {
                let base=original.layers[..i].iter().enumerate().rev()
                    .find(|(_,b)|!b.clip&&b.parent==l.parent);
                row.clip=base.is_some_and(|(_,b)|include.contains(&b.id));
                if !row.clip && !l.group && let Some((bi,b))=base && !b.group {
                    // A clipped row can be selected without its base. Use
                    // that base's existing alpha as a pass-through mask.
                    // Neither the base color nor unrelated siblings appear.
                    let mut shape=Layer::empty(unique(),String::new());
                    shape.group=true;
                    shape.passthrough=true;
                    shape.parent=l.parent;
                    shape.visible=b.visible && b.opacity!=0 && b.fill_opacity!=0;
                    row.parent=Some(shape.id);
                    target.push(shape,bi,b,Source::Silhouette);
                    if b.mask.is_some() && b.mask_enabled && b.mask_density!=0 {
                        let mut mask=Layer::empty(unique(),String::new());
                        mask.group=true;
                        mask.passthrough=true;
                        mask.parent=row.parent;
                        mask.mask_default=b.mask_default;
                        mask.mask_density=b.mask_density;
                        let _=mask.set_mask_feather(b.mask_feather());
                        row.parent=Some(mask.id);
                        target.push(mask,bi,b,Source::Mask);
                    }
                }
            }
            target.push(row,i,l,Source::Row);
        }
        target
    }

    fn push(&mut self,mut row:Layer,source:usize,original:&Layer,kind:Source){
        let mut vector=None;
        if !matches!(kind,Source::Mask)
            && let Some(base)=original.metadata.get(vector_mask::BASE)
        {
            row.metadata.insert(vector_mask::BASE.into(),base.clone());
            let name=vector_mask::key(row.id);
            self.doc.planes.insert(name.clone(),self.blank.clone());
            vector=Some((vector_mask::key(original.id),name));
        }
        row.pixels=self.blank.clone();
        row.mask=None;
        self.doc.layers.push(row);
        self.links.push(Link{source,id:original.id,kind,vector});
    }

    fn matches(&self, doc:&Document, selected:&HashSet<u64>)->bool {
        self.doc.active==doc.active && self.doc.dimensions()==doc.dimensions()
            && &self.selected==selected
            && self.links.iter().all(|k|doc.layers.get(k.source).is_some_and(|l|l.id==k.id))
    }

    fn bind(&mut self, source:&Document){
        for (l,key) in self.doc.layers.iter_mut().zip(&self.links) {
            let base=&source.layers[key.source];
            match key.kind {
                Source::Row=>{
                    l.pixels=base.pixels.clone();
                    l.mask=base.mask.clone();
                }
                Source::Silhouette=>l.mask=Some(base.pixels.clone()),
                Source::Mask=>l.mask=base.mask.clone(),
            }
            if let Some((from,to))=&key.vector {
                if let Some(plane)=source.planes.get(from){
                    if let Some(dest)=self.doc.planes.get_mut(to){*dest=plane.clone();}
                    else{self.doc.planes.insert(to.clone(),plane.clone());}
                }else{
                    self.doc.planes.remove(to);
                }
            }
        }
    }

    fn release(&mut self) {
        // Drop the temporary Arc links before the next input event. An
        // inactive proof must not force a private COW copy on every dab.
        for row in &mut self.doc.layers {
            row.pixels=self.blank.clone();
            row.mask=None;
        }
        for plane in self.doc.planes.values_mut(){*plane=self.blank.clone();}
    }
}

pub(super) struct Proof {
    target: Target,
    pub(super) surface: Projection,
}

impl Proof {
    pub(super) fn select(
        previous:Option<Box<Self>>,doc:&Document,targets:&HashSet<u64>,matte:LayerMatte,
    )->Box<Self> {
        if let Some(mut prior)=previous
            && prior.target.matches(doc,targets)
            && let Some(board)=prior.surface.board.as_mut()
            && board.matte.touch==matte.touch
        {
            board.matte=matte;
            return prior;
        }
        Box::new(Self{
            target:Target::build(doc,targets),
            surface:Projection{
                board:Some(Board{matte,textures:Default::default()}),
                ..Default::default()
            }
        })
    }

    pub(super) fn draw(&mut self,ui:&Ui,doc:&Document,view:&View,budget:u64,lut:Option<&Lut>)->bool {
        self.target.bind(doc);
        let result=self.surface.draw(ui,&self.target.doc,view,budget,None,lut);
        self.target.release();
        result
    }
}

/// Pair the target with its own sparse display cache. Reserve a bounded
/// part of the existing budget, without adding a second full allowance.
pub(super) fn budgets(total:u64,enabled:bool)->(u64,u64){
    let overlay=if enabled{(total/3).min(64<<20)}else{0};
    (total-overlay,overlay)
}

pub(super) struct Board {
    pub(super) matte:LayerMatte,
    textures:[Option<TextureHandle>;2],
}

impl Board {
    pub(super) fn tint(&self)->Color32 {
        Color32::from_white_alpha((self.matte.opacity()*255.).round()as u8)
    }

    // Occupied tiles already include an opaque backed proof. Fill only
    // the gaps to avoid applying the fade twice through the same pixel.
    pub(super) fn gaps(&mut self,painter:&egui::Painter,doc:&Document,view:&View,
                       visible:Rect,level:u32,keys:&[Coord]){
        let size=vec2(doc.width as f32,doc.height as f32);
        let bounds=visible.intersect(Rect::from_min_size(Pos2::ZERO,size));
        if !bounds.is_positive(){return;}
        let lo=[bounds.min.x,bounds.min.y].map(|x|x as u32/EDGE);
        let hi=[bounds.max.x,bounds.max.y].map(|x|(x.ceil()as u32).div_ceil(EDGE));
        let checks= !self.matte.touch && level<=3;
        let tint=self.tint();
        let pattern=self.textures[usize::from(checks)].get_or_insert_with(||{
            let side=if checks{16}else{1};
            let mut image=ColorImage::new([side,side],Color32::WHITE);
            for (i,pixel) in image.pixels.iter_mut().enumerate(){
                *pixel=display_color(self.matte.backdrop((i%side)as u32,(i/side)as u32,level));
            }
            let options=TextureOptions{wrap_mode:egui::TextureWrapMode::Repeat,..TextureOptions::NEAREST};
            painter.ctx().load_texture("layer backdrop",image,options)
        });
        let mut mesh=Mesh::with_texture(pattern.id());
        let scale=view.size/size;
        gaps(lo,hi,keys,|a,b|{
            let pos=|[x,y]:Coord|vec2((x*EDGE)as f32,(y*EDGE)as f32).min(size);
            let min=pos(a);
            let max=pos(b);
            let vertices=view.corners((min*scale).to_pos2(),(max*scale).to_pos2());
            let uv=Rect::from_min_max((min/16.).to_pos2(),(max/16.).to_pos2());
            let base=mesh.vertices.len()as u32;
            for (pos,uv) in vertices.into_iter().zip([uv.left_top(),uv.right_top(),uv.right_bottom(),uv.left_bottom()]){
                mesh.vertices.push(egui::epaint::Vertex{pos,uv,color:tint});
            }
            mesh.indices.extend_from_slice(&[base,base+1,base+2,base,base+2,base+3]);
        });
        if !mesh.indices.is_empty(){painter.add(Shape::mesh(mesh));}
    }
}

/// Keys arrive from the document's BTreeSet in [column,row] order.
/// Runs use half-open coordinates. A completely empty 64K page is one quad.
fn gaps(lo:Coord,hi:Coord,keys:&[Coord],mut emit:impl FnMut(Coord,Coord)){
    if lo[0]>=hi[0]||lo[1]>=hi[1]{return;}
    let mut cursor=lo;
    for &[x,y] in keys {
        if x<lo[0]||y<lo[1]||x>=hi[0]||y>=hi[1]{continue;}
        if x!=cursor[0] {
            if cursor[1]!=lo[1] {
                if cursor[1]<hi[1]{emit(cursor,[cursor[0]+1,hi[1]]);}
                cursor=[cursor[0]+1,lo[1]];
            }
            if x>cursor[0]{emit(cursor,[x,hi[1]]);}
            cursor=[x,lo[1]];
        }
        if y>cursor[1]{emit(cursor,[x+1,y]);}
        cursor=[x,y+1];
    }
    if cursor[1]!=lo[1] {
        if cursor[1]<hi[1]{emit(cursor,[cursor[0]+1,hi[1]]);}
        cursor=[cursor[0]+1,lo[1]];
    }
    if cursor[0]<hi[0]{emit(cursor,hi);}
}

#[cfg(test)]
mod tests;
