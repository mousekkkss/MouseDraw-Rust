use super::*;
use mousedraw_canvas::{rgba16,rgba8,blend,Blend,Color};

#[derive(Clone,PartialEq)]
pub(in crate::filters) struct Guide{
    pub grid:bool,pub grid_step:u32,pub line:[u8;3],
    pub freeze:bool,pub tint:[u8;3],pub strength:f32,
    pub backdrop:bool,pub reference:Option<u64>,pub above:bool,pub opacity:f32,
}
impl Default for Guide{
    fn default()->Self{Self{grid:false,grid_step:32,line:[20,21,27],
        freeze:true,tint:[241,65,89],strength:0.45,backdrop:false,reference:None,above:false,opacity:0.52}}
}
fn over(a:Color,b:[u8;3],fraction:f32)->Color{
    blend(a,rgba16([b[0],b[1],b[2],255]),(fraction*65535.).round()as u16,Blend::Normal)
}
// A line in the source lattice can traverse several source pixels per
// output pixel in a pinch. Estimate its screen-space footprint from the
// two preceding samples, without another displacement-field lookup.
#[inline]
fn footprint(scale:[f64;2],left:[f64;2],above:[f64;2],here:[f64;2])->[f64;2]{
    if left==here&&above==here{return scale;}
    let norm=|x:f64,y:f64,base:f64|(x*x+y*y).sqrt().max(base*0.25);
    [norm(scale[0]+here[0]-left[0],here[0]-above[0],scale[0]),
     norm(here[1]-left[1],scale[1]+here[1]-above[1],scale[1])]
}
#[inline]
fn line_alpha(value:f64,pitch:f64,step:f64)->f64{
    let distance=(value-(value/pitch).round()*pitch).abs();
    if distance>=step{return 0.;}
    // Below three preview pixels per cell adjacent lines begin to merge.
    let fade=((pitch/step-1.5)/1.5).clamp(0.,1.);
    (1.-distance/step)*fade
}
impl Guide{
    pub(super) fn active(&self)->bool{self.grid||self.freeze||self.backdrop}
    pub(in crate::filters) fn paint(&self,step:&Step,doc:&Document,image:&mut fx::Proof,ctx:&mousedraw_workset::Context)->Result<(),String>{
        let Op::Liquify(m)=&step.op else{return Ok(())};
        let Some(g)=m.grid()else{return Ok(())};
        if !self.backdrop&&!self.grid&&(!self.freeze||!g.protected()){return Ok(())}
        let backdrop=if self.backdrop{
            let id=self.reference.unwrap_or(doc.active);
            let range=if self.reference.is_none(){fx::retouch::Range::All}else{fx::retouch::Range::Current};
            let source=fx::retouch::Reference::from_doc(doc,id,false,range,false)?;
            Some(fx::retouch::Sampler::new(source,fx::retouch::Map::default(),false)?.sparse())
        }else{None};
        let mut backdrop=backdrop;
        let [w,h]=image.size;
        let [width,height]=doc.dimensions().map(f64::from);
        let scale=[width/w as f64,height/h as f64];
        let pitch=(self.grid_step.max(1)as f64).max(3.*scale[0].max(scale[1]));
        // A single row, at most 24 KiB for a 1536-wide proof.
        let mut previous=if self.grid&&g.active(){vec![[0.;2];w as usize]}else{vec![]};
        let opacity=(self.opacity*65535.).round()as u16;
        for y in 0..h{
            ctx.checkpoint()?;
            let mut left=[0.;2];
            for x in 0..w{
                let i=(y*w+x)as usize;
                let u=(x as f64+0.5)/w as f64;let v=(y as f64+0.5)/h as f64;
                let [dx,dy,f]=g.sample([u,v]);
                let mut p=rgba16(image.after[i]);
                if let Some(ref mut r)=backdrop{
                    let mut reference=r.get(u*width-0.5,v*height-0.5);
                    p=if self.above{blend(p,reference,opacity,Blend::Normal)}else{
                        reference[3]=mousedraw_canvas::mul(reference[3],opacity);blend(reference,p,65535,Blend::Normal)
                    };
                }
                if self.freeze&&f>0.{p=over(p,self.tint,self.strength*f as f32);}
                if self.grid{
                    let step=if let Some(above)=previous.get_mut(x as usize){
                        let offset=[dx*width,dy*height];
                        let step=footprint(scale,if x==0{offset}else{left},if y==0{offset}else{*above},offset);
                        *above=offset;left=offset;
                        step
                    }else{scale};
                    let alpha=line_alpha((u+dx)*width,pitch,step[0]).max(line_alpha((v+dy)*height,pitch,step[1]));
                    if alpha>0.{p=over(p,self.line,alpha as f32*0.86);}
                }
                image.after[i]=rgba8(p);
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests{
    use super::*;
    #[test]
    fn pinched_and_rotated_grid_lines_cover_both_sides_of_a_subpixel_crossing(){
        let s=[1.,1.];
        assert_eq!(footprint(s,[3.,-2.],[3.,-2.],[3.,-2.]),s);
        let dx=footprint(s,[0.,0.],[3.,0.],[3.,0.]);
        assert_eq!(dx,[4.,1.]);
        assert_eq!(line_alpha(30.,32.,dx[0])+line_alpha(34.,32.,dx[0]),1.);
        let rotated=footprint(s,[1.,-4.],[-4.,1.],[0.,0.]);
        assert_eq!(rotated,[4.,4.]);
        assert_eq!(line_alpha(32.,32.,24.),0.);
        assert!(line_alpha(32.,32.,12.)<line_alpha(32.,32.,8.));
    }
    #[test]
    fn moving_the_grid_only_affects_the_after_proof(){
        let size=[90,63];
        let doc=Document::new(size[0],size[1],mousedraw_canvas::Depth::Sixteen).unwrap();
        let ctx=mousedraw_workset::Context::standalone();
        let mut grid=Grid::blank(size,true).unwrap();
        let from=Point{xy:[28.,23.],pressure:0.9};
        let to=Point{xy:[45.,39.],pressure:1.};
        let op=Operation::Brush(Tool::Warp,Brush{size:33.,..Default::default()},vec![Motion{from,to,seconds:0.1,reverse:false}],None);
        grid.apply(size,op,&ctx).unwrap();
        let step=Step::new(Op::Liquify(Arc::new(Liquify::new(grid))),None);
        let original=vec![[255;4];90*63];
        let mut proof=fx::Proof{size,before:original.clone(),after:original.clone()};
        let guide=Guide{grid:true,grid_step:16,..Default::default()};
        guide.paint(&step,&doc,&mut proof,&ctx).unwrap();
        assert_ne!(proof.after,original);
        assert_eq!(proof.before,original);
        assert!(doc.active_layer().pixels.is_empty());
    }
}
