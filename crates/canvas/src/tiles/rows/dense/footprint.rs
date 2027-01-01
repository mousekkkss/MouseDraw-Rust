//! Synthetic linework, mixed alpha, sparse scatter and negative controls.
use super::*;
use std::hint::black_box;
use std::time::Instant;

fn generate(k: u32, seed: u32) -> Vec<Color> {
    let mut w = 1159087 + seed;
    let mut next = || {
        w ^= w << 13;
        w ^= w >> 17;
        w ^= w << 5;
        w as u16
    };
    (0..PIXELS).map(|i| {
        let x = i%SIDE;
        let y = i/SIDE;
        let p = [0;4].map(|_|next());
        let byte = || p.map(|v| (v & 255)*257);
        let diagonal = (x+SIDE-y+(seed as usize)%SIDE)%SIDE;
        match k {
            0 if diagonal<4 => p,
            1 if x<y*3/4 => p,
            2 if x<y*3/4 => byte(),
            3 if p[1]<2380 => p,
            4 => p,
            5 => byte(),
            6 if diagonal<5 => [1024,40423,32872,p[3]],
            7 if (7..13).contains(&x)||(106..114).contains(&x) => p,
            8 if diagonal<5 => [p[0],p[1],p[2],0],
            9 => [p[0],p[1],p[2],65535],
            // In every case vary the row to prevent exact row interning
            // from masking the cost of a single different RGB triplet.
            10 if i == (seed as usize*73+11)%PIXELS => [11,42331,seed as u16,0],
            10 => [0,0,0,p[3]],
            11 => if y*2+x < 114 { [170,611,712,p[3]] } else { [127,953,3833,p[3]] },
            12 => {
                let c = p[1] % 16;
                [c*397, c*391, c*401, 49382]
            },
            13 => {
                let c = p[1] % 4;
                [c*257, c*514, c*771, u16::from(p[3] as u8)*257]
            },
            14 => {
                let c = p[1] % 17;
                [c*397, c*391, c*401, p[3]]
            },
            15 if i >= PIXELS-18 => p,
            15 => [0, 1331, 211, p[3]],
            16 if diagonal<4 => [11500, (p[2]&7)*19, 51577, p[3]],
            17 => {
                let c = p[1] % 8;
                [c*3771, c*1813, c*777,0]
            },
            18 => [917, 11939, p[2], p[3]],
            19 => [p[0], 35231, p[2], 62519],
            20 => [0, p[1], 59, p[3]],
            21 => [p[0], p[1], 61, 0],
            22 => [p[0], 40436, 9104, p[3]],
            23 => [50000, p[0], p[2], 0],
            24 if i == PIXELS - 1 => [8191, 67, p[2], 0],
            24 => [8191, 66, p[2], p[3]],
            25 => [514, 1285, byte()[2], byte()[3]],
            26..=32 => {
                // Striped ramps, hard edges, short last bands, random
                // repeated photographic rows and a near-miss at one word.
                let line = (y / (4 + seed as usize % 13)) as u16;
                let id = (seed as u16).wrapping_mul(997);
                let value = id.wrapping_add(line).wrapping_add(x as u16 * 3);
                let base = [id / 256, id, value, if x < 5 { 0 } else { value.wrapping_mul(7) }];
                match k {
                    26 => base,
                    27 => base.map(|v| u16::from(v as u8)*257),
                    28 => [line * 1331, id, 512, 65535],
                    29 => base.map(|v| v.wrapping_mul(value ^ value.rotate_left(7))),
                    30 if x == SIDE - 1 && line == 1 => [0, 65534, 1, 0],
                    30 => base,
                    31 => [65535u16.wrapping_sub(value), id, value, value.wrapping_mul(5)],
                    _ => {
                        let edge = x / 16;
                        [line + (edge*edge) as u16, id, value, (x as u16)*211]
                    }
                }
            }
            // Constant coverage photos, mixed 8/16-bit channels, repeated
            // components, transparent RGB, independent data and a final
            // inconsistent pixel. Never derive a codec from this order.
            33 => [p[1], p[1], p[1], 65535],
            34 => [p[0], byte()[1], byte()[2], 4081],
            35 => [p[0], p[2], p[0], 0],
            36 => [p[0], p[1], p[2], 65535],
            37 => [p[0] >> 8, p[1] >> 8, p[2] >> 8, 65535],
            38 => [p[0], p[1], p[2], p[3]],
            39 => [p[0], byte()[1], p[2], 16777],
            40 => [p[2], p[0], (p[0] & 255) | (p[2] & 0xff00), 517],
            41 => [p[0], p[0] ^ u16::from(i == PIXELS-1), p[1], 11],
            42 => [byte()[0], byte()[1], byte()[2], 65535],
            // Cold history of wide coloured dabs. Exercise a narrow
            // ramp, partial-coverage edges and incompressible controls.
            43 => [p[0] & 4095, p[1] & 4095, 45000 + p[2] % 100, p[3]],
            44 => [p[0], p[1], p[2], p[3]],
            45 if diagonal < 48 => CLEAR,
            45 => p,
            46 => [p[0] & 255, p[1] & 4095, p[2] & 4095, 65520 + (p[3] & 15)],
            47 => [p[0], p[1], p[2], if x < 95 { 65535 } else { p[3] }],
            48 => [p[0], p[1], (i / 16) as u16, p[3]],
            49 => [p[0], 1723, p[2], 1801],
            50 => [57, 19, 45, p[3]],
            51 => p.map(|v| ((x as u16)*371).wrapping_add(v & 0xff)),
            52 => CLEAR,
            53 => [seed as u16, 33711, 117, 0],
            54 => [0, 0, 0, (seed as u16).wrapping_mul(631)],
            55 => [531, 10387, seed as u16, 65535],
            56 => [0, 731, seed as u16, if i == PIXELS - 1 { 0 } else { 1 }],
            57 => [0, x as u16, seed as u16, 0],
            _ => CLEAR,
        }
    }).collect()
}

#[test]
#[ignore="inspect exact compact representations and bounded row readers"]
fn cold_line_footprint() {
    let ranges = std::env::var_os("MD_RANGES").is_some();
    let range = if std::env::var_os("MD_SOLIDS").is_some() { 52..58 }
        else if ranges { 43..52 }
        else if std::env::var_os("MD_COMPONENTS").is_some() { 33..43 }
        else if std::env::var_os("MD_RUNS").is_some() { 26..33 }
        else if std::env::var_os("MD_CHANNEL_PAIR").is_some() { 0..26 } else { 0..18 };
    for k in range {
        let src: Vec<_> = (0..192).map(|i| generate(k,i)).collect();
        let raw: Vec<_> = src.iter().map(|s|Tile::from_pixels(s.clone()).unwrap()).collect();
        let start = Instant::now();
        let pages: Vec<_> = raw.into_iter().map(|t| {
            let compact = if ranges {
                Tile::compact_transient_samples(t.contiguous_pixels().unwrap())
            } else { t.compact_for_memory() };
            compact.unwrap_or(t)
        }).collect();
        let cost = start.elapsed().as_nanos();
        let charge = || pages.iter().map(Tile::buffer_bytes).sum::<usize>();
        let bytes = charge();
        let mut area = vec![CLEAR;PIXELS];
        let mut alpha = [0;SIDE];
        let mut scratch = [CLEAR;SIDE];
        let cols = [127,11,21,0,107,19,100,33,61,73,89,108,116,55,31,29];
        let mut points = [CLEAR;16];
        for (p,expected) in pages.iter().zip(&src) {
            p.copy_pixels(&mut area);
            assert!(area==*expected);
            for y in 0..SIDE {
                let sample = p.sample_row(y,&cols,&mut scratch);
                for (j,x) in cols.iter().enumerate() {
                    assert_eq!(sample(j),expected[y*SIDE+usize::from(*x)]);
                }
                p.copy_alpha_span(y*SIDE+3,&mut alpha[3..]);
                for x in 3..SIDE { assert_eq!(alpha[x],expected[y*SIDE+x][3]); }
            }
        }
        drop(src);
        let start = Instant::now();
        for p in &pages { p.copy_pixels(&mut area); black_box(&area[..]); }
        let bulk = start.elapsed().as_nanos();
        let start = Instant::now();
        for p in &pages {
            for y in 0..SIDE {
                let sample = p.sample_row(y,&cols,&mut scratch);
                for (i,out) in points.iter_mut().enumerate() { *out = sample(i); }
                black_box(&points);
            }
        }
        let gather = start.elapsed().as_nanos();
        let start = Instant::now();
        for p in &pages {
            for y in 0..SIDE {
                p.copy_alpha_span(y*SIDE,&mut alpha);
                black_box(&alpha);
            }
        }
        let masks = start.elapsed().as_nanos();
        assert_eq!(bytes, charge());
        println!("page_case {k} {bytes} {cost} {bulk} {gather} {masks}");
    }
}
