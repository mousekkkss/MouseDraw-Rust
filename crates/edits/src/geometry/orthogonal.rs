//! Orthogonal layouts preserve all channels, even when alpha is zero.
//! Walk a source row at a time so an undo root never has to be promoted.
use super::*;

impl Layout {
    pub(super) fn fill(self, key:Coord, src:&Tiles, page:&mut [Color]) {
        let at=key.map(|v|(v*EDGE) as i32);
        let oriented=self.basis.size(self.source);
        let [ox,oy]=self.offset;
        let lo=[at[0].max(ox),at[1].max(oy)];
        let hi=[(at[0]+EDGE as i32).min(self.size[0] as i32).min(ox+oriented[0] as i32),
                (at[1]+EDGE as i32).min(self.size[1] as i32).min(oy+oriented[1] as i32)];
        if lo[0]>=hi[0] || lo[1]>=hi[1] {return;}
        let inv=self.basis.inverse();
        let a=inv.point(oriented,[(lo[0]-ox) as u32,(lo[1]-oy) as u32]);
        let b=inv.point(oriented,[(hi[0]-1-ox) as u32,(hi[1]-1-oy) as u32]);
        let left=a[0].min(b[0]);
        let end=a[0].max(b[0])+1;
        let mut scratch=[[0;4];SIDE];
        for y in a[1].min(b[1])..=a[1].max(b[1]){
            let mut x=left;
            while x<end {
                let n=tiles::span(x,end);
                if let Some(t)=src.tile(tiles::coord(x,y)){
                    let row=t.scan(tiles::offset(x,y),&mut scratch[..n]);
                    let p=self.basis.point(self.source,[x,y]);
                    let first=(p[1] as i32+oy-at[1]) as usize * SIDE+
                              (p[0] as i32+ox-at[0]) as usize;
                    match self.basis {
                        Basis::Upright|Basis::FlipY=>page[first..first+n].copy_from_slice(row),
                        Basis::FlipX|Basis::Half=>{
                            for (v,&c) in page[first+1-n..=first].iter_mut().rev().zip(row){*v=c;}
                        }
                        Basis::Clockwise=>for (i,&c) in row.iter().enumerate(){page[first+i*SIDE]=c;},
                        Basis::Counterclockwise=>for (i,&c) in row.iter().enumerate(){page[first-i*SIDE]=c;},
                    }
                }
                x+=n as u32;
            }
        }
    }
}

// The normal page allowance has already been taken. Keep the full charge
// if we cannot afford both the source buffer and a provisional encoding.
pub(super) fn finish(data:Vec<Color>, compact:bool, w:&mut Work<'_>)->Result<Arc<Tile>> {
    if compact && w.remaining()>=BYTES+16384
        && let Some(tile)=Tile::compact_samples(&data,true)
    {
        w.remaining+=BYTES.saturating_sub(tile.buffer_bytes());
        return Ok(Arc::new(tile));
    }
    Ok(Arc::new(Tile::from_pixels(data).ok_or("图块无效")?))
}

pub(super) fn save(dest:&mut Tiles,key:Coord,data:Vec<Color>,blank:Color,compact:bool,w:&mut Work<'_>)->Result<()> {
    if data.iter().all(|&v| v==blank){
        w.remaining+=BYTES;
    }else{
        dest.set(key,Some(finish(data,compact,w)?));
    }
    Ok(())
}

pub(super) fn compact(src:&Tiles,w:&Work<'_>)->bool{
    w.ctx.prefer_compact_tiles()||src.iter().take(8).any(|(_,p)|p.buffer_bytes()<BYTES)
}

#[test]
fn all_orientations_match_scalar_coordinates_on_non_square_cold_tiles(){
    let size=[271,162];
    let blank=[0,0,0,731];
    let mut src=Tiles::default();
    for y in 0..2{
        for x in 0..3{
            if [x,y]==[1,0]{continue;}
            let data:Vec<_>=(0..PIXELS as u16).map(|i|
                [x as u16,y as u16,709,if i%5==0 {0}else{i}]).collect();
            src.set([x,y],Some(Arc::new(Tile::compact_samples(&data,true).unwrap())));
        }
    }
    let bytes=||src.iter().map(|(_,p)|p.buffer_bytes()).sum::<usize>();
    let before=bytes();
    for basis in [Basis::Upright,Basis::FlipX,Basis::FlipY,Basis::Clockwise,Basis::Counterclockwise,Basis::Half]{
        for offset in [[0,0],[-136,3],[25,-17],[128,128],[-999,1]] {
            let spec=Layout{source:size,basis,offset,size:[286,296]};
            let ctx=mousedraw_workset::Context::standalone();
            let dst=spec.tiles(&src,blank,&mut Work::new(&ctx,8<<20)).unwrap();
            for y in 0..spec.size[1]{
                for x in 0..spec.size[0]{
                    let expected=spec.from_destination([x,y])
                        .map_or(blank,|[sx,sy]|src.pixel_or(sx,sy,blank));
                    assert_eq!(dst.pixel_or(x,y,blank),expected,"{basis:?} {offset:?} {x} {y}");
                }
            }
        }
    }
    assert_eq!(before,bytes());
}
