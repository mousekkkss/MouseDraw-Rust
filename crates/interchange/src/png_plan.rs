//! Bounded search for a lossless PNG strategy. Source and output depth,
//! alpha, filters on normal data and the archival metadata stay independent.
use super::*;

#[derive(Clone,Copy,Debug,Eq,PartialEq)]
enum Strategy { Search(u8), Sub, Store }

fn configure<W:Write>(enc:&mut png::Encoder<'_,W>,strategy:Strategy) {
    match strategy {
        Strategy::Sub => {
            enc.set_filter(png::Filter::Sub);
            enc.set_deflate_compression(png::DeflateCompression::Level(3));
        }
        Strategy::Store => enc.set_compression(png::Compression::NoCompression),
        Strategy::Search(n) => enc.set_deflate_compression(png::DeflateCompression::Level(n)),
    }
}

/// Configure an already allocated PNG encoder without baking the document
/// or flattening any layers. probe must be an unscaled, direct plane for
/// the stored-block path. Search levels are safe for all interpretations.
pub fn tune_png<W:Write>(encoder:&mut png::Encoder<'_,W>, plane:Option<&Tiles>,
        size:[u32;2], high:bool, direct:bool) {
    configure(encoder, choose(plane,size,high,direct));
}

// Use the same streaming filter and deflate implementation as the real file.
// A trial error only selects the normal compression level.
fn measured(strip:&[u8], high:bool, width:u32, strategy:Strategy) -> Option<usize> {
    let row_bytes=width as usize * if high {8} else {4};
    let mut v=Vec::with_capacity(strip.len()+512);
    let mut enc=png::Encoder::new(&mut v,width,(strip.len()/row_bytes) as u32);
    enc.set_depth(if high{png::BitDepth::Sixteen}else{png::BitDepth::Eight});
    enc.set_color(png::ColorType::Rgba);
    configure(&mut enc,strategy);
    let mut writer=enc.write_header().ok()?;
    let mut stream=writer.stream_writer().ok()?;
    for row in strip.chunks_exact(row_bytes){stream.write_all(row).ok()?;}
    stream.finish().ok()?;
    writer.finish().ok()?;
    Some(v.len())
}

// Long horizontal runs with regular deltas can be missed by PNG's per-row
// adaptive heuristic. Require a clear win on distributed rows, including
// the transparent padding that dominates many sparse images.
fn horizontal(plane:&Tiles,w:u32,h:u32) -> bool {
    let width=w.min(2048);
    let mut strip=Vec::with_capacity(width as usize*16*4);
    let mut pixels=vec![[0;4];width as usize];
    for k in 0..4 {
        let x=((w-width) as u64*((k*3+1)%4)/3) as u32;
        let y=((h-4) as u64*(2*k+1)/8) as u32;
        for j in y..y+4 {
            plane.copy_row_into(x,j,&mut pixels);
            for &p in &pixels {strip.extend_from_slice(&mousedraw_canvas::rgba8(p));}
        }
    }
    let Some(normal)=measured(&strip,false,width,Strategy::Search(6)) else{return false;};
    normal>=1024 && measured(&strip,false,width,Strategy::Sub)
        .is_some_and(|n| n*100<=normal*85)
}

fn choose(plane:Option<&Tiles>, [w,h]:[u32;2], high:bool, direct:bool) -> Strategy {
    use Strategy::*;
    if w<256 || h<64 || u64::from(w)*u64::from(h)<256*256 {return Search(6);}
    let Some(plane)=plane else{return Search(3);};
    let mut busy=0;
    let mut active=0;
    let mut line=[[0;4];256];
    for k in 0..24 {
        let x=((w-64) as u64*((k*13+5)%24)/23) as u32;
        let y=((h-1) as u64*(2*k+1)/48) as u32;
        plane.copy_row_into(x,y,&mut line[..64]);
        let changes=line[..64].windows(2).filter(|p|
            p[0].iter().zip(p[1]).any(|(&a,b)|a.abs_diff(b)>=4096)).count();
        busy+=usize::from(changes>=32);
        active+=usize::from(changes>0);
    }
    if active==0{return Search(6);}
    if !high && busy>0 && u64::from(w)*u64::from(h)>=1024*1024
        && horizontal(plane,w,h) {return Sub;}
    // A modestly varying alpha-only plane can be far more compressible
    // than it looks in a few short patches. Prefer the regular search.
    if busy<15{return Search(6);}
    if u64::from(w)*u64::from(h)<512*512{return Search(4);}

    // Strong differences need not imply noise (for example patterned fabric).
    // Compare four small contiguous patches before reducing search effort.
    let mut strip=Vec::with_capacity(if high{65536}else{32768});
    for k in 0..4{
        let x=((w-256) as u64*((k*3+1)%4)/3) as u32;
        let y=((h-8) as u64*(2*k+1)/8) as u32;
        for row in y..y+8{
            plane.copy_row_into(x,row,&mut line);
            for &p in &line{
                if high{for v in p{strip.extend_from_slice(&v.to_be_bytes());}}
                else{strip.extend_from_slice(&mousedraw_canvas::rgba8(p));}
            }
        }
    }
    let Some(normal)=measured(&strip,high,256,Search(6)) else{return Search(6)};
    if direct && busy==24 && normal>=strip.len()+32{return Store;}
    if measured(&strip,high,256,Search(1)).is_some_and(|n| n*100<=normal*102){return Search(1);}
    if measured(&strip,high,256,Search(4)).is_some_and(|n| n*100<=normal*102){return Search(4);}
    Search(6)
}

#[cfg(test)]
mod tests {
    use super::*;
    use mousedraw_canvas::tiles::{PIXELS, Tile};
    use std::sync::Arc;
    #[test]
    fn probe_distinguishes_smooth_and_noisy_alpha_without_promoting_tiles() {
        for (pattern, level) in [(0,6),(1,6),(2,4)] {
            let mut t = Tiles::default();
            for x in 0..4 {
                let v:Vec<_>=(0..PIXELS).map(|p| {
                    let stripe = pattern == 2 || (pattern == 1 && x == 1);
                    [0, 0, 0, if stripe { (p as u16).wrapping_mul(31943) } else { p as u16 }]
                }).collect();
                t.set([x,0],Some(Arc::new(Tile::compact_samples(&v,true).unwrap())));
            }
            let before=t.iter().map(|(_,p)|p.buffer_bytes()).sum::<usize>();
            assert_eq!(choose(Some(&t),[512,128],true,true),Strategy::Search(level));
            assert_eq!(t.iter().map(|(_,p)|p.buffer_bytes()).sum::<usize>(),before);
        }
    }
}
