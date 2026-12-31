//! Deterministic gallery asset for the separate emulator instrumentation APK.
use super::*;
use mousedraw_canvas::{EDGE, PIXELS, Tile};

#[test]
#[ignore = "generates a synthetic Android gallery fixture on a hosted runner"]
fn android_open_fixture() {
    let destination = std::env::var("MD_OPEN_ASSET").unwrap();
    let (edge, count, depth) = match std::env::var("MD_OPEN_EDGE").unwrap().as_str() {
        "2048" => (2048u32, 24u32, Depth::Sixteen),
        "4096" => (4096, 48, Depth::Eight),
        "8192" => (8192, 128, Depth::Sixteen),
        _ => panic!("unknown layered scene"),
    };
    let mut d = Document::new(edge, edge, depth).unwrap();
    let active = d.layers.pop().unwrap();
    let grid = edge / EDGE;
    d.paper = Some([65535; 4]);
    for k in 0..count - 1 {
        let mut layer = Layer::empty(u64::from(k + 2), "Synthetic");
        if k % 5 == 2 {
            layer.mask = Some(Tiles::default());
            layer.mask_enabled = true;
            layer.mask_default = 65535;
        }
        for i in 0..3 {
            let slot = (k * 7 + i * 17) % (grid * grid);
            let pos = [slot % grid, slot / grid];
            let mut r = 0x548a_f6ad ^ (k * 13 + i);
            let bytes = (0..PIXELS).map(|_| {
                r = r.wrapping_mul(1664525).wrapping_add(1013904223);
                let p = [(r >> 24) as u16, (r >> 16) as u8 as u16, r as u8 as u16, 255];
                p.map(|x| x * 257)
            }).collect();
            layer.pixels.set(pos, Some(Arc::new(Tile::from_pixels(bytes).unwrap())));
            if let Some(m) = &mut layer.mask {
                let mask = Tile::from_pixels(vec![[0,0,0,32896];PIXELS]).unwrap();
                m.set(pos, Some(Arc::new(mask)));
            }
        }
        d.layers.push(layer);
    }
    d.layers.push(active);
    let path = Path::new(&destination);
    assert!(!path.exists());
    let ctx = Context::standalone();
    checkpoint(path, &d, None, 1, &ctx).unwrap();
    let (copy, _) = load_with_limit(path, 512 << 20, &ctx).unwrap();
    assert_eq!(copy.layers.len(), count as usize);
    assert_eq!(copy.stored_tiles(), d.stored_tiles());
    for (a, b) in d.layers.iter().zip(&copy.layers) {
        for (xy, t) in a.pixels.iter() {
            assert_eq!(t.read_pixels().as_ref(), b.pixels.tile(xy).unwrap().read_pixels().as_ref());
        }
    }
}
