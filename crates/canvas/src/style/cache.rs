//! A bounded cache for repeated point sampling. A weak COW identity only
//! survives while that exact plane is unchanged. No project data is pinned.
use super::*;
use crate::tiles::TilesToken;

fn same(key:&Option<Weak<str>>,data:Option<&Arc<str>>)->bool{
    match (key,data){
        (None,None)=>true,
        (Some(a),Some(b))=>std::ptr::eq(a.as_ptr(),Arc::as_ptr(b)),
        _=>false,
    }
}
fn same_plane(key:&Option<TilesToken>,data:Option<&Tiles>)->bool{
    match (key,data){(None,None)=>true,(Some(a),Some(b))=>a.matches(b),_=>false}
}
fn flags(l:&Layer)->[bool;5]{[l.group,l.visible,l.passthrough,l.clip,l.mask_enabled]}
fn channels(l:&Layer)->[u16;4]{[l.opacity,l.fill_opacity,l.mask_density,l.mask_default]}
struct Signature{
    id:LayerId,parent:Option<LayerId>,flags:[bool;5],channels:[u16;4],blend:Blend,
    paint:TilesToken,mask:Option<TilesToken>,vector:Option<TilesToken>,base:Option<u16>,
    legacy:Option<Weak<str>>,adjustment:Option<Weak<str>>,feather:Option<Weak<str>>,
}
impl Signature{
    fn new(doc:&Document,l:&Layer)->Self{
        let vector=crate::vector_mask::for_layer(doc,l);
        Self{id:l.id,parent:l.parent,flags:flags(l),channels:channels(l),blend:l.blend,
            paint:l.pixels.token(),mask:l.mask.as_ref().map(Tiles::token),vector:vector.map(|(v,_)|v.token()),
            base:vector.map(|(_,a)|a),legacy:l.metadata.get(OLD_ROW).map(Arc::downgrade),
            feather:l.metadata.get("psd.feather").map(Arc::downgrade),
            adjustment:l.metadata.get(crate::effect::ADJUSTMENT).map(Arc::downgrade)}
    }
    fn matches(&self,doc:&Document,l:&Layer)->bool{
        let vector=crate::vector_mask::for_layer(doc,l);
        self.id==l.id&&self.parent==l.parent&&self.flags==flags(l)&&self.channels==channels(l)&&self.blend==l.blend
            &&self.paint.matches(&l.pixels)&&same_plane(&self.mask,l.mask.as_ref())
            &&same_plane(&self.vector,vector.map(|(v,_)|v))&&self.base==vector.map(|(_,a)|a)
            &&same(&self.feather,l.metadata.get("psd.feather"))
            &&same(&self.legacy,l.metadata.get(OLD_ROW))&&same(&self.adjustment,l.metadata.get(crate::effect::ADJUSTMENT))
    }
}

struct Area{r:Rect,colors:Vec<Color>}
impl Area{
    fn copy(&self,r:Rect,out:&mut[Color]){
        if r==self.r{out.copy_from_slice(&self.colors);return}
        let i=((r.y-self.r.y)*self.r.width+r.x-self.r.x)as usize;
        out.copy_from_slice(&self.colors[i..i+out.len()]);
    }
}
#[derive(Default)]
struct State{
    dimensions:[u32;2],layers:Vec<Signature>,recent:VecDeque<Area>,
    frames:std::collections::BTreeMap<LayerId,Rect>,
}
impl State{
    fn matches(&self,d:&Document)->bool{
        self.dimensions==d.dimensions()&&self.layers.len()==d.layers.len()
            &&self.layers.iter().zip(&d.layers).all(|(a,b)|a.matches(d,b))
    }
}
thread_local!{
    static RECENT:RefCell<State>=RefCell::new(State::default());
}
pub(super) fn frame(id:LayerId,compute:impl FnOnce()->Rect)->Rect{
    if let Some(hit)=RECENT.with(|s|s.borrow().frames.get(&id).copied()){return hit}
    let r=compute();
    RECENT.with(|s|s.borrow_mut().frames.insert(id,r));
    r
}
pub(super) fn draw(doc:&Document,r:Rect,out:&mut[Color]){
    let hit=RECENT.with(|cell|{
        let mut state=cell.borrow_mut();
        if !state.matches(doc){
            *state=State{dimensions:doc.dimensions(),layers:doc.layers.iter().map(|l|Signature::new(doc,l)).collect(),..Default::default()};
        }
        let known=state.recent.iter().position(|area|area.r.contains(r.x,r.y)&&
            area.r.contains(r.x+r.width-1,r.y+r.height-1));
        if let Some(i)=known{
            let area=state.recent.remove(i).unwrap();
            area.copy(r,out);state.recent.push_front(area);return true
        }
        false
    });
    if hit{return}
    // One dab should never force a whole tile. Spans share narrow strips
    // while exporters that request full tiles still use one mask per tile.
    let (w,h)=if r.height>1{(EDGE,EDGE)}else if r.width==1{(8,8)}else{(EDGE,16)};
    let target=Rect::new(r.x/w*w,r.y/h*h,w,h);
    let colors=stack::compose(doc,target);
    let area=Area{r:target,colors};
    area.copy(r,out);
    RECENT.with(|s|{
        let mut state=s.borrow_mut();
        if state.recent.len()>=48{state.recent.pop_back();}
        state.recent.push_front(area);
    });
}
