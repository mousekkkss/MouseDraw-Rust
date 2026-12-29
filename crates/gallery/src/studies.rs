//! Three original drawing studies, authored as paths and independent
//! layers. The same scene generates both the shelf image and an editable
//! document. No bundled photograph, imported brush or user artwork.
use crate::{BUDGET, INVALID, Info, Picture, Result, preview};
use mousedraw_canvas::{Depth, Document, Layer};
use mousedraw_workset::Context;
use tiny_skia::{
    FillRule, LineCap, LineJoin, Paint, Path, PathBuilder, Pixmap, Rect, Stroke, Transform,
};

pub const STUDIES: [(&str, &str); 3] = [
    ("潮汐来信", "人物插画"),
    ("枫影渡", "场景概念"),
    ("花间来客", "动物插画"),
];

type P = (f32, f32);
struct Brush {
    pix: Pixmap,
    scale: f32,
    seed: u32,
}
impl Brush {
    fn new(width: u32, height: u32) -> Result<Self> {
        Ok(Self {
            pix: Pixmap::new(width, height).ok_or(BUDGET)?,
            scale: width as f32 / 768.,
            seed: 131711,
        })
    }
    fn rand(&mut self) -> f32 {
        self.seed = self.seed.wrapping_mul(1664525).wrapping_add(1013904223);
        (self.seed >> 8) as f32 / 16_777_216.
    }
    fn draw(&mut self, path: Path, c: u32, w: f32, alpha: u8) {
        let mut paint = Paint::default();
        paint.set_color_rgba8((c >> 16) as u8, (c >> 8) as u8, c as u8, alpha);
        let transform = Transform::from_scale(self.scale, self.scale);
        if w > 0. {
            let stroke = Stroke {
                width: w,
                line_cap: LineCap::Round,
                line_join: LineJoin::Round,
                ..Default::default()
            };
            self.pix
                .stroke_path(&path, &paint, &stroke, transform, None);
        } else {
            self.pix
                .fill_path(&path, &paint, FillRule::Winding, transform, None);
        }
    }
    fn oval(&mut self, c: u32, x: f32, y: f32, rx: f32, ry: f32) {
        self.tint(c, x, y, rx, ry, 255);
    }
    fn tint(&mut self, c: u32, x: f32, y: f32, rx: f32, ry: f32, a: u8) {
        if let Some(path) =
            Rect::from_xywh(x - rx, y - ry, rx * 2., ry * 2.).and_then(PathBuilder::from_oval)
        {
            self.draw(path, c, 0., a);
        }
    }
    fn line(&mut self, c: u32, w: f32, p: &[P]) {
        if p.len() < 2 {
            return;
        }
        let mut b = PathBuilder::new();
        b.move_to(p[0].0, p[0].1);
        for &(x, y) in &p[1..] {
            b.line_to(x, y);
        }
        if w == 0. {
            b.close();
        }
        if let Some(path) = b.finish() {
            self.draw(path, c, w, 255);
        }
    }
    fn shape(&mut self, c: u32, p: &[P]) {
        self.line(c, 0., p);
    }
    fn curve(&mut self, c: u32, w: f32, start: P, steps: &[[f32; 6]]) {
        let mut b = PathBuilder::new();
        b.move_to(start.0, start.1);
        for &[a, d, e, f, x, y] in steps {
            b.cubic_to(a, d, e, f, x, y);
        }
        if w == 0. {
            b.close();
        }
        if let Some(path) = b.finish() {
            self.draw(path, c, w, 255);
        }
    }
    fn gradient(&mut self, colors: &[(f32, u32)]) {
        let h = self.pix.height() as usize;
        let w = self.pix.width() as usize;
        for (y, row) in self.pix.data_mut().chunks_exact_mut(w * 4).enumerate() {
            let p = y as f32 * 512. / h as f32;
            let stop = colors
                .partition_point(|&(v, _)| p >= v)
                .clamp(1, colors.len() - 1);
            let (y0, a) = colors[stop - 1];
            let (y1, b) = colors[stop];
            let t = ((p - y0) / (y1 - y0)).clamp(0., 1.);
            let ch =
                |i: u32| (((a >> i) & 255) as f32 * (1. - t) + ((b >> i) & 255) as f32 * t) as u8;
            let rgb = [ch(16), ch(8), ch(0), 255];
            for pixel in row.chunks_exact_mut(4) {
                pixel.copy_from_slice(&rgb);
            }
        }
    }
    fn leaf(&mut self, c: u32, x: f32, y: f32, a: f32, len: f32) {
        let (s, k) = a.sin_cos();
        let (u, v) = (k * len, s * len);
        self.curve(
            c,
            0.,
            (x, y),
            &[
                [
                    x + u * 0.4 - v * 0.44,
                    y + v * 0.4 + u * 0.44,
                    x + u - v * 0.09,
                    y + v + u * 0.09,
                    x + u,
                    y + v,
                ],
                [
                    x + u * 0.6 + v * 0.17,
                    y + v * 0.6 - u * 0.17,
                    x + u * 0.2 + v * 0.31,
                    y + v * 0.2 - u * 0.31,
                    x,
                    y,
                ],
            ],
        );
    }
    fn foliage(&mut self, x: f32, y: f32, r: f32, n: usize, tones: &[u32]) {
        for i in 0..n {
            let a = self.rand() * std::f32::consts::TAU;
            let d = self.rand().sqrt() * r;
            let px = x + d * a.cos();
            let py = y + d * a.sin() * 0.65;
            let size = r * (0.06 + self.rand() * 0.26);
            let angle = a + self.rand() * 3.;
            self.leaf(tones[i % tones.len()], px, py, angle, size);
        }
    }
    fn cloud(&mut self, x: f32, y: f32, w: f32) {
        for i in 0..28 {
            let p = self.rand();
            let r = w * (0.015 + self.rand() * 0.122);
            let dx = w * p;
            let dy = (p * std::f32::consts::PI).sin() * w * 0.16;
            self.oval(
                if i < 10 { 0xe9e8da } else { 0xfff4dc },
                x + dx,
                y - dy * 0.45,
                r,
                r * 0.65,
            );
        }
        self.oval(0xfff4da, x + w * 0.47, y, w * 0.6, w * 0.031);
    }
    fn water(&mut self, from: f32, to: f32, n: usize, palette: &[u32]) {
        for i in 0..n {
            let y = from + self.rand() * (to - from);
            let x = self.rand() * 770.;
            let r = (1. + self.rand() * 29.) * ((y - from) / (to - from) + 0.2);
            self.oval(palette[i % palette.len()], x, y, r, 0.35 + r * 0.036);
        }
    }
    fn coast(&mut self, front: bool) {
        if !front {
            self.gradient(&[
                (0., 0x0f7298),
                (120., 0x57b8cb),
                (270., 0xffdfac),
                (284., 0xe0e6bc),
                (286., 0x3c9ba5),
                (421., 0x116f86),
                (512., 0x113e60),
            ]);
            for &(x, y, w) in &[
                (-70., 122., 252.),
                (132., 183., 273.),
                (-75., 239., 360.),
                (535., 166., 180.),
                (617., 110., 195.),
                (0., 45., 106.),
            ] {
                self.cloud(x, y, w);
            }
            for &(x, y, s) in &[
                (62., 73., 1.),
                (123., 91., 0.67),
                (34., 54., 0.48),
                (148., 71., 0.47),
            ] {
                self.shape(
                    0x30465a,
                    &[
                        (x - 11. * s, y - 6. * s),
                        (x, y),
                        (x + 11. * s, y - 4. * s),
                        (x + 1., y + 3. * s),
                    ],
                );
            }
            self.water(
                287.,
                512.,
                620,
                &[0x92d3ca, 0xe9deae, 0x247e94, 0x105a73, 0x80c6bd],
            );
            self.shape(
                0x547d88,
                &[
                    (0., 218.),
                    (110., 253.),
                    (131., 247.),
                    (168., 265.),
                    (276., 282.),
                    (0., 304.),
                ],
            );
            self.shape(
                0x334957,
                &[
                    (0., 314.),
                    (63., 297.),
                    (87., 302.),
                    (154., 312.),
                    (184., 351.),
                    (265., 371.),
                    (0., 411.),
                ],
            );
            for i in 0..58 {
                let x = self.rand() * 206.;
                let y = 295. + x * 0.32 + self.rand() * 42.;
                let w = 8. + self.rand() * 13.;
                self.shape(
                    [0xffd8a0, 0xf5c891, 0x91afb1][i % 3],
                    &[(x, y), (x + w, y), (x + w, y + w), (x, y + w)],
                );
                self.shape(
                    0xb24327,
                    &[(x - 2., y), (x + w * 0.48, y - 8.), (x + w + 3., y + 2.)],
                );
                self.line(0x294254, 2., &[(x + 3., y + 4.), (x + 3., y + 8.)]);
            }
            self.shape(
                0xefd3ab,
                &[(89., 302.), (99., 211.), (117., 211.), (129., 307.)],
            );
            for y in [209., 237., 265.] {
                self.shape(
                    0xbc4029,
                    &[(95., y), (119., y), (121., y + 12.), (94., y + 12.)],
                );
            }
            self.shape(
                0x304150,
                &[
                    (90., 211.),
                    (93., 206.),
                    (101., 206.),
                    (101., 192.),
                    (115., 192.),
                    (115., 206.),
                    (126., 209.),
                ],
            );
            self.shape(0x85291c, &[(92., 192.), (108., 179.), (123., 192.)]);
            self.line(0x353238, 1.7, &[(108., 174.), (108., 190.)]);
            self.oval(0xffcd69, 106., 198., 3., 6.);
            for i in 0..37 {
                let x = i as f32 * 7.;
                self.foliage(
                    x,
                    388. + (x * 0.021).cos() * 17.,
                    23.,
                    25,
                    &[0x273f39, 0x617442, 0xafa44d, 0x203748],
                );
            }
            return;
        }
        // Windblown dark hair, indigo coat, rust-red scarf and a profile.
        let ink = 0x222337;
        self.curve(
            ink,
            0.,
            (285., 159.),
            &[
                [302., 32., 456., 0., 556., 71.],
                [612., 115., 645., 220., 784., 169.],
                [733., 236., 636., 216., 589., 180.],
                [648., 274., 765., 194., 800., 310.],
                [671., 254., 651., 369., 428., 323.],
                [309., 330., 331., 199., 285., 159.],
            ],
        );
        self.curve(
            0x203653,
            0.,
            (255., 522.),
            &[
                [298., 411., 359., 355., 401., 327.],
                [546., 234., 663., 391., 716., 516.],
            ],
        );
        self.shape(
            0x42596b,
            &[
                (268., 512.),
                (354., 406.),
                (444., 384.),
                (354., 463.),
                (341., 512.),
            ],
        );
        self.shape(
            0xe9ac61,
            &[
                (386., 386.),
                (430., 364.),
                (433., 488.),
                (414., 512.),
                (400., 512.),
            ],
        );
        self.curve(
            0xb73321,
            0.,
            (337., 298.),
            &[
                [453., 334., 534., 261., 566., 288.],
                [661., 335., 692., 197., 786., 243.],
                [727., 273., 748., 315., 765., 346.],
                [652., 340., 624., 451., 408., 397.],
                [354., 371., 345., 326., 337., 298.],
            ],
        );
        self.curve(
            0xf3632d,
            0.,
            (365., 333.),
            &[
                [529., 435., 655., 246., 794., 240.],
                [640., 246., 584., 442., 365., 333.],
            ],
        );
        self.curve(
            0xf58238,
            0.,
            (423., 311.),
            &[
                [516., 261., 550., 283., 617., 303.],
                [560., 304., 523., 285., 423., 311.],
            ],
        );
        self.shape(
            0xdc8d65,
            &[
                (365., 208.),
                (433., 231.),
                (456., 294.),
                (364., 326.),
                (325., 300.),
            ],
        );
        self.curve(
            0xffd4a1,
            0.,
            (277., 132.),
            &[
                [278., 113., 386., 85., 442., 147.],
                [464., 219., 398., 246., 352., 276.],
                [320., 298., 292., 319., 281., 293.],
                [270., 275., 277., 260., 249., 253.],
                [238., 248., 252., 240., 265., 222.],
                [277., 208., 263., 184., 277., 132.],
            ],
        );
        self.shape(
            0xef966e,
            &[
                (273., 208.),
                (274., 162.),
                (367., 118.),
                (410., 175.),
                (311., 172.),
                (289., 200.),
            ],
        );
        self.tint(0xe67159, 309., 249., 25., 11., 85);
        self.oval(0xffdec0, 411., 214., 22., 33.);
        self.oval(0xd58560, 409., 214., 13., 24.);
        self.curve(
            ink,
            4.,
            (273., 203.),
            &[[286., 193., 296., 199., 314., 196.]],
        );
        self.curve(
            ink,
            2.,
            (280., 183.),
            &[[292., 177., 303., 179., 318., 185.]],
        );
        self.oval(ink, 287., 207., 6., 10.);
        self.oval(0xffffe4, 285., 204., 1.7, 2.);
        self.line(0x973d38, 2., &[(267., 264.), (280., 265.), (287., 263.)]);
        self.line(
            0x99453b,
            1.1,
            &[(279., 295.), (294., 307.), (314., 302.), (352., 278.)],
        );
        self.curve(
            ink,
            0.,
            (249., 171.),
            &[
                [248., 26., 399., 9., 487., 77.],
                [541., 112., 495., 253., 436., 292.],
                [443., 199., 344., 196., 358., 115.],
                [326., 166., 292., 183., 234., 175.],
            ],
        );
        self.curve(
            ink,
            0.,
            (354., 90.),
            &[
                [286., 170., 244., 190., 231., 234.],
                [234., 158., 277., 100., 354., 90.],
            ],
        );
        for i in 0..31 {
            let p = i as f32;
            let c = [0x303547, 0x465469, 0x26334a, 0x131e36, 0x685059][i % 5];
            self.curve(
                c,
                1.3 + (p % 4.) * 0.52,
                (289. + p * 3.5, 99. - p * 1.3),
                &[[
                    466.,
                    -15. + p * 3.,
                    440. + p * 4.,
                    196. + p * 2.,
                    606. + p * 4.,
                    247. - p * 3.6,
                ]],
            );
        }
        for i in 0..19 {
            let k = i as f32;
            self.curve(
                if i % 4 == 0 { 0xeca067 } else { ink },
                if i % 3 == 0 { 2.7 } else { 1. },
                (338. + k * 4., 81. + k * 4.),
                &[[
                    386. + k * 5.,
                    179.,
                    345. + k * 2.,
                    286.,
                    312. + k * 6.,
                    307. + k * 2.,
                ]],
            );
        }
        self.curve(
            0xf4b052,
            7.,
            (368., 45.),
            &[[487., 5., 553., 132., 529., 208.]],
        );
        self.curve(
            0xa54229,
            6.,
            (379., 42.),
            &[[512., 18., 563., 145., 534., 219.]],
        );
        for (r, col) in [
            (54., 0x162233),
            (49., 0xe5a04e),
            (44., 0x8e3725),
            (40., 0xe1612d),
            (31., 0xfa9345),
            (25., 0xe5732e),
        ] {
            self.oval(col, 510., 226., r * 0.83, r);
        }
        self.line(0xffc159, 3., &[(495., 210.), (509., 196.), (523., 214.)]);
        for i in 0..21 {
            let x = i as f32 * 11.;
            self.line(
                if i % 4 == 0 { 0xffbd76 } else { 0x953a27 },
                1.6,
                &[(385. + x, 369. - x * 0.07), (400. + x, 375. - x * 0.09)],
            );
        }
        self.curve(ink, 2., (430., 43.), &[[562., 8., 562., 231., 781., 112.]]);
        self.curve(
            0xffcb89,
            1.4,
            (487., 61.),
            &[[533., -8., 663., 108., 718., 41.]],
        );
        self.curve(
            0xfe7e33,
            4.,
            (409., 398.),
            &[[415., 450., 555., 404., 530., 536.]],
        );
        self.curve(
            0xefaa5d,
            3.,
            (589., 430.),
            &[[621., 444., 624., 491., 669., 504.]],
        );
    }

    fn river(&mut self, front: bool) {
        let warm = [0x7c2218, 0xce3418, 0xe57120, 0xa02915, 0xeebe54];
        if !front {
            self.gradient(&[
                (0., 0x84b1b7),
                (82., 0xf4d597),
                (265., 0xffe4b7),
                (321., 0xf4c791),
                (355., 0x97c0bf),
                (480., 0x2c7685),
                (512., 0x214055),
            ]);
            for i in (1..10).rev() {
                let r = i as f32 * 10.;
                self.tint(0xffdf94, 295., 119., r, r, 38);
            }
            self.oval(0xfff1b8, 295., 119., 38., 38.);
            self.water(
                332.,
                512.,
                420,
                &[0xd3d4a9, 0x72b1b5, 0x97c1c1, 0xedc290, 0x317789],
            );
            for idx in 0..5 {
                let tone = [0x97b3ae, 0x759a9f, 0x5b8890, 0x3a6879, 0x264657][idx];
                let inf = idx as f32;
                for side in 0..2 {
                    let rise = if side == 0 { 1. } else { -1. };
                    let start = if side == 0 { 0. } else { 768. };
                    let span = 440. - inf * 60.;
                    let h = 15. + inf * 33.;
                    let mut contour = vec![(start, 330. + inf * 23.)];
                    for j in 0..68 {
                        let t = j as f32 / 68.;
                        let y =
                            h + t * 229. + (t * 17. + inf * 1.3).sin() * 42. + self.rand() * 28.;
                        contour.push((start + t * span * rise, y));
                    }
                    contour.push((start + span * rise, 323. + inf * 4.));
                    self.shape(tone, &contour);
                    for p in &contour[1..] {
                        let r = 1. + self.rand() * 5.;
                        self.tint(0x1d4146, p.0, p.1 + 40., r, 36., 53);
                    }
                }
                self.tint(0xffefd9, 386., 192. + inf * 33., 281. - inf * 22., 29., 57);
            }
            // Cliff-top pavilion.
            for i in 0..4 {
                let x = 557.;
                let y = 110. + i as f32 * 31.;
                let w = 35. + i as f32 * 10.;
                self.shape(
                    0x7e3522,
                    &[
                        (x - w * 0.58, y),
                        (x + w * 0.58, y),
                        (x + w * 0.58, y + 38.),
                        (x - w * 0.58, y + 38.),
                    ],
                );
                for j in 0..5 {
                    self.oval(
                        0xffc16b,
                        x - w * 0.48 + j as f32 * w * 0.24,
                        y + 18.,
                        w * 0.07,
                        10.,
                    );
                }
                self.shape(
                    0x293737,
                    &[
                        (x - w * 1.22, y - 4.),
                        (x - w * 0.6, y - 4.),
                        (x, y - 24.),
                        (x + w * 0.7, y - 3.),
                        (x + w * 1.14, y - 9.),
                        (x + w * 0.95, y + 5.),
                        (x - w, y + 7.),
                    ],
                );
                self.line(
                    0xe99743,
                    2.,
                    &[(x - w, y + 6.), (x, y + 4.), (x + w, y + 5.)],
                );
            }
            self.line(0x3b3330, 2.5, &[(557., 63.), (557., 98.)]);
            for i in 0..32 {
                let x = 455. + i as f32 * 11.;
                self.foliage(x, 247. + (x * 0.028).sin() * 26., 33., 48, &warm);
            }
            for i in 0..25 {
                let x = 100. + i as f32 * 7.;
                self.foliage(x, 310. + (x * 0.024).sin() * 13., 19., 28, &warm);
            }
            for i in 0..6 {
                let x = 232. + i as f32 * 16.;
                let y = 151. + (i as f32 * 9.).cos() * 17.;
                self.line(0x4f5040, 1.6, &[(x - 6., y - 3.), (x, y), (x + 8., y - 4.)]);
            }
            for i in 0..107 {
                let y = self.rand() * 132. + 332.;
                let x = 292. + (self.rand() - 0.5) * (y - 280.);
                let w = 1. + self.rand() * 23.;
                self.tint(0xffe19d, x, y, w, 1., if i % 3 == 0 { 95 } else { 196 });
            }
            return;
        }
        self.curve(
            0x3a2520,
            0.,
            (-24., 444.),
            &[
                [112., 333., -17., 177., 63., 146.],
                [107., 117., 227., 92., 261., -18.],
                [197., 66., 14., 61., -37., 147.],
            ],
        );
        for i in 0..18 {
            let x = i as f32 * 47.;
            let y = (x * 0.011).sin() * 26. + 21.;
            let r = 47. + self.rand() * 44.;
            self.foliage(x, y, r, 112, &warm);
        }
        self.line(
            0x361f1a,
            5.,
            &[(12., 195.), (90., 97.), (229., 73.), (307., 92.)],
        );
        for i in 0..8 {
            self.foliage(88. + i as f32 * 30., 95., 48., 43, &warm);
        }
        for i in 0..80 {
            let x = self.rand() * 768.;
            let y = 120. + self.rand() * 402.;
            let a = self.rand() * 6.;
            self.leaf(warm[i % 5], x, y, a, 11.);
        }
        for i in 0..25 {
            let x = 603. + i as f32 * 8.;
            self.foliage(x, 484. - (x - 603.) * 0.39, 75., 92, &warm);
        }
        self.shape(
            0x342c29,
            &[
                (243., 390.),
                (273., 399.),
                (352., 396.),
                (365., 389.),
                (347., 406.),
                (265., 407.),
            ],
        );
        self.line(0x2c4549, 2., &[(303., 354.), (354., 423.)]);
        self.oval(0x37312a, 297., 356., 6., 8.);
        self.shape(
            0xb93018,
            &[(292., 359.), (300., 359.), (325., 391.), (282., 392.)],
        );
        self.shape(0x6a3423, &[(276., 355.), (296., 342.), (317., 355.)]);
        self.line(0xf89132, 2., &[(282., 354.), (317., 355.)]);
        self.tint(0x1f3a3b, 302., 411., 51., 2., 135);
    }

    fn flower(&mut self, x: f32, y: f32, r: f32, c: u32) {
        for i in 0..9 {
            let a = i as f32 * 0.698;
            let (s, k) = a.sin_cos();
            self.oval(c, x + r * k * 0.62, y + r * s * 0.65, r * 0.39, r * 0.38);
            self.line(
                0xffb461,
                r * 0.026,
                &[(x, y), (x + r * k * 0.72, y + r * s * 0.72)],
            );
        }
        self.oval(0x552c27, x, y, r * 0.35, r * 0.35);
        for i in 0..13 {
            let a = i as f32 * 1.91;
            self.oval(
                0xeab049,
                x + r * 0.23 * a.cos(),
                y + r * 0.23 * a.sin(),
                r * 0.049,
                r * 0.044,
            );
        }
    }
    fn garden(&mut self, front: bool) {
        let leaves = [0x235240, 0x4d743c, 0x25483e, 0xb5b746, 0x87983a, 0x234139];
        if !front {
            self.gradient(&[
                (0., 0xc8ca66),
                (180., 0xfce19a),
                (384., 0x758f47),
                (512., 0x2d5240),
            ]);
            for i in 0..109 {
                let x = self.rand() * 768.;
                let y = self.rand() * 512.;
                let r = 8. + self.rand() * 55.;
                self.tint(0xffeead, x, y, r, r, (i % 42 + 21) as u8);
            }
            for i in 0..74 {
                let x = i as f32 * 10.5;
                let y = 530.;
                let h = self.rand() * 351. + 173.;
                let k = (x - 384.) * 0.34;
                self.curve(
                    leaves[i % 6],
                    2.5,
                    (x, y),
                    &[[x - 92., 300., x + 81., y - h + 25., x + k, y - h]],
                );
                for j in 0..4 {
                    let f = j as f32 * 0.15 + 0.34;
                    self.leaf(
                        leaves[(j + i) % 6],
                        x + k * f,
                        y - h * f,
                        if j % 2 == 0 { -0.6 } else { 3.8 },
                        75.,
                    );
                }
            }
            for (x, y, r) in [
                (54., 79., 82.),
                (708., 106., 76.),
                (152., 194., 56.),
                (596., 147., 45.),
            ] {
                self.flower(x, y, r, 0xb53322);
            }
            return;
        }
        let dark = 0x1c2328;
        self.oval(dark, 390., 522., 281., 134.);
        self.shape(
            dark,
            &[
                (176., 296.),
                (160., 79.),
                (323., 173.),
                (478., 175.),
                (626., 64.),
                (606., 271.),
            ],
        );
        self.shape(0x72493d, &[(193., 219.), (183., 117.), (294., 196.)]);
        self.shape(0x72493d, &[(559., 208.), (601., 104.), (596., 235.)]);
        self.oval(dark, 390., 308., 228., 156.);
        for i in 0..1830 {
            let a = self.rand() * std::f32::consts::TAU;
            let radius = self.rand().sqrt();
            let x = 390. + a.cos() * 227. * radius;
            let y = 305. + a.sin() * 158. * radius;
            let l = 5. + self.rand() * 14.;
            let color = [0x263039, 0x161e26, 0x36353a, 0x27292e, 0x1c2731][i % 5];
            self.line(color, 1.5, &[(x, y), (x + l * a.cos(), y + l * a.sin())]);
        }
        for s in [-1., 1.] {
            let x = 390. + s * 97.;
            let y = 285.;
            self.oval(0x0b171e, x, y, 52., 56.);
            self.oval(0x9d6822, x, y, 45., 48.);
            self.oval(0xd9a731, x, y + 5., 43., 41.);
            for i in 0..76 {
                let a = i as f32 * 0.083;
                let (v, u) = a.sin_cos();
                self.line(
                    if i % 4 == 0 { 0xffe46a } else { 0xc08924 },
                    1.4,
                    &[(x + u * 25., y + v * 28.), (x + u * 42., y + v * 42.)],
                );
            }
            self.oval(0x101c21, x, y - 4., 29., 39.);
            self.oval(0xfff9de, x - 17., y - 23., 9., 10.);
            self.oval(0xf7dd88, x + 13., y + 22., 3.5, 3.5);
            self.curve(
                0x9d8070,
                1.4,
                (390., 367.),
                &[[
                    391. + s * 18.,
                    383.,
                    404. + s * 28.,
                    372.,
                    390. + s * 49.,
                    364.,
                ]],
            );
            for i in 0..8 {
                let k = i as f32;
                self.curve(
                    0xb6b7a0,
                    1.,
                    (390. + s * 54., 355. + k * 4.),
                    &[[
                        390. + s * 111.,
                        337. + k * 9.,
                        390. + s * 202.,
                        323. + k * 12.,
                        390. + s * 252.,
                        291. + k * 24.,
                    ]],
                );
            }
        }
        self.shape(0xa97966, &[(371., 348.), (405., 348.), (389., 365.)]);
        self.oval(0x22272f, 386., 493., 240., 57.);
        for i in 0..27 {
            let x = i as f32 * 33.;
            let r = 46. + self.rand() * 44.;
            self.foliage(x, 518. - (x * 0.019).sin() * 13., r, 56, &leaves);
        }
        for (x, y, r, c) in [
            (733., 413., 76., 0xe3b340),
            (99., 438., 61., 0xffe5aa),
            (212., 471., 33., 0xd17836),
            (598., 456., 43., 0xffda8c),
            (23., 295., 41., 0xe9a436),
        ] {
            self.flower(x, y, r, c);
        }
    }
    fn render(&mut self, index: u8, front: bool) {
        match index {
            0 => self.coast(front),
            1 => self.river(front),
            _ => self.garden(front),
        }
        // Fine pigment grain; keep transparent channels and antialiasing
        // premultiplied until the final layer conversion.
        let mut seed = 941u32;
        for px in self.pix.data_mut().chunks_exact_mut(4) {
            seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
            if px[3] == 255 {
                let k = ((seed >> 27) as i16 - 16) / 2;
                for c in &mut px[..3] {
                    *c = (*c as i16 + k).clamp(0, 255) as u8;
                }
            }
        }
    }
}
pub(super) fn thumbnail(index: u8, edge: u32, budget: usize, ctx: &Context) -> Result<Picture> {
    if index > 2 {
        return Err(INVALID.into());
    }
    let width = edge.min(1536);
    let height = (width * 2 + 1) / 3;
    if budget < (width * height * 8) as usize {
        return Err(BUDGET.into());
    }
    let mut canvas = Brush::new(width, height)?;
    ctx.checkpoint()?;
    canvas.render(index, false);
    ctx.checkpoint()?;
    canvas.render(index, true);
    let rgba = canvas.pix.data().to_vec();
    Ok(Picture {
        info: Info {
            width: 1536,
            height: 1024,
            dpi: 72.,
            layers: 2,
        },
        width,
        height,
        rgba,
    })
}
pub fn study_document(index: u8, budget: usize, ctx: &Context) -> Result<Document> {
    if index > 2 {
        return Err(INVALID.into());
    }
    if budget < 36 << 20 {
        return Err(BUDGET.into());
    }
    let mut doc = Document::new(1536, 1024, Depth::Sixteen)?;
    doc.dpi = 72.;
    doc.layers[0].name = ["海港与灯塔", "远山与江面", "庭院花叶"][index as usize].into();
    doc.layers.push(Layer::empty(
        2,
        ["人物与风衣", "舟与枝叶", "猫与前景"][index as usize],
    ));
    doc.active = 2;
    for (n, layer) in doc.layers.iter_mut().enumerate() {
        ctx.checkpoint()?;
        let mut canvas = Brush::new(1536, 1024)?;
        canvas.render(index, n == 1);
        let rgba = canvas.pix.data();
        preview::layer(
            layer,
            [1536, 1024],
            |i| {
                let p = &rgba[i * 4..i * 4 + 4];
                let alpha = u32::from(p[3]);
                if alpha == 0 {
                    return [0; 4];
                }
                let channel =
                    |j: usize| ((u32::from(p[j]) * 65535 + alpha / 2) / alpha).min(65535) as u16;
                [channel(0), channel(1), channel(2), (alpha * 257) as u16]
            },
            ctx,
        )?;
    }
    doc.validate()?;
    Ok(doc)
}
