//! Retain at most one running and one pending request. The high-rate
//! pointer path only updates a recipe and its on-canvas controls.
use super::*;
use mousedraw_canvas::{flatten_tile,EDGE,SIDE,Color as Pixel};
use mousedraw_edits::{geometry::{Kernel,proxy},gradient::preview,Work};
use egui::{ColorImage,TextureHandle,TextureOptions,Mesh};

type Lut=mousedraw_composite_gpu::Lut;
struct RequestImage{q:Recipe,source:Option<Pattern>,mode:Mode}
#[derive(Default,Clone,Copy,PartialEq)]
pub(super)enum Mode{#[default]Composite,Fill,Original}
struct Frame{base:Arc<Document>,image:ColorImage}
#[derive(Default)]
pub(super) struct Overlay{
    target:Option<Target>,
    base:Option<Arc<Document>>,
    pending:Option<RequestImage>,
    rendering:Option<Ticket<Frame>>,
    pub image:Option<TextureHandle>,
    pub error:String,
    pub hold:bool,
}
fn geometry(d:&Desk,quality:bool)->Coord{
    let doc=d.editor.doc();let [w,h]=doc.dimensions();
    // A densely layered file receives a smaller scratch canvas. Nothing
    // changes in the full-precision source or the final transaction.
    let planes=doc.layers.iter().filter(|l|l.visible).map(|l|1+u64::from(l.mask.is_some())).sum::<u64>().max(1);
    let bytes=(d.resources.limits.bytes()/4).min(92*MIB)as f64;
    let pixels=(bytes/(12.*(planes as f64+5.))).min(if quality{460000.}else if d.limit_previews(){48000.}else{118000.});
    let pixels=if d.android{pixels.min(208000.)}else{pixels};
    let max=w.max(h);
    let side=((pixels/(w as f64*h as f64)).sqrt()*max as f64).floor().clamp(1.,1536.)as u32;
    let side=side.min(max);
    [w,h].map(|v|((v*side+max/2)/max).max(1))
}
fn show_pixel(pixel:Pixel,x:u32,y:u32,lut:Option<&Lut>)->C{
    let [r,g,b,a]=rgba8(crate::display::in_proof(pixel,lut));
    if a==255{return C::from_rgb(r,g,b);}
    let matte=if (x/9+y/9)&1==0{212u32}else{181u32};
    let mix=|k:u8|((k as u32*a as u32+matte*(255-a as u32)+127)/255)as u8;
    C::from_rgb(mix(r),mix(g),mix(b))
}
fn render(doc:&Document,r:RequestImage,base:Option<Arc<Document>>,target:Coord,budget:usize,lut:Option<Lut>,ctx:&mousedraw_workset::Context)->Result<Frame>{
    let mut work=Work::new(ctx,budget);
    let [w,h]=target;
    let base=match base{
        Some(base) if base.dimensions()==target=>base,
        _=>{
            let dense=doc.stored_tiles()>450||doc.width.max(doc.height)>5800;
            let kernel=if dense{Kernel::Nearest}else{Kernel::Area};
            Arc::new(proxy(doc,target,kernel,&mut work)?)
        }
    };
    let pixels=match r.mode{
        Mode::Original=>(*base).clone(),
        Mode::Composite=>preview(doc,&base,&r.q,r.source.as_ref().map(|t|&t.pixels),&mut work)?,
        Mode::Fill=>{
            let mut model=r.q;
            model.destination=Destination::Layer;model.clip=false;model.blend=Blend::Normal;model.opacity=FULL;
            let mut blank=Document::new(w,h,doc.depth)?;
            blank.paper=None;
            preview(doc,&blank,&model,r.source.as_ref().map(|t|&t.pixels),&mut work)?
        }
    };
    work.reserve(w as usize*h as usize*4+SIDE*SIDE*8)?;
    let mut image=ColorImage::new([w as usize,h as usize],C::TRANSPARENT);
    for ty in 0..h.div_ceil(EDGE){
        for tx in 0..w.div_ceil(EDGE){
            ctx.checkpoint()?;
            let page=flatten_tile(&pixels,[tx,ty],true);
            let x=tx*EDGE;let y=ty*EDGE;
            for j in 0..(h-y).min(EDGE){
                let index=((y+j)*w+x)as usize;
                for i in 0..(w-x).min(EDGE){
                    let pixel=page[j as usize*SIDE+i as usize];
                    image.pixels[index+i as usize]=show_pixel(pixel,x+i,y+j,lut.as_ref());
                }
            }
        }
    }
    Ok(Frame{base,image})
}
impl Overlay{
    pub(super)fn clear(&mut self){*self=Self::default();}
    pub(super)fn active(&self)->bool{self.pending.is_some()||self.rendering.is_some()}
    pub(super)fn request(&mut self,d:&Desk,q:Recipe,source:Option<Pattern>){
        self.request_mode(d,q,source,Mode::Composite);
    }
    pub(super)fn request_mode(&mut self,d:&Desk,mut q:Recipe,source:Option<Pattern>,mode:Mode){
        if self.target.as_ref().is_none_or(|v|!v.matches(d)){self.clear();self.target=Some(Target::new(d));}
        q.spec.ramp=resolve(d,q.spec.ramp);
        self.hold=false;
        self.pending=Some(RequestImage{q,source,mode});
        d.context.request_repaint();
    }
    fn launch(&mut self,d:&Desk,r:RequestImage,quality:bool)->Result<()>{
        let size=geometry(d,quality);
        let base=self.base.clone();
        let doc=d.editor.doc().clone();
        let bytes=(d.resources.limits.bytes()/3).min(112*MIB);
        let lut=d.filters.display_lut(&doc);
        self.rendering=Some(d.resources.queue()?.submit(Priority::Interactive,bytes,move|ctx|{
            render(&doc,r,base,size,bytes,lut,ctx)
        })?);
        Ok(())
    }
    pub(super)fn tick(&mut self,d:&Desk){self.update(d,false);}
    pub(super)fn update(&mut self,d:&Desk,quality:bool){
        if self.target.as_ref().is_some_and(|v|!v.matches(d))||self.hold&&!d.edits.busy(){
            self.clear();return;
        }
        if let Some(result)=self.rendering.as_mut().and_then(Ticket::try_take){
            self.rendering=None;
            match result{
                Ok(v)=>{
                    self.base=Some(v.base);
                    if let Some(image)=&mut self.image{image.set(v.image,TextureOptions::LINEAR);}
                    else{self.image=Some(d.context.load_texture("fill-proxy",v.image,TextureOptions::LINEAR));}
                    self.error.clear();
                }
                Err(e)=>self.error=e,
            }
            d.context.request_repaint();
        }
        if self.rendering.is_none()&&let Some(p)=self.pending.take()
            &&let Err(e)=self.launch(d,p,quality){self.error=e;}
    }
    pub(super)fn paint(&self,d:&Desk,ui:&Ui){
        let Some(image)=&self.image else{return;};
        let corners=d.view.corners(Pos2::ZERO,d.view.size.to_pos2());
        let mut mesh=Mesh::with_texture(image.id());
        for (pos,uv) in corners.into_iter().zip([pos2(0.,0.),pos2(1.,0.),pos2(1.,1.),pos2(0.,1.)]){
            mesh.vertices.push(egui::epaint::Vertex{pos,uv,color:C::WHITE});
        }
        mesh.indices.extend_from_slice(&[0,1,2,0,2,3]);
        ui.painter().with_clip_rect(d.view.rect).add(Shape::mesh(mesh));
    }
}
