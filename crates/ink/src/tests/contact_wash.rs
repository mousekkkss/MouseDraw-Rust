use super::*;

const INK_RED: Color = [100, 1, 40103, 65535];
const BASE: Color = [50100, 20001, 103, 65535];

fn brush() -> Brush {
    let mut b = Brush {
        sampling:Sampling::Native, contact: Contact::Legacy,
        size:8., hardness:1., pressure_size:false, spacing:1., wetness:0.5,
        pickup_blur:1., ..Default::default()
    };
    b.controls.contact_wash = true;
    b
}

#[test]
fn each_contact_loads_its_original_pixel_even_after_opaque_or_zero_flow_stamps() {
    for high in [false,true] {
        for pressure in [0.,1.] {
            let mut b = brush().for_precision(high);
            b.count = 3;
            b.pressure_opacity = true;
            let mut grid = Grid::blank(4);
            grid.pixels.fill([0,65535,0,0]);
            grid.pixels[20*W+20] = BASE;
            let mut pen = Stroke::new(b.clone(),Tool::Brush,INK_RED,17);
            let group = pen.push(InkPoint::new(20.5,20.5,pressure,1),&mut grid);
            assert_eq!(group.iter().map(|d| d.color).collect::<Vec<_>>(), [
                [9600,3801,32503,65535],
                [15490,6157,27791,65535],
                [19142,7618,24870,65535],
            ]);
            if pressure == 0. {
                assert_eq!(grid.writes,0);
                assert_eq!(grid.at(20,20),BASE);
            } else {
                assert_eq!(grid.at(20,20),group[2].color);
            }
            // Transparent pixel after three contacts. The carried value
            // before this tap is 19141.8, retaining the fractional part.
            let next = pen.finish_at(InkPoint::new(28.5,20.5,1.,9001),&mut grid);
            assert_eq!(next.len(),3);
            assert_eq!(next[0].color[0],11906);
            assert_eq!(grid.at(28,20),next[2].color);
        }
    }
}

#[test]
fn scatter_and_hue_use_the_foreground_reservoir_at_all_preview_packet_splits() {
    for high in [false,true] {
        let mut b = brush().for_precision(high);
        b.count = 4;
        b.scatter = 0.87;
        b.hue_jitter = 0.64;
        b.controls.pigment_jitter = [0.16,0.41];
        let mut grid = Grid::blank(7);
        for (i,p) in grid.pixels.iter_mut().enumerate() {
            *p = [i as u16*17,65535-i as u16*11,2197,(i as u16*13).max(9000)];
        }
        let originals = grid.clone();
        let mut pen = Stroke::new(b.clone(),Tool::Brush,INK_RED,87);
        let mut preview = PreviewSampler::new(b.clone(),Tool::Brush,INK_RED,87,grid.size());
        let mut raw = vec![];
        let mut committed = vec![];
        for p in [InkPoint::new(22.5,20.5,1.,100),InkPoint::new(30.5,20.5,1.,9100)] {
            pen.push_into(p,&mut grid,&mut committed);
            preview.push_into(p,&mut raw);
        }
        let up = InkPoint::new(22.5,20.5,1.,18100);
        pen.finish_at_into(up,&mut grid,&mut committed);
        preview.finish_at_into(up,&mut raw);
        assert_eq!(raw.len(),12);
        assert_eq!(committed.len(),raw.len());
        assert_ne!(raw[0].color,INK_RED);
        let mut supply = INK_RED.map(f64::from);
        for (a,d) in raw.iter().zip(&committed) {
            let below = originals.at(a.x as usize,a.y as usize).map(f64::from);
            let amount = below[3]/131070.;
            for k in 0..3 {
                let target = (1.-amount)*f64::from(a.color[k]) + amount*below[k];
                supply[k] = 0.62*supply[k] + 0.38*target;
                assert_eq!(d.color[k], supply[k].round() as u16);
            }
            assert_eq!(d.color[3],INK_RED[3]);
            assert!(d.pickup.is_none());
        }
        for split in 0..=raw.len() {
            let mut preview = PreviewLiquid::with_foreground(INK_RED);
            let mut resolved = vec![];
            let mut reads = vec![];
            for packet in [&raw[..split],&raw[split..]] {
                for &d in packet {
                    let mut prediction = preview;
                    let next = prediction.mix(&b,d,|x,y| originals.at(x as usize,y as usize),grid.size());
                    let one = preview.mix(&b,d,|x,y| {
                        reads.push([x,y]);
                        originals.at(x as usize,y as usize)
                    },grid.size());
                    assert_eq!(one,next);
                    resolved.push(one);
                }
            }
            assert_eq!(resolved,committed);
            assert_eq!(reads,raw.iter().map(|d|[d.x as u32,d.y as u32]).collect::<Vec<_>>());
        }
    }
}

#[test]
fn outside_contacts_skip_pickup_and_masks_use_unmixed_luminance() {
    let b = brush();
    let mut raw = vec![];
    let size = [W as u32,H as u32];
    PreviewSampler::new(b.clone(),Tool::Brush,INK_RED,9,size)
        .push_into(point(15.,18.),&mut raw);
    let mut preview = PreviewLiquid::with_foreground(INK_RED);
    for (x,y) in [(-0.01,4.),(W as f32,4.),(4.,-1.),(4.,H as f32)] {
        let dab = Dab { x,y, ..raw[0] };
        assert_eq!(preview.mix(&b,dab,|_,_|panic!("off canvas"),size),dab);
    }
    assert_eq!(preview.mix(&b,raw[0],|_,_|BASE,size).color,[9600,3801,32503,65535]);
    let mut mask = Grid::blank(2);
    mask.mask_paint = true;
    mask.pixels.fill(BASE);
    let mut dry = mask.clone();
    let points = [point(18.5,18.5),InkPoint::new(26.5,18.5,1.,7200)];
    let plain = Brush { wetness:0.,..b.clone() };
    assert_eq!(run(&mut mask,Tool::Brush,b,&points),run(&mut dry,Tool::Brush,plain,&points));
    assert_eq!(mask.pixels,dry.pixels);
}

#[test]
fn reservoir_controls_override_contact_wash_without_losing_the_switch() {
    let mut b = brush();
    assert!(b.contact_wash() && !b.classic_wash() && !b.supports_ink6());
    for mut advanced in [
        Brush { color_pickup:0.34, ..b.clone() },
        Brush { dilution:0.31, ..b.clone() },
        Brush { wet_alpha:true, ..b.clone() },
    ] {
        assert!(!advanced.contact_wash());
        let mut a = Grid::blank(5);
        a.pixels.fill(BASE);
        let mut c = a.clone();
        let path = [point(20.,18.),InkPoint::new(36.,18.,1.,5800)];
        let expected = run(&mut a,Tool::Brush,advanced.clone(),&path);
        advanced.controls.contact_wash = false;
        assert_eq!(run(&mut c,Tool::Brush,advanced,&path),expected);
        assert_eq!(a.pixels,c.pixels);
    }
    let bytes = serde_json::to_vec(&b).unwrap();
    assert_eq!(serde_json::from_slice::<Brush>(&bytes).unwrap(),b);
    b.controls.contact_wash = false;
    let old = serde_json::to_value(&b).unwrap();
    assert!(old["controls"].get("contact_wash").is_none());
    assert!(serde_json::from_value::<Brush>(old).unwrap().supports_ink6());
}
