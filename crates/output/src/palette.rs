//! A joint RGB/alpha palette. Fully transparent pixels own one entry and
//! never contribute their hidden colors to quantization or error diffusion.
use super::*;
use std::{borrow::Cow,collections::BTreeMap};

#[cfg(test)]
mod checks;
mod bounded;

fn buffer<T>(n:usize)->Result<Vec<T>>{
    let mut result=Vec::new();
    result.try_reserve_exact(n).map_err(|_|LIMIT)?;
    Ok(result)
}

#[derive(Clone,Copy)]
struct Sample{pixel:[u8;4],count:u64}
type Group=Vec<Sample>;
fn bounds(group:&[Sample])->(u64,usize){
    let (mut lo,mut hi)=([255;4],[0;4]);
    let mut n=0;
    for s in group{
        n+=s.count;
        for i in 0..4{lo[i]=lo[i].min(s.pixel[i]);hi[i]=hi[i].max(s.pixel[i]);}
    }
    (0..4).map(|i|(u64::from(hi[i]-lo[i]).pow(2)*n,i)).max().unwrap_or_default()
}
fn average(group:&[Sample])->[u8;4]{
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
fn reduce(mut samples:Group,size:usize,ctx:&Context)->Result<Vec<[u8;4]>>{
    if samples.is_empty(){return Ok(vec![]);}
    // Keep the same group order and sort each identical slice in place.
    // Repeated split_off would retain large parent buffers in small groups.
    let mut groups=buffer(size)?;
    groups.push((bounds(&samples),0..samples.len()));
    while groups.len()<size{
        if groups.len()%8==0{ctx.checkpoint()?;}
        let Some((index,item))=groups.iter().enumerate().max_by_key(|(_,g)|g.0.0)else{break;};
        if item.0.0==0{break;}
        let ((_,axis),range)=groups.swap_remove(index);
        let group=&mut samples[range.clone()];
        group.sort_unstable_by_key(|s|s.pixel[axis]);
        let half=group.iter().map(|s|s.count).sum::<u64>()/2;
        let mut running=0;
        let split=group.iter().position(|s|{running+=s.count;running>=half}).unwrap_or(0)+1;
        let (left,right)=group.split_at(split.min(group.len()-1));
        let mid=range.start+left.len();
        groups.push((bounds(left),range.start..mid));
        groups.push((bounds(right),mid..range.end));
    }
    Ok(groups.into_iter().map(|(_,g)|average(&samples[g])).collect())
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
    let mut samples=buffer(histogram.len())?;
    samples.extend(histogram.into_iter().map(|(pixel,count)|Sample{pixel,count}));
    let mut map=Mapper::new(samples,clear,exact,width,dither,ctx)?;
    let mut output=buffer(pixels.len())?;
    for scan in pixels.chunks(width){
        map.line(scan,&mut output,ctx)?;
    }
    Ok((map.colors,output))
}

// The exact histogram can contain 257 visible colours if the last one is
// followed only by transparency. A transparent palette index may also
// force a merge. Cache the actual nearest result, never the source code.
const EXACT_SLOTS:usize=1<<10;
type Slot=([u8;4],u8);
enum Lookup {
    Exact(Vec<Slot>),
    Sampled{lut:Vec<u16>,row:Vec<[i32;3]>,below:Vec<[i32;3]>},
}
#[inline]
fn exact_slot(p:[u8;4])->usize{
    (u32::from_le_bytes(p).wrapping_mul(0x9e37_79b1)>>(32-EXACT_SLOTS.ilog2())) as usize
}
#[inline]
fn nearest(colors:&[[u8;4]],count:usize,p:[u8;4])->Result<u8>{
    let (_,index)=colors.iter().enumerate().skip(count).map(|(i,c)|{
        let delta=(0..4).map(|k|(i32::from(c[k])-i32::from(p[k])).pow(2)).sum::<i32>();
        (delta,i)
    }).min().ok_or(LIMIT)?;
    Ok(index as u8)
}
fn exact_line(slots:&mut [Slot],colors:&[[u8;4]],count:usize,scan:&[[u8;4]],out:&mut Vec<u8>)->Result<()>{
    for &p in scan{
        // Alpha zero never visits the lookup, so it is a free empty marker.
        if p[3]==0{out.push(0);continue;}
        let start=exact_slot(p);
        let mut at=start;
        let index=loop{
            let slot=&mut slots[at];
            if slot.0==p{break slot.1;}
            if slot.0[3]==0{
                let index=nearest(colors,count,p)?;
                *slot=(p,index);
                break index;
            }
            at=(at+1)&(EXACT_SLOTS-1);
            if at==start{break nearest(colors,count,p)?;}
        };
        out.push(index);
    }
    Ok(())
}

// Both PNG paths and GIF retain the lookup across scanline boundaries.
struct Mapper {
    colors:Vec<[u8;4]>, count:usize, dither:bool, lookup:Lookup,
}
impl Mapper {
    fn new(samples:Group,clear:bool,exact:bool,width:usize,dither:bool,ctx:&Context)->Result<Self>{
        let mut colors=buffer(256)?;
        if clear{colors.push([0;4]);}
        colors.extend(reduce(samples,256-colors.len(),ctx)?);
        if colors.len()<2{colors.push([0,0,0,255]);}
        let lookup=if exact{
            let mut slots=buffer(EXACT_SLOTS)?;
            slots.resize(EXACT_SLOTS,([0;4],0));
            Lookup::Exact(slots)
        }else{
            let mut lut=buffer(1<<18)?;
            lut.resize(1<<18,u16::MAX);
            let mut row=buffer(width+2)?;
            let mut below=buffer(width+2)?;
            row.resize(width+2,[0;3]);
            below.resize(width+2,[0;3]);
            Lookup::Sampled{lut,row,below}
        };
        Ok(Self{colors,count:usize::from(clear),dither,lookup})
    }
    fn line(&mut self,scan:&[[u8;4]],output:&mut Vec<u8>,ctx:&Context)->Result<()>{
        ctx.checkpoint()?;
        let (colors,count,dither)=(&self.colors,self.count,self.dither);
        let (lut,row,below)=match &mut self.lookup{
            Lookup::Exact(slots)=>return exact_line(slots,colors,count,scan,output),
            Lookup::Sampled{lut,row,below}=>(lut,row,below),
        };
        for (x,&pixel) in scan.iter().enumerate(){
            if pixel[3]==0{output.push(0);continue;}
            let mut p=pixel;
            if dither{
                for (k,n) in p[..3].iter_mut().enumerate(){*n=(i32::from(*n)+row[x+1][k]/16).clamp(0,255) as u8;}
            }
            let entry=&mut lut[key(p)];
            if *entry==u16::MAX{
                *entry=u16::from(nearest(colors,count,p)?);
            }
            output.push(*entry as u8);
            if dither{
                for (k,&n) in p[..3].iter().enumerate(){
                    let delta=i32::from(n)-i32::from(colors[*entry as usize][k]);
                    row[x+2][k]+=delta*7;
                    below[x][k]+=delta*3;below[x+1][k]+=delta*5;below[x+2][k]+=delta;
                }
            }
        }
        std::mem::swap(row,below);below.fill([0;3]);
        Ok(())
    }
}

fn frame(doc:&Document,s:&Settings,cap:usize,[w,h]:Coord,ctx:&Context)->Result<(Vec<[u8;4]>,Vec<u8>)>{
    let gif=s.format==Format::Gif;
    let mut pixels=buffer(w as usize*h as usize)?;
    render::rows(doc,s,cap,ctx,|_,line|{
        for &p in line{
            let mut q=rgba8(p);
            if gif{q[3]=if q[3]<128{0}else{255};}
            pixels.push(q);
        }
        Ok(())
    })?;
    quantize(&pixels,w as usize,s.dither,ctx)
}

fn png_encoder<W:Write>(sink:W,doc:&Document,s:&Settings,size:Coord,colors:&[[u8;4]])->Result<png::Encoder<'static,W>>{
    let mut encoder=formats::encoder(sink,doc,s,size)?;
    encoder.set_color(png::ColorType::Indexed);
    encoder.set_depth(png::BitDepth::Eight);
    let rgb=colors.iter().flat_map(|v|v[..3].iter().copied()).collect::<Vec<u8>>();
    encoder.set_palette(rgb);
    encoder.set_trns(colors.iter().map(|v|v[3]).collect::<Vec<_>>());
    Ok(encoder)
}

pub(super) fn write<W:Write>(sink:W,doc:&Document,s:&Settings,budget:usize,ctx:&Context)->Result<()>{
    let [w,h]=dimensions(doc,s,ctx)?;
    let gif=s.format==Format::Gif;
    if gif&&w.max(h)>65535{return Err("GIF 尺寸超出范围".into());}
    let size=(w as usize).checked_mul(h as usize).ok_or(LIMIT)?;
    let histogram=size.min(262400)*72;
    let full_bytes=size.checked_mul(6).and_then(|n|n.checked_add(histogram+(2<<20)+w as usize*32));
    let cap=full_bytes.and_then(|n|budget.checked_sub(n));
    // Studio can admit a single background job up to the user's hard
    // ceiling even when its device target is much lower. Choose a smaller
    // scratch layout without rejecting work allowed by the original cap.
    let target=if gif{budget}else{ctx.preferred_workspace().unwrap_or(budget).min(budget)};
    if target<budget && let Some(full)=full_bytes
        && full.saturating_add(256<<10)>target
        && bounded::reservation(doc,s,size,w as usize)<=full
    {
        return bounded::write(sink,doc,s,budget,[w,h],ctx,Some(target));
    }
    // The original full-frame encoder stays first. Only a workspace
    // refusal before the first sink write can select an alternative.
    let full=cap.ok_or_else(||LIMIT.to_owned()).and_then(|n|frame(doc,s,n,[w,h],ctx));
    let (colors,indices)=match full{
        Ok(done)=>done,
        Err(e) if !gif&&e==LIMIT=>{
            return bounded::write(sink,doc,s,budget,[w,h],ctx,cap.is_none().then_some(target));
        }
        Err(e)=>return Err(e),
    };
    if gif{
        let rgb=colors.iter().flat_map(|v|v[..3].iter().copied()).collect::<Vec<u8>>();
        let mut encoder=gif::Encoder::new(sink,w as u16,h as u16,&rgb).map_err(err)?;
        let frame=gif::Frame{width:w as u16,height:h as u16,buffer:Cow::Owned(indices),
            transparent:(colors[0][3]==0).then_some(0),..Default::default()};
        encoder.write_frame(&frame).map_err(err)?;
        encoder.into_inner().map_err(err)?;
    }else{
        let encoder=png_encoder(sink,doc,s,[w,h],&colors)?;
        let mut writer=encoder.write_header().map_err(err)?;
        writer.write_image_data(&indices).map_err(err)?;
        writer.finish().map_err(err)?;
    }
    Ok(())
}
