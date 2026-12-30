use super::*;

// The shape stream starts at one. The separate scatter, paper and
// sequence streams must not change the orientation decisions.
const SEED: u64 = 0x5ac2_991c;

fn image() -> Texture {
    Texture::colored(8,8,(0_u16..64).map(|n| {
        [1009*n, 65001-997*n, 223*n+101, 65535]
    }).collect()).unwrap()
}

fn stamp(axes: [bool;2], high: bool) -> Brush {
    let mut b = Brush {
        size:8., spacing:1., pressure_size:false, hardness:1.,
        contact:Contact::Legacy, tip:Some(image()), ..Default::default()
    };
    b.controls.mirror_jitter = axes;
    b.for_precision(high)
}

#[test]
fn default_mirrors_do_not_change_old_storage_or_impression_size() {
    let plain = Brush::default();
    let old = serde_json::to_value(&plain).unwrap();
    assert!(old["controls"].get("mirror_jitter").is_none());
    let mut b = serde_json::from_value::<Brush>(old.clone()).unwrap();
    assert_eq!(b.controls.mirror_jitter,[false;2]);
    assert!(b.supports_ink6());
    b.controls.mirror_jitter = [false,true];
    assert!(!b.supports_ink6());
    let bytes = serde_json::to_vec(&b).unwrap();
    assert_eq!(serde_json::from_slice::<Brush>(&bytes).unwrap(),b);
    b.controls.mirror_jitter = [false;2];
    assert_eq!(serde_json::to_value(&b).unwrap(),old);
    assert!(std::mem::size_of::<Dab>() <= 96);
    assert!(std::mem::size_of::<crate::dynamics::Mark>() <= 112);
}

#[test]
fn every_enabled_axis_draws_once_per_contact_after_angle_and_before_spacing() {
    for high in [false,true] {
        let b = stamp([true,true],high);
        let mut grid = Grid::blank(3);
        let mut stroke = Stroke::new(b.clone(),Tool::Brush,INK,SEED);
        let mut preview = PreviewSampler::new(b.clone(),Tool::Brush,INK,SEED,grid.size());
        let mut real = Vec::new();
        let mut hints = Vec::new();
        // Xorshift32 words 2,3 / 5,6 / 8,9 of stream one. Words 1,4,7
        // are the size draws, even when jitter amplitude is zero.
        let expected = [[true,false],[false,true],[true,true]];
        for (i, axes) in expected.into_iter().enumerate() {
            let point = InkPoint::new(12.+8.*i as f32,12.,1.,4000*i as u64+1);
            stroke.push_into(point,&mut grid,&mut real);
            preview.push_into(point,&mut hints);
            let mut scratch = Vec::new();
            preview.predict_into(9000,&mut scratch);
            let first = scratch.clone();
            scratch.clear();
            preview.predict_into(9000,&mut scratch);
            assert_eq!(first,scratch);
            assert_eq!(hints,real);
            assert_eq!(real.len(),i+1);
            assert_eq!(real[i].mirror,axes);
            let x = if axes[0] {5} else {2};
            let y = if axes[1] {5} else {2};
            let n: u16 = 8*y+x;
            assert_eq!(grid.at(10+8*i,10), [1009*n,65001-997*n,223*n+101,65535]);
        }
        // A prediction, duplicate history packet, speculative partial
        // stroke or pen lift must not consume a roll from a new contact.
        let up = InkPoint::new(28.,12.,0.,13000);
        real.extend(stroke.finish_at(up,&mut grid));
        preview.finish_at_into(up,&mut hints);
        assert_eq!(hints,real);
        let mut fresh = Grid::blank(7);
        let mut other = Stroke::new(b,Tool::Brush,INK,SEED);
        let p = InkPoint::new(12.,12.,1.,1);
        other.push(p,&mut fresh);
        assert!(other.push(p,&mut fresh).is_empty());
        other.finish_at(InkPoint::new(28.,12.,1.,8001),&mut fresh);
        assert_eq!(grid.pixels,fresh.pixels);
    }
}

#[test]
fn axis_flags_are_local_to_the_head_and_compose_with_canvas_reflections() {
    for high in [false,true] {
        for axes in [[true,false],[false,true],[true,true]] {
            let mut b = stamp(axes,high);
            b.symmetry = Symmetry::XY;
            let mut grid = Grid::blank(7);
            let mut pen = Stroke::new(b,Tool::Brush,INK,SEED ^ 3);
            let dab = pen.push(point(12.,12.),&mut grid)[0];
            assert_eq!(dab.mirror,axes);
            let x = if axes[0] {5} else {2};
            let y = if axes[1] {5} else {2};
            let n: u16 = 8*y+x;
            let source = [1009*n,65001-997*n,223*n+101,65535];
            for col in [10,W-11] {
                for row in [10,H-11] {
                    assert_eq!(grid.at(col,row),source);
                }
            }
        }
    }
}

#[test]
fn local_relief_follows_a_mirror_while_fixed_paper_and_second_head_stay_put() {
    for high in [false,true] {
        let mut b = stamp([true,true], high);
        b.tip = None;
        b.size = 28.;
        b.angle = 0.39;
        b.ratio = 0.68;
        b.texture_strength = 0.89;
        b.controls.paper_recipe = Some(PaperRecipe {
            source:Some(PaperKind::TipNoise), per_tip:true, noise:0.93, ..Default::default()
        });
        let draw = |brush: Brush| {
            let mut field = Grid::blank(11);
            let mut pen = Stroke::new(brush,Tool::Brush,INK,SEED ^ 3);
            pen.push(point(22.5,20.5),&mut field);
            field.pixels
        };
        let actual = draw(b.clone());
        let mut expected = b.clone();
        expected.controls.mirror_jitter = [false;2];
        assert_ne!(actual,draw(expected.clone()));
        let recipe = expected.controls.paper_recipe.as_mut().unwrap();
        recipe.flip_x = true;
        recipe.flip_y = true;
        assert_eq!(actual,draw(expected));

        b.controls.paper_recipe = None;
        b.texture = Some(Texture::new(2,2,vec![123,4321,30000,65535]).unwrap());
        b.dual = Some(DualTip {
            scale:0.98,ratio:0.93,
            tip:Some(Texture::new(2,2,vec![4321,111,61403,5733]).unwrap()),
            ..Default::default()
        });
        let actual = draw(b.clone());
        b.controls.mirror_jitter = [false;2];
        assert_eq!(actual,draw(b));
    }
}

#[test]
fn rotated_sequences_keep_identical_rgba_on_scalar_and_optimized_scanlines() {
    for high in [false,true] {
        let mut b = stamp([true,true],high);
        b.sequence = Some(TipSequence {
            tips:vec![image(),Texture::new(3,2,vec![0,17777,48113,1234,60025,9191]).unwrap()],
            ..Default::default()
        });
        b.angle_jitter = 0.51;
        b.size_jitter = 0.37;
        b.ratio = 0.59;
        b.size = 37.;
        b.spacing = 0.12;
        b.flow = 0.35;
        b.opacity = 0.79;
        b.count = 3;
        let mut fast = Grid::blank(3);
        let mut slow = Grid::blank(17);
        let mut a = Stroke::new(b.clone(),Tool::Brush,INK,SEED);
        let mut z = Stroke::new(b.clone(),Tool::Brush,INK,SEED).scalar_reference();
        let mut preview = PreviewSampler::new(b,Tool::Brush,INK,SEED,fast.size());
        let mut all = Vec::new();
        for p in [point(12.2,19.1),point(73.7,15.2),point(11.5,31.2)] {
            let marks = a.push(p,&mut fast);
            let mut hinted = Vec::new();
            preview.push_into(p,&mut hinted);
            assert_eq!(marks,hinted);
            assert_eq!(marks,z.push(p,&mut slow));
            assert_eq!(fast.pixels,slow.pixels);
            all.extend(marks);
        }
        for axes in [[true,false],[false,true],[true,true],[false,false]] {
            assert!(all.iter().any(|d|d.mirror == axes));
        }
        assert!(all.iter().any(|d|d.tip_index == 1));
        assert!(fast.pixels.iter().any(|p|p[3] > 0));
    }
}
