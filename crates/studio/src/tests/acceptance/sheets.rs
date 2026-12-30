//! Logical sheet sizes, real raster work and sparse storage are independent.
//! A generated landscape occupies a fixed central crop. Separate paint tests
//! reach the outermost rows/columns without allocating a 16K backdrop.
use super::*;
use egui::Vec2;
use mousedraw_canvas::{Color,Layer,Tiles};

pub(super) const SIZES: [[u32; 2]; 6] = [
    [1920, 1080], [3840, 2160], [5760, 3240],
    [6400, 4000], [7680, 4320], [16384, 16384],
];
pub(super) const LAYERS: usize = 18;

pub(super) fn region(case: Case) -> &'static str {
    if case.sheet.is_none() { return "centre"; }
    match case.tool {
        Medium::Paper640 => "bottom_right",
        Medium::Marker => "top_left",
        Medium::Wide256 => "right_edge",
        _ => "centre",
    }
}

pub(super) fn offset(case: Case) -> Vec2 {
    let Some([w,h]) = case.sheet else { return Vec2::ZERO; };
    let half = Vec2::new(w as f32*0.5,h as f32*0.5);
    match case.tool {
        Medium::Paper640 => half-Vec2::new(45.,38.),
        Medium::Marker => Vec2::new(6.,27.)-half,
        Medium::Wide256 => Vec2::new(half.x-25.,0.),
        _ => Vec2::ZERO,
    }
}

// Return the number of nontransparent edge samples in the specific
// region. Empty tiles beyond the document are never materialized.
pub(super) fn boundary(case: Case, doc: &Document) -> Option<usize> {
    case.sheet?;
    let [w,h] = doc.dimensions();
    let p = &doc.active_layer().pixels;
    let horizontal = |y| (0..w).filter(|&x| p.row(x,y,w)[0][3]!=0).count();
    let vertical = |x| (0..h).filter(|&y| p.row(x,y,w)[0][3]!=0).count();
    let count = match case.tool {
        Medium::Paper640 => horizontal(h-1).min(vertical(w-1)),
        Medium::Marker => horizontal(0).min(vertical(0)),
        Medium::Wide256 => vertical(w-1),
        _ => return None,
    };
    assert!(count > 0, "no paint reached {} on {:?}", region(case), case.sheet);
    Some(count)
}

fn rgba(depth: Depth, c: [f32;4]) -> Color {
    c.map(|v| fixture::word(depth, (v.clamp(0.,1.)*65535.+0.5) as u32))
}

fn sample(x: u32, y: u32) -> f32 {
    let mut q = (x*74777) ^ (y*39181);
    q = (q ^ (q >> 15)).wrapping_mul(2246822519);
    ((q ^ (q >> 16)) & 0xffff) as f32 / 65535.
}

/// Sixteen translucent paint layers over a detailed backdrop. The layer
/// order is preserved, with the same editable pigment sheet above them.
pub(super) fn scene(depth: Depth, size: [u32;2]) -> Document {
    let mut doc = fixture::scene(depth,size);
    let mut paint = doc.layers.pop().unwrap();
    let [w,h] = size;
    let (ox,oy) = (w/2-512,h/2-288);
    let mut sky = Tiles::default();
    let mut row = [[0;4];1024];
    for y in 0..576u32 {
        for (x,p) in row.iter_mut().enumerate() {
            let u=x as f32/1024.;
            let v=y as f32/576.;
            let sun=(u-0.656).hypot((v-0.375)*0.5625);
            let glow=(1.-sun*2.7).max(0.).powi(3);
            let haze=(sample(x as u32,y)-0.5)*0.023;
            *p=rgba(depth,if sun<0.048 {[1.,0.946,0.774,1.]}
                else {[0.185+v*1.18+glow+haze,0.32+v*0.67+glow*0.66+haze,
                    0.6+v*0.13+glow*0.21+haze,1.]});
        }
        sky.blit([ox,oy+y],[1024,1],&row,w);
    }
    doc.layers[0].pixels=sky;
    for i in 0..16u32 {
        let mut layer=Layer::empty((3+i).into(),format!("Study {i:02}"));
        let (left,top,width,height)=match i {
            0..=2 => (0, 174+i*39, 1024, 129),
            3 => (0, 356, 1024, 220),
            4 => (502, 357, 344, 219),
            _ => (((i-5)*83+7).min(879),146+(i*71)%145,144,270),
        };
        let depth_factor=i as f32/16.;
        for y in 0..height {
            let slice=&mut row[..width as usize];
            let mut any=false;
            for (x,p) in slice.iter_mut().enumerate() {
                let sx=x as u32+left;
                let u=sx as f32/1024.;
                let v=y as f32/height as f32;
                let n=sample(sx,y+i*23);
                let c=match i {
                    0..=2 => {
                        let z=i as f32*1.79;
                        let ridge=0.41+0.21*(u*11.+z).sin()+0.115*(u*31.+z).cos()
                            +0.043*(u*93.-z).sin()+n*0.021;
                        [0.49-depth_factor*2.,0.43-depth_factor,0.62-depth_factor,
                            ((v-ridge)*119.).clamp(0.,1.)*0.895]
                    }
                    3 => {
                        let wave=(u*13.+v*212.+n*2.).cos();
                        [0.385-v*0.275+wave*0.023,0.597-v*0.32+wave*0.015,0.72-v*0.25,1.]
                    }
                    4 => {
                        let light=(1.-(u-0.656).abs()*(8.-v*5.)).max(0.);
                        let ripples=(v*563.+u*39.+n*2.).cos().max(0.);
                        [1.,0.825,0.664,light*light*ripples*(1.-v*0.6)]
                    }
                    _ => {
                        let t=(x as f32/144.-0.5).abs();
                        let spread=(0.175+0.214*n+(v*62.).sin()*0.07)*(v*1.2).min(1.);
                        let a=if (v<0.93&&t<spread)||t<0.017*v { 0.94 } else { 0. };
                        [0.21-depth_factor*0.16+n*0.02,0.3-depth_factor*0.15,
                            0.39-depth_factor*0.19,a]
                    }
                };
                *p=if c[3]>0.{any=true;rgba(depth,c)}else{[0;4]};
            }
            if any { layer.pixels.blit([ox+left,oy+top+y],[width,1],slice,w); }
        }
        assert!(!layer.pixels.is_empty());
        doc.layers.push(layer);
    }
    paint.opacity=fixture::word(depth,31000);
    doc.layers.push(paint);
    doc.validate().unwrap();
    doc
}

#[test]
fn sheet_matrix_visits_both_depths_all_sizes_and_three_boundaries() {
    let config=Config{suite:"sheets".into(),rounds:1,paced:false};
    let sessions=config.sessions();
    assert_eq!(sessions.len(),SIZES.len()*2);
    for (i,session) in sessions.iter().enumerate() {
        assert_eq!(session.len(),ALL.len());
        let mut visited=std::collections::BTreeSet::new();
        for &case in session {
            assert_eq!(case.sheet,Some(SIZES[i/2]));
            assert_eq!(case.depth,if i%2==0 { Depth::Eight } else { Depth::Sixteen });
            visited.insert(region(case));
        }
        assert_eq!(visited.len(),4);
    }
}
