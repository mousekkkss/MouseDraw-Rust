//! A pure red sector keeps the independent colour oracle simple. Its base
//! saturation is exactly one half, and its value retains a non-byte low bit.
use super::*;

const SEED: u64 = (0x5443_8b03_u32.wrapping_neg() ^ 1) as u64;
const RED: Color = [32768, 16384, 16384, 65535];
// First eight xorshift32 words from the independent colour stream seeded at 1.
const WORDS: [u32; 8] = [
    270369, 67634689, 2647435461, 307599695, 2398689233, 745495504, 632435482, 435756210,
];

fn base() -> Brush {
    Brush {
        size: 8., pressure_size: false, contact: Contact::Legacy, spacing: 1.,
        hardness: 1., ..Default::default()
    }
}

fn roll(index: usize, amplitude: f32) -> f32 {
    let value = f64::from(WORDS[index]) / 4294967296.;
    (2. * value as f32 - 1.) * amplitude
}

fn red(s: f32, v: f32) -> Color {
    let light = (32768. / 65535. + v).clamp(0., 1.);
    let grey = light * (1. - (0.5 + s).clamp(0., 1.));
    let word = |channel:f32| (channel * 65535.).round() as u16;
    [word(light),word(grey),word(grey),65535]
}

fn paint(b: &Brush, high: bool, span: usize) -> ([Color; 2], Vec<Color>) {
    let brush = b.clone().for_precision(high);
    let mut grid = Grid::blank(span);
    let mut stroke = Stroke::new(brush.clone(),Tool::Brush,RED,SEED);
    let mut live = PreviewSampler::new(brush,Tool::Brush,RED,SEED,grid.size());
    let mut actual = Vec::new();
    let mut preview = Vec::new();
    for (x, time) in [(12.,1), (20.,8000)] {
        let p = InkPoint::new(x, 12., 1., time);
        stroke.push_into(p,&mut grid,&mut actual);
        live.push_into(p,&mut preview);
        live.predict_into(3200,&mut Vec::new());
        assert_eq!(actual,preview);
    }
    let up = InkPoint::new(20.,12.,0.,9800);
    actual.extend(stroke.finish_at(up,&mut grid));
    live.finish_at_into(up,&mut preview);
    assert_eq!(actual,preview);
    assert_eq!(actual.len(),2);
    let colors = [actual[0].color,actual[1].color];
    assert_eq!(colors,[grid.at(12,12),grid.at(20,12)]);
    (colors,grid.pixels)
}

#[test]
fn independent_rolls_are_interleaved_saturation_first_and_cached_per_stroke() {
    let mut b = base();
    b.saturation_jitter = 0.17;
    b.value_jitter = 0.09;
    b.controls.pigment_jitter = [0.12,0.23];
    let expected = [0,4].map(|i|red(
        roll(i,0.17)+roll(i+1,0.12),
        roll(i+2,0.09)+roll(i+3,0.23),
    ));
    assert_ne!(expected[0],expected[1]);
    for high in [false,true] {
        b.color_per_tip = true;
        let one = paint(&b,high,3);
        assert_eq!(one.0,expected);
        assert_eq!(paint(&b,high,11),one);
        b.color_per_tip = false;
        assert_eq!(paint(&b,high,7).0,[expected[0];2]);
    }
}

#[test]
fn zero_strength_skips_only_that_roll_and_extra_background_drivers_keep_their_order() {
    let mut b = base();
    b.value_jitter = 0.1;
    b.controls.pigment_jitter = [0.14,0.];
    for high in [false,true] {
        assert_eq!(paint(&b,high,5).0,[0,2].map(|i|red(roll(i,0.14),roll(i+1,0.1))));
    }
    b.controls.background = [0.36,0.,0.7].map(|jitter| Driver {
        source:InputSource::Pressure, jitter, ..Default::default()
    }).to_vec();
    for high in [false,true] {
        assert_eq!(paint(&b,high,9).0,[2,6].map(|i|red(roll(i,0.14),roll(i+1,0.1))));
        b.controls.pigment_jitter = [0.;2];
        assert!(!b.supports_ink6());
        assert_eq!(paint(&b,high,5).0,[2,5].map(|i|red(0.,roll(i,0.1))));
        b.controls.pigment_jitter = [0.14,0.];
    }
    b.controls.pigment_jitter = [0.;2];
    b.value_jitter = 0.;
    assert!(b.supports_ink6());
    assert_eq!(paint(&b,true,3).0,[RED;2]);
    b.classic_random = true;
    b.value_jitter = 0.11;
    assert!(b.supports_ink6());
    let classic = paint(&b,false,4);
    b.controls.background.clear();
    assert_eq!(classic,paint(&b,false,5));
}

#[test]
fn new_channels_do_not_alias_constant_colour_paths_or_change_old_serialization() {
    let mut b = Brush { hardness:1., ..Default::default() };
    let old = serde_json::to_value(&b).unwrap();
    assert!(old["controls"].get("pigment_jitter").is_none());
    assert!(b.supports_ink6());
    assert!(b.continuous(Tool::Brush));
    b.controls.pigment_jitter = [f32::NAN,1.8];
    b = b.normalized();
    assert_eq!(b.controls.pigment_jitter,[0.,1.]);
    assert_eq!(b.clone().normalized(),b);
    assert!(!b.supports_ink6());
    assert!(!b.continuous(Tool::Brush));
    let bytes = serde_json::to_vec(&b).unwrap();
    let mut restored = serde_json::from_slice::<Brush>(&bytes).unwrap();
    assert_eq!(restored,b);
    restored.controls.pigment_jitter = [0.;2];
    assert_eq!(restored,serde_json::from_value::<Brush>(old).unwrap().normalized());
    restored.controls.flow.push(Driver { source:InputSource::Pressure, ..Default::default() });
    assert!(restored.stable_transfer());
    restored.controls.pigment_jitter = [0.12,0.];
    assert!(!restored.stable_transfer());
}
