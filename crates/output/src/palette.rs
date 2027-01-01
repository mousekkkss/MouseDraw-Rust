//! A joint RGB/alpha palette. Fully transparent pixels own one entry and
//! never contribute their hidden colors to quantization or error diffusion.
use super::*;
use std::{borrow::Cow,collections::BTreeMap};

#[cfg(test)]
mod checks;

#[derive(Clone,Copy)]
struct Sample{pixel:[u8;4],count:u64}
type Group=Vec<Sample>;
fn bounds(group:&Group)->(u64,usize){
    let (mut lo,mut hi)=([255;4],[0;4]);
    let mut n=0;
    for s in group{
        n+=s.count;
        for i in 0..4{lo[i]=lo[i].min(s.pixel[i]);hi[i]=hi[i].max(s.pixel[i]);}
    }
    (0..4).map(|i|(u64::from(hi[i]-lo[i]).pow(2)*n,i)).max().unwrap_or_default()
}
fn average(group:Group)->[u8;4]{
    let mut sum=[0u64;4];
    let mut n=0;
    for s in group{
        n+=s.count;
        for (i,v) in sum.iter_mut().enumerate(){*v+=u64::from(s.pixel[i])*s.count;}
    }
    sum.map(|v|((v+n/2)/n.max(1)) as u8)
}
fn key(p:[u8;4])->usize{
    let [r,g,b,a]=p.map(usize::from);
    (r>>3)|((g>>3)<<5)|((b>>3)<<10)|((a>>5)<<15)
}
fn reduce(samples:Group,size:usize,ctx:&Context)->Result<Vec<[u8;4]>>{
    if samples.is_empty(){return Ok(vec![]);}
    let mut groups=vec![(bounds(&samples),samples)];
    while groups.len()<size{
        if groups.len()%8==0{ctx.checkpoint()?;}
        let Some((index,item))=groups.iter().enumerate().max_by_key(|(_,g)|g.0.0)else{break;};
        if item.0.0==0{break;}
        let ((_,axis),mut group)=groups.swap_remove(index);
        group.sort_unstable_by_key(|s|s.pixel[axis]);
        let half=group.iter().map(|s|s.count).sum::<u64>()/2;
        let mut running=0;
        let split=group.iter().position(|s|{running+=s.count;running>=half}).unwrap_or(0)+1;
        let right=group.split_off(split.min(group.len()-1));
        groups.push((bounds(&group),group));
        groups.push((bounds(&right),right));
    }
    Ok(groups.into_iter().map(|(_,g)|average(g)).collect())
}
fn quantize(pixels:&[[u8;4]],width:usize,dither:bool,ctx:&Context)->Result<(Vec<[u8;4]>,Vec<u8>)>{
    let mut clear=false;
    let mut histogram=BTreeMap::<[u8;4],u64>::new();
    let step=(pixels.len()/262144).max(1);
    let mut exact=true;
    for (i,&p) in pixels.iter().enumerate(){
        if i%65536==0{ctx.checkpoint()?;}
        if p[3]==0{clear=true;continue;}
        if !exact&&i%step!=0{continue;}
        if exact&&histogram.len()>256{exact=false;}
        let code=if exact{p}else{[p[0]&248,p[1]&248,p[2]&248,(p[3]&224)+31]};
        *histogram.entry(code).or_default()+=1;
    }
    let mut colors=Vec::with_capacity(256);
    if clear{colors.push([0;4]);}
    let samples=histogram.into_iter().map(|(pixel,count)|Sample{pixel,count}).collect();
    colors.extend(reduce(samples,256-colors.len(),ctx)?);
    if colors.len()<2{colors.push([0,0,0,255]);}
    let count=usize::from(clear);
    let mut lut=vec![u16::MAX;1<<18];
    let mut output=Vec::with_capacity(pixels.len());
    let mut row=vec![[0i32;3];width+2];
    let mut below=row.clone();
    for scan in pixels.chunks(width){
        ctx.checkpoint()?;
        for (x,&pixel) in scan.iter().enumerate(){
            if pixel[3]==0{output.push(0);continue;}
            let mut p=pixel;
            if dither&&!exact{
                for (k,n) in p[..3].iter_mut().enumerate(){*n=(i32::from(*n)+row[x+1][k]/16).clamp(0,255) as u8;}
            }
            let entry=&mut lut[key(p)];
            if *entry==u16::MAX||exact{
                let (_,index)=colors.iter().enumerate().skip(count).map(|(i,c)|{
                    let delta=(0..4).map(|k|(i32::from(c[k])-i32::from(p[k])).pow(2)).sum::<i32>();
                    (delta,i)
                }).min().ok_or(LIMIT)?;
                *entry=index as u16;
            }
            output.push(*entry as u8);
            if dither&&!exact{
                for (k,&n) in p[..3].iter().enumerate(){
                    let delta=i32::from(n)-i32::from(colors[*entry as usize][k]);
                    row[x+2][k]+=delta*7;
                    below[x][k]+=delta*3;below[x+1][k]+=delta*5;below[x+2][k]+=delta;
                }
            }
        }
        std::mem::swap(&mut row,&mut below);below.fill([0;3]);
    }
    Ok((colors,output))
}
pub(super) fn write<W:Write>(sink:W,doc:&Document,s:&Settings,budget:usize,ctx:&Context)->Result<()>{
    let [w,h]=dimensions(doc,s,ctx)?;
    let gif=s.format==Format::Gif;
    if gif&&w.max(h)>65535{return Err("GIF 尺寸超出范围".into());}
    let size=w as usize*h as usize;
    let histogram=size.min(262400)*72;
    let cap=budget.checked_sub(size.saturating_mul(6)+histogram+(2<<20)+w as usize*32).ok_or(LIMIT)?;
    let mut pixels=Vec::with_capacity(size);
    render::rows(doc,s,cap,ctx,|_,line|{
        for &p in line{
            let mut q=rgba8(p);
            if gif{q[3]=if q[3]<128{0}else{255};}
            pixels.push(q);
        }
        Ok(())
    })?;
    let (colors,indices)=quantize(&pixels,w as usize,s.dither,ctx)?;
    let rgb=colors.iter().flat_map(|v|v[..3].iter().copied()).collect::<Vec<u8>>();
    if gif{
        let mut encoder=gif::Encoder::new(sink,w as u16,h as u16,&rgb).map_err(err)?;
        let frame=gif::Frame{width:w as u16,height:h as u16,buffer:Cow::Owned(indices),
            transparent:(colors[0][3]==0).then_some(0),..Default::default()};
        encoder.write_frame(&frame).map_err(err)?;
        encoder.into_inner().map_err(err)?;
    }else{
        let mut encoder=formats::encoder(sink,doc,s,[w,h])?;
        encoder.set_color(png::ColorType::Indexed);
        encoder.set_depth(png::BitDepth::Eight);
        encoder.set_palette(rgb);
        encoder.set_trns(colors.iter().map(|v|v[3]).collect::<Vec<_>>());
        let mut writer=encoder.write_header().map_err(err)?;
        writer.write_image_data(&indices).map_err(err)?;
        writer.finish().map_err(err)?;
    }
    Ok(())
}
