use super::*;

#[derive(Clone,Copy,PartialEq,Eq,Default)]
pub(super) enum Tag{#[default] Open,Wall,Bridge,Outside,Chosen,Veto,Checking,Closed}
#[derive(Clone,Copy,Default)]
pub(super) struct Cell{
    pub alpha:u16,pub score:u16,pub strength:u16,pub state:Tag,pub seed:bool,
}
pub(super) struct Grid{
    pub area:Area,pub cols:usize,pub rows:usize,pub cells:Vec<Cell>,pub queue:Vec<u32>,
}
fn difference(a:Color,b:Color)->u16{
    let opacity=a[3].abs_diff(b[3]);
    if a[3]==0||b[3]==0{return opacity;}
    (0..3).fold(opacity,|n,i|n.max(a[i].abs_diff(b[i])))
}
fn monochrome(value:Color)->Color{[value[3],value[3],value[3],FULL]}
fn ink(p:Color)->u16{mul(!sel::luma(p),p[3])}
fn classify(o:&Options,p:Color,seed:Color,tol:u16)->(u16,bool){
    let [r,g,b,a]=p;
    let (d,reverse)=if o.mode==Mode::Point{(difference(p,seed),false)}else{
        match o.target{
            Target::All=>(0,false),
            Target::Clear=>(a,false),
            Target::Soft=>(if a<FULL{0}else{FULL},false),
            Target::Other|Target::InsideClear|Target::Solids|Target::Silhouette=>(a,true),
            Target::ClearWhite|Target::NotWhite|Target::InsideWhite=>(a.min(!r.min(g).min(b)),o.target!=Target::ClearWhite),
            Target::Black|Target::NonBlack|Target::InsideBlack=>(r.max(g).max(b).max(!a),o.target!=Target::Black),
            Target::Color|Target::NotColor=>(difference(p,rgb(o.color)),o.target==Target::NotColor),
        }
    };
    if reverse{(!d,d>tol)}else{(d,d<=tol)}
}
impl Grid{
    pub fn new(area:Area,w:&mut Work<'_>)->Result<Self>{
        let n=area.len();
        if n==0||n>u32::MAX as usize{return Err(LIMIT.into());}
        w.reserve(n.checked_mul(std::mem::size_of::<Cell>()+4).ok_or(LIMIT)?.saturating_add(BYTES*3))?;
        Ok(Self{area,cols:area.width() as usize,rows:area.height() as usize,cells:vec![Cell::default();n],queue:Vec::with_capacity(n)})
    }
    pub fn prepare(&mut self,doc:&Document,req:&Request,lasso:Option<&Selection>,reader:sel::Reader<'_>,w:&Work<'_>)->Result<()>{
        let o=&req.options;
        if o.mode==Mode::Missed{self.sweep(req,w)?;}
        let [l,t]=self.area.lo;
        let [r,b]=self.area.hi;
        let first=req.points[0];
        let convert=if reader.monochrome(){monochrome}else{std::convert::identity::<Color>};
        let sample=|x,y|convert(reader.sample([x,y]));
        let seed=sample(first.x as u32,first.y as u32);
        let use_alpha=if o.mode==Mode::Point{seed[3]<16448}else{matches!(o.target,Target::Clear|Target::Soft)};
        let tol=257*u16::from(o.tolerance);
        let detect_walls=o.enclosed()&&o.target==Target::All;
        for ty in t/EDGE..b.div_ceil(EDGE){
            for tx in l/EDGE..r.div_ceil(EDGE){
                w.checkpoint()?;
                let tile=reader.tile([tx,ty]);
                for y in t.max(ty*EDGE)..b.min((ty+1)*EDGE){
                    let row=(y-t)as usize*self.cols;
                    for x in l.max(tx*EDGE)..r.min((tx+1)*EDGE){
                        let i=row+(x-l)as usize;
                        let k=tiles::offset(x,y);
                        let p=convert(tile[k]);
                        let (score,pass)=classify(o,p,seed,tol);
                        let a=if doc.selection.as_ref().is_some_and(|s|s.value(x,y)==0){0}
                            else if o.mode==Mode::Missed{self.cells[i].alpha}
                            else{lasso.map_or(FULL,|path|path.value(x,y))};
                        self.cells[i]=Cell{alpha:a,score,strength:if use_alpha{p[3]}else{ink(p)},
                            state:if pass{Tag::Open}else{Tag::Wall},seed:false};
                        if detect_walls{
                            let mut edge=|other:usize,neighbor:Color|{
                                if difference(p,neighbor)>tol{
                                    let mark=if (ink(p),p[3])>(ink(neighbor),neighbor[3]){i}else{other};
                                    self.cells[mark].state=Tag::Wall;
                                }
                            };
                            if x>l{edge(i-1,if x.is_multiple_of(EDGE){sample(x-1,y)}else{convert(tile[k-1])});}
                            if y>t{edge(i-self.cols,if y.is_multiple_of(EDGE){sample(x,y-1)}else{convert(tile[k-SIDE])});}
                        }
                    }
                }
            }
        }
        if o.mode==Mode::Point&&o.contiguous{self.mark_seeds(req,w)?;}
        Ok(())
    }
    pub fn reaches(&self,full:Area,halo:u32)->bool{
        let [x0,y0]=self.area.lo;
        let [x1,y1]=self.area.hi;
        let left=if x0>full.lo[0]{halo}else{0} as usize;
        let top=if y0>full.lo[1]{halo}else{0} as usize;
        let right=self.cols.saturating_sub(if x1<full.hi[0]{halo}else{0} as usize);
        let bottom=self.rows.saturating_sub(if y1<full.hi[1]{halo}else{0} as usize);
        self.cells.chunks_exact(self.cols).enumerate().any(|(y,row)|{
            if y<top||y>=bottom{return row.iter().any(|c|c.state==Tag::Chosen);}
            row[..left.min(self.cols)].iter().chain(&row[right..]).any(|c|c.state==Tag::Chosen)
        })
    }
    pub fn finish(mut self,req:&Request,w:&Work<'_>)->Result<Selection>{
        let o=&req.options;
        for i in 0..self.cells.len(){
            if i.is_multiple_of(65536){w.checkpoint()?;}
            let cell=self.cells[i];
            let mut a=if cell.state==Tag::Chosen{FULL}else{0};
            if o.aa&&cell.state==Tag::Wall&&cell.alpha!=0&&cell.score>0&&cell.score<FULL{
                let mut edge=false;
                let mut peak=cell.score;
                for dst in self.neighbors(i,false){
                    edge|=self.cells[dst].state==Tag::Chosen;
                    peak=peak.max(self.cells[dst].score);
                }
                if edge&&peak>cell.score.saturating_add(771){
                    a=((u32::from(peak-cell.score)*65535+u32::from(peak)/2)/u32::from(peak))as u16;
                }
            }
            self.cells[i].alpha=a;
        }
        if o.expand==Expand::Line&&o.scale>0{self.extend(o.scale as usize,w)?;}
        let [left,top]=self.area.lo;
        let [right,bottom]=self.area.hi;
        let mut mask=Selection::new(req.size,0);
        for ty in top/EDGE..bottom.div_ceil(EDGE){
            for tx in left/EDGE..right.div_ceil(EDGE){
                w.checkpoint()?;
                let x=left.max(tx*EDGE);
                let width=(right.min((tx+1)*EDGE)-x)as usize;
                let mut page=None;
                for y in top.max(ty*EDGE)..bottom.min((ty+1)*EDGE){
                    let i=(y-top)as usize*self.cols+(x-left)as usize;
                    let row=&self.cells[i..i+width];
                    if !row.iter().any(|c|c.alpha!=0){continue;}
                    let dst=page.get_or_insert_with(||vec![0;PIXELS]);
                    for (val,c) in dst[tiles::offset(x,y)..].iter_mut().zip(row){*val=c.alpha;}
                }
                if let Some(page)=page{
                    if mask.bytes().saturating_add(sel::PAGE_BYTES+96)>w.remaining(){return Err(LIMIT.into());}
                    mask.set_page([tx,ty],page)?;
                }
            }
        }
        Ok(mask)
    }
}
