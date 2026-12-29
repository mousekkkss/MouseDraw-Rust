use super::*;
use region::Tag;

/// Connectivity is computed on the sampled rectangle, including a guard band
/// around each gesture. Never treat a cut through the middle of a tile as a wall.
impl Grid{
    pub(super) fn neighbors(&self,i:usize,diagonal:bool)->impl Iterator<Item=usize>+use<>{
        let col=i%self.cols;
        let left=col>0;
        let right=col+1<self.cols;
        let up=i>=self.cols;
        let down=i+self.cols<self.cells.len();
        let above=i.wrapping_sub(self.cols);
        let below=i+self.cols;
        [
            left.then_some(i.wrapping_sub(1)),right.then_some(i+1),up.then_some(above),down.then_some(below),
            (diagonal&&up&&left).then_some(above.wrapping_sub(1)),(diagonal&&up&&right).then_some(above.wrapping_add(1)),
            (diagonal&&down&&left).then_some(below-1),(diagonal&&down&&right).then_some(below+1),
        ].into_iter().flatten()
    }
    fn boundary(&self,i:usize)->bool{
        let x=i%self.cols;
        x==0||x==self.cols-1||i<self.cols||i+self.cols>=self.cells.len()
    }
    fn flood(&mut self,start:usize,tag:Tag,diagonal:bool,w:&Work<'_>)->Result<()>{
        let from=self.cells[start].state;
        self.queue.clear();self.queue.push(start as u32);
        self.cells[start].state=tag;
        let mut cursor=0;
        while cursor<self.queue.len(){
            if cursor.is_multiple_of(32768){w.checkpoint()?;}
            let i=self.queue[cursor] as usize;
            cursor+=1;
            for j in self.neighbors(i,diagonal){
                if self.cells[j].state==from{
                    self.cells[j].state=tag;
                    self.queue.push(j as u32);
                }
            }
        }
        Ok(())
    }
    fn bridge(&mut self,start:usize,stride:usize,len:usize,limit:usize){
        if limit==0||len<3{return;}
        let mut previous:Option<usize>=None;
        for k in 0..len{
            let i=start+k*stride;
            if self.cells[i].state!=Tag::Wall{continue;}
            if let Some(last)=previous&&k-last<=limit+1{
                for x in last+1..k{self.cells[start+x*stride].state=Tag::Bridge;}
            }
            previous=Some(k);
        }
    }
    fn bridge_runs(&mut self,gap:usize,w:&Work<'_>)->Result<()>{
        let (width,height)=(self.cols,self.rows);
        let diag=(gap as f32*std::f32::consts::FRAC_1_SQRT_2).floor() as usize;
        for x in 0..width{
            if x.is_multiple_of(64){w.checkpoint()?;}
            self.bridge(x,width,height,gap);
            self.bridge(x,width+1,(width-x).min(height),diag);
            self.bridge(x,width-1,(x+1).min(height),diag);
        }
        for y in 0..height{
            if y.is_multiple_of(64){w.checkpoint()?;}
            self.bridge(y*width,1,width,gap);
            if y!=0{
                self.bridge(y*width,width+1,width.min(height-y),diag);
                self.bridge((y+1)*width-1,width-1,width.min(height-y),diag);
            }
        }
        Ok(())
    }
    fn recover_narrow(&mut self,o:&Options,w:&Work<'_>)->Result<()>{
        for start in 0..self.cells.len(){
            if start.is_multiple_of(65536){w.checkpoint()?;}
            if self.cells[start].state!=Tag::Bridge{continue;}
            self.flood(start,Tag::Checking,false,w)?;
            let mut leaks=false;
            let mut painted=o.enclosed();
            for &k in &self.queue{
                let i=k as usize;
                painted|=self.cells[i].seed;
                leaks|=o.enclosed()&&!o.border&&self.boundary(i);
                for j in self.neighbors(i,false){
                    let tag=self.cells[j].state;
                    painted|=tag==Tag::Chosen;
                    leaks|=matches!(tag,Tag::Open|Tag::Outside|Tag::Veto);
                }
                if leaks{break;}
            }
            let kind=if painted&&!leaks{Tag::Chosen}else{Tag::Closed};
            for &k in &self.queue{self.cells[k as usize].state=kind;}
        }
        Ok(())
    }
    fn inside_outline(&mut self,w:&Work<'_>)->Result<()>{
        for c in &mut self.cells{if c.state!=Tag::Chosen{c.state=Tag::Open;}}
        for i in 0..self.cells.len(){
            if i.is_multiple_of(65536){w.checkpoint()?;}
            if self.boundary(i)&&self.cells[i].state==Tag::Open{self.flood(i,Tag::Outside,false,w)?;}
        }
        for c in &mut self.cells{if c.state==Tag::Open&&c.alpha>0{c.state=Tag::Chosen;}}
        Ok(())
    }
    pub fn resolve(&mut self,req:&Request,w:&Work<'_>)->Result<()>{
        let o=&req.options;
        let bridge=o.gaps()&&o.gap>0;
        if bridge{self.bridge_runs(o.gap as usize,w)?;}
        for c in &mut self.cells{if c.alpha==0&&c.state!=Tag::Wall{c.state=Tag::Veto;}}
        let enclosed=o.enclosed();
        for i in 0..self.cells.len(){
            if i.is_multiple_of(32768){w.checkpoint()?;}
            if self.cells[i].state!=Tag::Open{continue;}
            if enclosed{
                if !o.border&&self.boundary(i)||self.neighbors(i,o.diagonal).any(|j|self.cells[j].state==Tag::Veto){
                    self.flood(i,Tag::Outside,o.diagonal,w)?;
                }
            }else if o.mode==Mode::Point&&o.contiguous{
                if self.cells[i].seed{self.flood(i,Tag::Chosen,o.diagonal,w)?;}
            }else{self.cells[i].state=Tag::Chosen;}
        }
        if enclosed{for c in &mut self.cells{if c.state==Tag::Open{c.state=Tag::Chosen;}}}
        if bridge&&o.narrow{self.recover_narrow(o,w)?;}
        if enclosed&&o.target==Target::Silhouette{self.inside_outline(w)?;}
        Ok(())
    }
    /// Advance at most one layer of neighbours per pass. A stroke's maximum
    /// opacity or darkness is a stopping point, including across tile borders.
    pub(super) fn extend(&mut self,radius:usize,w:&Work<'_>)->Result<()>{
        self.queue.clear();
        for i in 0..self.cells.len(){
            if i.is_multiple_of(32768){w.checkpoint()?;}
            if self.cells[i].alpha==FULL&&self.neighbors(i,false).any(|j|self.cells[j].alpha<FULL){
                self.queue.push(i as u32);
            }
        }
        let mut start=0;
        for _ in 0..radius{
            let end=self.queue.len();
            if start==end{break;}
            for cursor in start..end{
                if cursor.is_multiple_of(16384){w.checkpoint()?;}
                let i=self.queue[cursor] as usize;
                let strength=self.cells[i].strength;
                if strength>=FULL-257{continue;}
                for j in self.neighbors(i,false){
                    let next=&mut self.cells[j];
                    if next.alpha==FULL||matches!(next.state,Tag::Bridge|Tag::Closed)||next.strength.saturating_add(514)<strength{continue;}
                    next.alpha=FULL;
                    if next.strength<FULL-257{self.queue.push(j as u32);}
                }
            }
            start=end;
        }
        Ok(())
    }
}
