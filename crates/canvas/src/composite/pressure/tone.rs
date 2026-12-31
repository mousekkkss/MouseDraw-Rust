//! Compare cold and warm live layer adjustments over every channel word.
use super::*;
use mousedraw_tone::{Adjustment, Knot, Program};
use std::io::Write;

#[test]
#[ignore = "release-only adjustment and coverage cost"]
fn live_adjustment_cost() {
    let mut file = std::io::BufWriter::new(std::fs::File::create_new("words").unwrap());
    for code in [78, 79, 83, 84, 85, 90, 179] {
        let mut a = Adjustment::new(code % 100, [3, 5, 7], [244, 250, 198]).unwrap();
        match code {
            78 => { a.values[1] = 1.4; a.values[6] = 1.15; }
            79 | 179 => {
                a.curves[0].insert(1, Knot { input: 12345, output: 24801 });
                a.curves[1].insert(1, Knot { input: 15789, output: 8123 });
                if code == 179 {
                    a.alpha_curve = a.curves[0].clone();
                }
            }
            84 => { a.values[0] = 14.; a.values[1] = -13.; }
            85 => { a.values[0] = 0.4; a.values[2] = 1.7; }
            90 => { a.values[0] = 25.; }
            _ => {}
        }
        let before = (0..=65535u16).map(|v| {
            [v, v.rotate_left(7), !v, if v % 11 == 0 { 65535 } else { v.wrapping_mul(2131) }]
        }).collect::<Vec<_>>();
        let mut pixels = vec![CLEAR; before.len()];
        let mut times = Vec::new();
        let t = Instant::now();
        let p = Program::compile(Arc::new(a)).unwrap();
        let prep = t.elapsed().as_nanos();
        for _ in 0..17 {
            let t = Instant::now();
            for (i,(out,&color)) in pixels.iter_mut().zip(&before).enumerate() {
                let factor = if i % 4 == 0 { 65535 } else { (i as u16).wrapping_mul(3513) };
                *out = crate::effect::adjust_pixel(&p, color, factor, Blend::Normal,
                    (i % 256) as u32, (i / 256) as u32);
            }
            times.push(t.elapsed().as_nanos());
            std::hint::black_box(&pixels);
        }
        for word in pixels.into_iter().flatten() {
            file.write_all(&word.to_le_bytes()).unwrap();
        }
        let cold = times.remove(0) + prep;
        times.sort_unstable();
        println!("tone_case {code} {cold} {}", times[8]);
    }
    file.flush().unwrap();
}
