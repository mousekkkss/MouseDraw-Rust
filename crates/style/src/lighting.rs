//! Separable smoothing of a local height field followed by central
//! differences. Absolute coordinates keep fabric and grain fixed on pan.
use super::*;
impl Pass{
    pub(super) fn bevel(&self,d:&Field,r:Rect,frame:Rect,strip:BandSize,dots:&mut[Dot]){
        let p=&self.p;
        let band=p.bevel==Bevel::Stroke&&p.smooth_normals;
        if band&&strip.inner==0.&&strip.outer==0.{return}
        let width=p.size.max(0.5);
        let mut relief=Field{pitch:d.pitch,height:d.height,data:vec![0.;d.data.len()],origin:d.origin,pad:d.pad};
        let global=|i:usize|(d.origin[0]+(i%d.pitch)as i32,d.origin[1]+(i/d.pitch)as i32);
        let rough=|i:usize|{let (x,y)=global(i);(noise(x,y)-0.5)*p.texture*0.24};
        let within=|depth:f64|(strip.inner-depth).min(strip.outer+depth);
        for (i,h)in relief.data.iter_mut().enumerate(){
            let depth=d.data[i]as f64;
            let t=depth/width;
            let mut z=unit(match p.bevel{
                Bevel::Inner=>t,Bevel::Outer=>1.+t,Bevel::Emboss=>(1.+t)*0.5,Bevel::Pillow=>t.abs(),
                Bevel::Stroke=>if band{within(depth)/width}else{1.-t.abs()},
            });
            if p.technique==Technique::Smooth{z=z*z*(3.-2.*z);}
            if p.shape_enabled{z=self.shape.at(z*0.5/p.range);}
            if !p.smooth_normals&&p.texture>0.{z+=rough(i);}
            *h=z as f32;
        }
        if p.smooth_normals&&p.technique==Technique::Smooth{
            relief.soften((0.3*width).clamp(1.,3.));
        }
        let cloth=p.relief&&p.swatch.is_some();
        if cloth||p.texture>0.&&p.smooth_normals{
            let strength=if p.texture_invert{-0.24}else{0.24}*p.texture_depth;
            for (i,h)in relief.data.iter_mut().enumerate(){
                if cloth{
                    let (x,y)=global(i);
                    let pixel=self.paint.pattern(p,x as f64+0.5,y as f64+0.5,frame,p.density);
                    *h+=(strength*norm(pixel[3])*(luma(pixel)/MAX-0.5))as f32;
                }
                if p.texture>0.&&p.smooth_normals{*h+=rough(i)as f32;}
            }
        }
        let extra=if p.technique==Technique::Soft{(width*0.2).min(5.)}else{0.};
        relief.soften(p.soften+extra);
        let scale=p.depth*width*(if p.invert{-0.5}else{0.5});
        let (z,horizontal)=self.altitude.sin_cos();
        let (s,c)=self.angle.sin_cos();
        let (lx,ly)=(c*horizontal,-s*horizontal);
        let h=&relief.data;
        for (i,dot) in dots.iter_mut().enumerate(){
            let k=d.index(i%r.width as usize,i/r.width as usize);
            let depth=d.data[k]as f64;
            let coverage=if band{unit(within(depth)+0.5)}else{1.};
            if coverage<=0.||!band&&depth.abs()>width+p.soften+6.&&p.texture==0.&&!cloth{continue}
            let dx=(h[k-1]-h[k+1])as f64*scale;
            let dy=(h[k-d.pitch]-h[k+d.pitch])as f64*scale;
            let intensity=(lx*dx+ly*dy+z)/(1.+dx*dx+dy*dy).sqrt()-z;
            if intensity.abs()<0.001{continue}
            dot.light=intensity>0.;
            let (ink,amount,norm)=if dot.light{(self.paint.secondary,p.highlight,(1.-z).max(0.03))}
                else{(self.paint.primary,p.opacity,1.+z*0.5)};
            dot.ink=ink;
            let opacity=alpha(coverage*amount*self.level.at(intensity.abs()/norm));
            if p.bevel!=Bevel::Outer{dot.inside=opacity;}
            if p.bevel!=Bevel::Inner&&(band||depth.abs()<=width+p.soften+1.){dot.outside=opacity;}
        }
    }
}
