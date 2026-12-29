//! Display-only interpolation in straight RGB. Source and destination are
//! in the encoded domain. Alpha never enters the color transform.
use mousedraw_canvas::Color;
use std::sync::Arc;

pub type Lut = Arc<[Color]>;
pub(crate) const SIDE: usize = 33;
pub(crate) const CELLS: usize = SIDE*SIDE*SIDE;

pub fn proof(input: Color, table: &[Color]) -> Color {
    if table.len()!=CELLS || input[3]==0 {return input;}
    let axis=|c:u16|{
        let p=u32::from(c)*32;
        ((p/65535).min(31) as usize,(p%65535) as f32/65535. + f32::from(u8::from(c==u16::MAX)))
    };
    let [(x,u),(y,v),(z,w)] = [input[0],input[1],input[2]].map(axis);
    let base=x+SIDE*(y+SIDE*z);
    let mut out=input;
    for (c,word) in out[..3].iter_mut().enumerate(){
        let lerp=|a:f32,b:f32,t:f32| a+(b-a)*t;
        let row=|i:usize|lerp(f32::from(table[i][c]),f32::from(table[i+1][c]),u);
        let plane=|i:usize|lerp(row(i),row(i+SIDE),v);
        *word=lerp(plane(base),plane(base+SIDE*SIDE),w).round() as u16;
    }
    out
}

#[cfg(test)]
mod tests{
    use super::*;
    #[test]
    fn end_points_axis_order_and_fractional_alpha(){
        let lut:Vec<_>=(0..CELLS).map(|i|{
            let [r,g,b]=[i%33,i/33%33,i/(33*33)].map(|n| ((n*65535+16)/32)as u16);
            [b,65535-r,g,0]
        }).collect();
        for p in [[65535,65535,0,1],[0,0,65535,65535],[54321,20484,125,16348],[998,35124,42111,65534]]{
            let [r,g,b,a]=proof(p,&lut);
            assert_eq!(a,p[3]);
            assert!(r.abs_diff(p[2])<=1 && g.abs_diff(65535-p[0])<=1 && b.abs_diff(p[1])<=1);
            assert_eq!(proof(p,&lut[1..]),p);
        }
        assert_eq!(proof([3,2,1,0],&lut),[3,2,1,0]);
    }
}
