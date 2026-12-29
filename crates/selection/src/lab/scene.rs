use super::*;
use std::{cmp::Reverse,collections::{BinaryHeap,VecDeque}};

pub fn pick_object(d:&Document,p:Coord,opt:Match,w:Work<'_>)->Result<Selection>{
    let source=Reader::new(d,opt.source)?;
    if p[0]>=d.width||p[1]>=d.height||source.sample(p)[3]==0{return Err("请点按可见对象".into());}
    let coverage=extract(d,Input::new(opt.source,Component::Alpha),false,w)?;
    let object=connected(&coverage,&[p],None,opt.diagonal,w.reserve(coverage.bytes())?)?;
    let bounds=object.bounds();
    if bounds.is_some_and(|b|b!=[0,0,d.width,d.height]){return Ok(object);}
    drop(object);drop(coverage);
    wand(d,&[p],Match{contiguous:true,..opt},w)
}
fn edge_samples(size:Coord,scope:Option<&Selection>)->Vec<Coord>{
    let [width,height]=size;
    let mut seeds=Vec::new();
    let stride=width.max(height).div_ceil(512);
    if let Some(mask)=scope{
        let Some([x0,y0,x1,y1])=mask.bounds()else{return seeds;};
        let stride=(x1-x0).max(y1-y0).div_ceil(512) as usize;
        for y in (y0..y1).step_by(stride){
            if let Some(x)=(x0..x1).find(|&x|mask.value(x,y)>0){seeds.push([x,y]);}
            if let Some(x)=(x0..x1).rev().find(|&x|mask.value(x,y)>0){seeds.push([x,y]);}
        }
        for x in (x0..x1).step_by(stride){
            if let Some(y)=(y0..y1).find(|&y|mask.value(x,y)>0){seeds.push([x,y]);}
            if let Some(y)=(y0..y1).rev().find(|&y|mask.value(x,y)>0){seeds.push([x,y]);}
        }
    }else{
        for x in (0..width).step_by(stride as usize){seeds.push([x,0]);seeds.push([x,height-1]);}
        for y in (0..height).step_by(stride as usize){seeds.push([0,y]);seeds.push([width-1,y]);}
    }
    seeds
}
pub fn enclosed(d:&Document,source:Source,scope:Option<&Selection>,tolerance:f32,force_color:bool,w:Work<'_>)->Result<Selection>{
    if scope.is_some_and(|m|m.size()!=d.dimensions()){return Err(INVALID.into());}
    let read=Reader::new(d,source)?;
    let seeds=edge_samples(d.dimensions(),scope);
    if seeds.is_empty(){return Err("框选范围为空".into());}
    let mut colors:Vec<_>=seeds.iter().map(|&p|read.sample(p)).collect();
    let n=colors.len()/2;
    let median:Color=std::array::from_fn(|i|colors.select_nth_unstable_by_key(n,|v|v[i]).1[i]);
    let mut foreground=extract(d,Input::new(source,Component::Alpha),false,w)?;
    if let Some(domain)=scope{foreground=combine(Some(&foreground),domain,Mode::Intersect,w.reserve(foreground.bytes())?)?;}
    if !force_color&&median[3]<16384{return Ok(foreground);}
    let extra=w.reserve(foreground.bytes())?;
    let opt=Match{source,tolerance,antialias:true,..Default::default()};
    let mut background=color_range(d,&[median],opt,extra)?;
    if let Some(domain)=scope{background=combine(Some(&background),domain,Mode::Intersect,extra.reserve(background.bytes())?)?;}
    let connected=connected(&background,&seeds,None,false,extra.reserve(background.bytes())?)?;
    drop(background);
    combine(Some(&foreground),&connected,Mode::Subtract,extra.reserve(connected.bytes())?)
}
struct Scene{
    columns:usize,rows:usize,scale:u32,
    colors:Vec<Color>,space:Vec<[f32;3]>,seeds:Vec<i8>,
}
impl Scene{
    fn read(d:&Document,o:&Analysis,w:Work<'_>)->Result<Self>{
        let reader=Reader::new(d,o.source)?;
        let scale=d.width.max(d.height).div_ceil(640);
        let columns=d.width.div_ceil(scale) as usize;
        let rows=d.height.div_ceil(scale) as usize;
        let pixels=columns*rows;
        w.reserve(pixels*96+tiles::BYTES)?;
        let mut colors=vec![reader.base();pixels];
        let mut space=Vec::with_capacity(pixels);
        if scale<=4{
            for key in reader.keys(w)?{
                w.check()?;
                let tile=reader.tile(key);
                let [width,height]=d.tile_size(key);
                let (x0,y0)=(key[0]*EDGE,key[1]*EDGE);
                for yy in y0..y0+height{
                    if yy%scale!=scale/2&&yy+1!=d.height{continue;}
                    for xx in x0..x0+width{
                        if xx%scale!=scale/2&&xx+1!=d.width{continue;}
                        colors[(yy/scale) as usize*columns+(xx/scale) as usize]=tile[tiles::offset(xx,yy)];
                    }
                }
            }
        }else{
            for y in 0..rows{
                w.check()?;
                for x in 0..columns{
                    let i=(x as u32*scale+scale/2).min(d.width-1);
                    let j=(y as u32*scale+scale/2).min(d.height-1);
                    colors[y*columns+x]=reader.sample([i,j]);
                }
            }
        }
        for &p in &colors{space.push(range::lab(p));}
        let mut seeds=vec![0;pixels];
        for op in &o.strokes{
            if !matches!(op.pen,Pen::Foreground|Pen::Background){continue;}
            let r=(op.diameter/scale as f32*0.5).max(1.);
            for (i,&p) in op.points.iter().enumerate(){
                if i%128==0{w.check()?;}
                let cx=p[0]/scale as f32;let cy=p[1]/scale as f32;
                for y in (cy-r) as usize..((cy+r+1.) as usize).min(rows){
                    for x in (cx-r) as usize..((cx+r+1.) as usize).min(columns){
                        if (x as f32+0.5-cx).hypot(y as f32+0.5-cy)<=r{
                            seeds[y*columns+x]=if op.pen==Pen::Foreground{1}else{-1};
                        }
                    }
                }
            }
        }
        Ok(Self{columns,rows,scale,colors,space,seeds})
    }
    fn sample(&self,field:&[f32],x:u32,y:u32)->f32{
        if self.scale==1{return field[y as usize*self.columns+x as usize];}
        let a=((x as f32+0.5)/self.scale as f32-0.5).max(0.);
        let b=((y as f32+0.5)/self.scale as f32-0.5).max(0.);
        let x0=(a as usize).min(self.columns-1);let y0=(b as usize).min(self.rows-1);
        let x1=(x0+1).min(self.columns-1);let y1=(y0+1).min(self.rows-1);
        let fx=a.fract();let fy=b.fract();
        let row=|i|field[i*self.columns+x0]*(1.-fx)+field[i*self.columns+x1]*fx;
        row(y0)*(1.-fy)+row(y1)*fy
    }
    fn neighbors(&self,i:usize)->impl Iterator<Item=usize>{
        let x=i%self.columns;
        [(x>0).then_some(i.wrapping_sub(1)),(x+1<self.columns).then_some(i+1),
            (i>=self.columns).then_some(i.wrapping_sub(self.columns)),(i+self.columns<self.colors.len()).then_some(i+self.columns)]
            .into_iter().flatten()
    }
    fn geodesic(&self,start:impl Fn(usize)->bool,w:Work<'_>)->Result<Vec<u32>>{
        let mut cost=vec![u32::MAX;self.colors.len()];
        let mut heap=BinaryHeap::new();
        for (i,v) in cost.iter_mut().enumerate(){if start(i){*v=0;heap.push(Reverse((0u32,i)));}}
        let mut runs=0;
        while let Some(Reverse((score,index)))=heap.pop(){
            if score!=cost[index]{continue;}
            runs+=1;if runs%4096==0{w.check()?;}
            for other in self.neighbors(index){
                let delta=range::diff(self.space[index],self.space[other]);
                let alpha=self.colors[index][3].abs_diff(self.colors[other][3]) as f32/512.;
                let barrier=delta*delta+alpha*alpha;
                let next=score.saturating_add(1+(barrier*1.5).min(100_000.) as u32);
                if next<cost[other]{cost[other]=next;heap.push(Reverse((next,other)));}
            }
        }
        Ok(cost)
    }
    fn subject(&self,o:&Analysis,w:Work<'_>)->Result<Vec<f32>>{
        let n=self.colors.len();
        let outer=|i:usize|i<self.columns||i+self.columns>=n||i.is_multiple_of(self.columns)||i%self.columns+1==self.columns;
        let background=self.geodesic(|i|self.seeds[i]<0||self.seeds[i]==0&&(outer(i)||self.colors[i][3]==0),w)?;
        let center=|i:usize|{
            let x=(i%self.columns) as f32+0.5;let y=(i/self.columns) as f32+0.5;
            ((x/self.columns as f32-0.5).hypot(y/self.rows as f32-0.5)*std::f32::consts::SQRT_2).min(1.)
        };
        let manually=self.seeds.contains(&1);
        let confidence=|i:usize|{
            let d=background[i] as f32;
            let spatial=center(i);
            d*(1.-o.center*spatial*0.9)
        };
        let peak=(0..n).filter(|&i|self.colors[i][3]!=0).map(confidence).fold(0.,f32::max);
        let non_uniform=self.space.iter().any(|&p|range::diff(p,self.space[0])>1.5);
        if (!non_uniform||peak==0.)&&!manually{return Ok(vec![0.;n]);}
        let foreground=self.geodesic(|i|self.seeds[i]>0||!manually&&self.colors[i][3]!=0&&self.seeds[i]==0&&confidence(i)>=peak*0.81,w)?;
        let mut score=Vec::with_capacity(n);
        for i in 0..n{
            let fg=foreground[i] as f32;
            let bg=background[i] as f32;
            let odds=bg/(fg+bg).max(1.);
            let cutoff=0.5+(0.5-o.subject)*0.73+o.center*(center(i)-0.33)*0.16;
            score.push(match self.seeds[i]{
                1=>1.,-1=>0.,_=>smooth(cutoff-0.12,cutoff+0.12,odds)
            });
        }
        Ok(score)
    }
    fn sky(&self,o:&Analysis)->Vec<f32>{
        let mut confidence=vec![0.;self.colors.len()];
        let mut visited=vec![false;self.colors.len()];
        let mut q=VecDeque::new();
        for (i,c) in self.colors.iter().enumerate(){
            if c[3]==0||self.seeds[i]<0{continue;}
            let y=(i/self.columns) as f32/self.rows as f32;
            let [r,g,b]=[c[0],c[1],c[2]].map(|z|z as f32/65535.);
            let blue=smooth(0.005,0.13,b-r)*smooth(-0.07,0.08,b-g)*smooth(0.14,0.5,b);
            let cloud=smooth(0.52,0.91,r.min(g).min(b))*smooth(0.23,0.05,r.max(b)-r.min(b));
            let sunset=if o.twilight{smooth(0.02,0.29,r-b)*smooth(0.12,0.5,g)}else{0.};
            let limit=smooth(o.horizon+0.05,(o.horizon-0.11).max(0.),y);
            let p=(blue.max(cloud*0.88).max(sunset)*limit-0.5+o.sky).clamp(0.,1.);
            confidence[i]=if self.seeds[i]>0{1.}else{smooth(0.2,0.72,p)};
            if (i<self.columns&&confidence[i]>0.3)||self.seeds[i]>0{q.push_back(i);visited[i]=true;}
        }
        while let Some(index)=q.pop_front(){
            for n in self.neighbors(index){
                if !visited[n]&&confidence[n]>0.02{visited[n]=true;q.push_back(n);}
            }
        }
        for (i,v) in confidence.iter_mut().enumerate(){if !visited[i]{*v=0.;}}
        confidence
    }
    fn focus(&self,o:&Analysis)->Vec<f32>{
        let (w,h)=(self.columns,self.rows);
        let mut gradient=vec![0.;self.space.len()];
        let mut nonzero=Vec::new();
        for y in 1..h.saturating_sub(1){for x in 1..w.saturating_sub(1){
            let i=y*w+x;
            if self.colors[i][3]==0{continue;}
            let mean=(self.space[i-1][0]+self.space[i+1][0]+self.space[i-w][0]+self.space[i+w][0])*0.25;
            let energy=(self.space[i][0]-mean).abs();
            gradient[i]=energy;if energy>0.01{nonzero.push(energy);}
        }}
        if nonzero.is_empty(){return gradient;}
        nonzero.sort_unstable_by(f32::total_cmp);
        let noise=if o.auto_noise{(nonzero[nonzero.len()/5]*0.55).min(3.5)}else{o.noise*15.};
        let mut sums=vec![0f64;(w+1)*(h+1)];
        for y in 0..h{
            let mut row=0.;
            for x in 0..w{
                row+=f64::from((gradient[y*w+x]-noise).clamp(0.,50.));
                sums[(y+1)*(w+1)+x+1]=row+sums[y*(w+1)+x+1];
            }
        }
        let radius=(w.min(h)/75).clamp(2,10);
        let value=|x,y|sums[y*(w+1)+x];
        for y in 0..h{for x in 0..w{
            let (l,t)=(x.saturating_sub(radius),y.saturating_sub(radius));
            let (r,b)=((x+radius+1).min(w),(y+radius+1).min(h));
            gradient[y*w+x]=((value(r,b)-value(l,b)-value(r,t)+value(l,t))/((r-l)*(b-t)) as f64) as f32;
        }}
        let mut rank=gradient.clone();rank.sort_unstable_by(f32::total_cmp);
        let threshold=if o.auto_focus{(rank[rank.len()*4/5]*0.75).max(rank.last().copied().unwrap_or_default()*0.08).max(0.04)}else{(1.-o.focus).powi(3)*18.+0.03};
        for v in &mut gradient{*v=if o.soft{smooth(threshold*0.35,threshold*1.45,*v)}else if *v>threshold{1.}else{0.};}
        gradient
    }
}
pub(super) fn field(d:&Document,o:&Analysis,w:Work<'_>)->Result<Selection>{
    let scene=Scene::read(d,o,w)?;
    if o.kind==Kind::Subject&&o.prefer_alpha&&!scene.seeds.iter().any(|v|*v!=0)
        &&scene.colors.iter().any(|c|c[3]==0)&&scene.colors.iter().any(|c|c[3]!=0){
        drop(scene);return extract(d,Input::new(o.source,Component::Alpha),false,w);
    }
    let local=w.reserve(scene.colors.len()*32+tiles::BYTES)?;
    let field=match o.kind{Kind::Focus=>scene.focus(o),Kind::Sky=>scene.sky(o),_=>scene.subject(o,w)?};
    let reader=Reader::new(d,o.source)?;
    let mut m=Selection::new(d.dimensions(),0);
    let mut page=|key:Coord|{
        w.check()?;
        let pixels=reader.tile(key);
        let mut values=vec![0;PIXELS];
        let [width,height]=d.tile_size(key);
        for y in 0..height{for x in 0..width{
            let i=tiles::offset(x,y);
            if pixels[i][3]>0{
                let score=scene.sample(&field,key[0]*EDGE+x,key[1]*EDGE+y);
                values[i]=mul(pixels[i][3],coverage(score));
            }
        }}
        local.write(&mut m,key,values)
    };
    if reader.base()[3]==0{for key in reader.keys(local)?{page(key)?;}}
    else{for y in 0..d.height.div_ceil(EDGE){for x in 0..d.width.div_ceil(EDGE){page([x,y])?;}}}
    Ok(m)
}
